//! `nyx-cli` library surface: the direct (embedded-engine) personality's
//! operations, shared by the `nyx` binary and integration tests.
//!
//! Phase 1 slice: `scrape` runs the real HTTP fetch path (`nyx-fetch`,
//! SSRF-guarded) plus the v0 extraction pipeline (`nyx-extract`) and
//! returns the canonical `nyx-iface` `ScrapeResult`. `--render always`
//! drives the real `nyx-render` Chromium adapter (rendering behind
//! the Gate B filtering proxy, file audit sink, robots pre-check);
//! `--render auto` falls back to rendering only when HTTP extraction
//! is thin ([`RENDER_AUTO_MIN_MARKDOWN_CHARS`]). Every path reports
//! what it did honestly in `usage.render_reason`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub use nyx_crawl::driver::{CrawlConfig, CrawlError, CrawlStats};
use nyx_fetch::{FetchError, FetchOptions, PrivateHostGrant, RobotsOverride};
use nyx_iface::{LinksInfo, OutputFormat, PageMetadata, RenderMode, ScrapeResult, Usage};
use nyx_store::{AnyStore, AuthStore, BackendConfig, DatabaseKind, StateStore};

/// Cap for caller-supplied scrape timeouts (security review F-15):
/// `timeout_ms` beyond two minutes is clamped, never honoured as-is.
pub const MAX_SCRAPE_TIMEOUT_MS: u32 = 120_000;

/// Canonical api-spec §8 error code for a fetch failure (M11).
/// Delegates to the shared table in `nyx-jobs` (Batch 2) so CLI and
/// REST can never diverge.
pub fn scrape_error_code(error: &FetchError) -> &'static str {
    nyx_jobs::fetch_error_code(error)
}

/// Stable CLI exit code for a scrape failure (api-spec §5: 4 = policy/
/// robots block, 3 = target error).
pub fn scrape_exit_code(error: &FetchError) -> i32 {
    match error {
        FetchError::SsrfBlocked(_) | FetchError::RobotsDisallowed(_) => 4,
        _ => 3,
    }
}

/// Minimum HTTP-extraction markdown length for `--render auto` to
/// accept the HTTP result without rendering (Batch D Gate B wiring).
pub const RENDER_AUTO_MIN_MARKDOWN_CHARS: u64 = 200;

/// Scrape failure across HTTP/render paths (mapped to api-spec §8
/// codes + CLI exits by [`scrape_render_error_code`] /
/// [`scrape_render_exit_code`]).
#[derive(Debug)]
pub enum ScrapeRenderError {
    /// HTTP fetch-layer failure.
    Fetch(FetchError),
    /// No usable browser found for a render-required scrape
    /// (`configuration_required`): hint carries the remedy.
    NoBrowser(String),
    /// Browser/render-layer failure.
    Render(nyx_render::RenderError),
}

impl std::fmt::Display for ScrapeRenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScrapeRenderError::Fetch(e) => write!(f, "{e}"),
            ScrapeRenderError::NoBrowser(h) => write!(f, "{h}"),
            ScrapeRenderError::Render(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ScrapeRenderError {}

impl From<FetchError> for ScrapeRenderError {
    fn from(e: FetchError) -> Self {
        ScrapeRenderError::Fetch(e)
    }
}

impl From<nyx_render::RenderError> for ScrapeRenderError {
    fn from(e: nyx_render::RenderError) -> Self {
        ScrapeRenderError::Render(e)
    }
}

/// Canonical bracket code for a scrape failure (api-spec §8 shape).
pub fn scrape_render_error_code(error: &ScrapeRenderError) -> &'static str {
    match error {
        ScrapeRenderError::Fetch(e) => scrape_error_code(e),
        ScrapeRenderError::NoBrowser(_) => "configuration_required",
        ScrapeRenderError::Render(nyx_render::RenderError::RobotsDisallowed(_)) => {
            "robots_disallow"
        }
        ScrapeRenderError::Render(nyx_render::RenderError::NavigationTimeout(_)) => "timeout",
        ScrapeRenderError::Render(nyx_render::RenderError::BudgetExceeded(_)) => "budget_exceeded",
        ScrapeRenderError::Render(nyx_render::RenderError::UnsupportedCapability(_)) => {
            "configuration_required"
        }
        ScrapeRenderError::Render(nyx_render::RenderError::NavigationFailed(_)) => "http_error",
        ScrapeRenderError::Render(nyx_render::RenderError::BrowserGone(_)) => "browser_gone",
    }
}

/// CLI exit code for a scrape failure: 4 = policy/robots block,
/// 3 = target/configuration error (incl. absent browser), matching
/// the long-standing scrape mapping.
pub fn scrape_render_exit_code(error: &ScrapeRenderError) -> i32 {
    match error {
        ScrapeRenderError::Fetch(e) => scrape_exit_code(e),
        ScrapeRenderError::NoBrowser(_) => 3,
        ScrapeRenderError::Render(nyx_render::RenderError::RobotsDisallowed(_))
        | ScrapeRenderError::Render(nyx_render::RenderError::BudgetExceeded(_)) => 4,
        ScrapeRenderError::Render(_) => 3,
    }
}

/// Scrape one URL honoring the render mode (Phase 1, Gate B wired):
/// `never` = HTTP only; `always` = browser render required (absent
/// browser fails `NoBrowser`, never silently falls back to HTTP);
/// `auto` = HTTP first, render only when extraction is thin
/// (< [`RENDER_AUTO_MIN_MARKDOWN_CHARS`] chars), keeping the HTTP
/// result with an honest reason if rendering is unavailable.
///
/// Private/loopback targets are reachable only under a per-host
/// [`PrivateHostGrant`] with a recorded reason (security §10
/// `net:private`); the shipped binary passes none by default.
/// `timeout_ms` is clamped to [`MAX_SCRAPE_TIMEOUT_MS`].
pub async fn scrape_url(
    url: &str,
    render: RenderMode,
    only_main_content: bool,
    private_grants: Vec<PrivateHostGrant>,
    robots_override: Option<RobotsOverride>,
    timeout_ms: u32,
) -> Result<ScrapeResult, ScrapeRenderError> {
    match render {
        RenderMode::Always => {
            render_scrape(
                url,
                only_main_content,
                private_grants,
                robots_override,
                timeout_ms,
                "render requested (--render always); rendered via Chromium".to_string(),
            )
            .await
        }
        RenderMode::Auto => {
            let http = http_scrape(
                url,
                only_main_content,
                private_grants.clone(),
                robots_override.clone(),
                timeout_ms,
                None,
            )
            .await?;
            if http.usage.markdown_chars >= RENDER_AUTO_MIN_MARKDOWN_CHARS {
                Ok(http)
            } else {
                let thin = http.usage.markdown_chars;
                match render_scrape(
                    url,
                    only_main_content,
                    private_grants,
                    robots_override,
                    timeout_ms,
                    format!(
                        "auto: HTTP extraction thin ({thin} chars < {RENDER_AUTO_MIN_MARKDOWN_CHARS}); rendered"
                    ),
                )
                .await
                {
                    Ok(rendered) => Ok(rendered),
                    Err(e) => {
                        let mut http = http;
                        http.usage.render_reason = Some(format!(
                            "auto: HTTP extraction thin ({thin} chars); render unavailable: {e}; HTTP result used"
                        ));
                        Ok(http)
                    }
                }
            }
        }
        RenderMode::Never => {
            let result = http_scrape(
                url,
                only_main_content,
                private_grants,
                robots_override,
                timeout_ms,
                None,
            )
            .await?;
            Ok(result)
        }
    }
}

/// HTTP scrape (extract path shared by all render modes).
/// Delegates to `nyx_jobs::execute_scrape_no_store` (Batch 2 shared
/// execution; the CLI path persists no snapshot, as before).
async fn http_scrape(
    url: &str,
    only_main_content: bool,
    private_grants: Vec<PrivateHostGrant>,
    robots_override: Option<RobotsOverride>,
    timeout_ms: u32,
    render_reason: Option<String>,
) -> Result<ScrapeResult, FetchError> {
    let opts = fetch_options(timeout_ms, private_grants, robots_override);
    let exec_opts = nyx_jobs::ScrapeExecutionOptions {
        fetch: opts,
        only_main_content,
        render_reason,
        ..nyx_jobs::ScrapeExecutionOptions::default()
    };
    match nyx_jobs::execute_scrape_no_store(url, &exec_opts).await {
        Ok(result) => Ok(result),
        Err(nyx_jobs::JobError::Fetch(e)) => Err(e),
        // Unreachable on the unstored HTTP path (no store/auth legs);
        // mapped to a transport error rather than panicking.
        Err(other) => Err(FetchError::Http(other.to_string())),
    }
}

/// Render scrape via the Chromium adapter behind the Gate B
/// filtering proxy. Browser discovery: `$NYX_CHROMIUM_PATH`, then
/// doctor's system-browser PATH probe, then the managed runtimes
/// dir; absent everywhere is `NoBrowser` with a remedy hint.
/// Audit persists to `<state_dir>/render-audit.jsonl` (state dir =
/// `$NYX_DB` parent, else `~/.nyx`); never the discarding sink.
async fn render_scrape(
    url: &str,
    only_main_content: bool,
    private_grants: Vec<PrivateHostGrant>,
    robots_override: Option<RobotsOverride>,
    timeout_ms: u32,
    render_reason: String,
) -> Result<ScrapeResult, ScrapeRenderError> {
    use nyx_render::BrowserRuntime as _;

    let started = Instant::now();
    let executable = discover_browser().ok_or_else(|| {
        ScrapeRenderError::NoBrowser(
            "no Chromium browser found: install Chromium/Chrome, set NYX_CHROMIUM_PATH, or run `nyx doctor` to see discovery paths"
                .to_string(),
        )
    })?;
    let state_dir = render_state_dir();
    // Audit sink: file-backed preferred. On open failure we degrade
    // to a bounded in-memory ring whose handle is RETAINED for the
    // whole scrape (dropped counter truthful via stats) and the
    // degradation is surfaced on stderr + in render_reason — never
    // a silently discarding sink (Gate B closeout F-B3).
    let (audit_keepalive_file, audit_keepalive_log, audit, audit_dropped_counter, audit_degraded) =
        match nyx_render::file_audit_sink(state_dir.join("render-audit.jsonl")) {
            Ok((sink, audit)) => {
                let counter = sink.dropped_counter();
                (Some(sink), None, audit, Some(counter), false)
            }
            Err(e) => {
                eprintln!(
                    "warning: render audit file unavailable ({e}); using bounded in-memory audit sink (degraded)"
                );
                let (log, audit) = nyx_render::bounded_recording_audit(1024);
                let counter = log.lock().unwrap().dropped_counter();
                (None, Some(log), audit, Some(counter), true)
            }
        };
    let _keepalive = (audit_keepalive_file, audit_keepalive_log);
    let effective_timeout_ms = config_timeout_ms()
        .unwrap_or(timeout_ms)
        .clamp(1, MAX_SCRAPE_TIMEOUT_MS);
    // Render grants narrow the fetch-path host grants to the exact
    // (scheme, host, port) tuple of this scrape target (Gate B
    // closeout): a granted host that is not the target host gets no
    // render grant (its subresources are proxy-denied); the fetch
    // path keeps the broader host-grant semantics unchanged.
    let grants = render_grants_for_target(&private_grants, url);
    let policy = nyx_render::RenderPolicy {
        grants,
        robots_override,
        navigation_timeout: Duration::from_millis(u64::from(effective_timeout_ms)),
        max_pages: 1,
        audit_dropped_counter: audit_dropped_counter.clone(),
        ..nyx_render::RenderPolicy::default()
    };
    let cfg = nyx_render::LaunchConfig {
        executable: Some(executable),
        no_sandbox: std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1"),
        policy,
        ..nyx_render::LaunchConfig::default()
    };
    let mut runtime = nyx_render::ChromiumCdpRuntime::launch_config(cfg, audit).await?;
    runtime.navigate(url).await?;
    // Settle draws from the same overall navigation budget (remaining
    // time to the navigate deadline), not a fresh independent window.
    let settle_budget = runtime
        .navigation_deadline()
        .map(|d| d.saturating_duration_since(std::time::Instant::now()))
        .unwrap_or(Duration::from_millis(nyx_render::SETTLE_TIMEOUT_MS));
    let html = runtime
        .wait_for_settled_content_within(settle_budget)
        .await?;
    let final_url = runtime.page_url().await.unwrap_or_else(|| url.to_string());
    let stats = runtime.stats();
    // Explicit synchronous cleanup before exit (Gate B closeout):
    // close the browser, then remove the ephemeral profile dir now —
    // not Drop-dependent (Drop remains the documented backstop).
    let ephemeral_profile = runtime.is_ephemeral_profile();
    let profile_dir = runtime.profile_dir().map(Path::to_path_buf);
    runtime.close().await?;
    if ephemeral_profile {
        if let Some(dir) = &profile_dir {
            let _ = tokio::fs::remove_dir_all(dir).await;
        }
    }
    let extract_opts = nyx_extract::ExtractOptions {
        only_main_content,
        ..nyx_extract::ExtractOptions::default()
    };
    let extraction = nyx_extract::extract(&html, Some(&final_url), &extract_opts);
    let final_host = host_of(&final_url);
    let internal = extraction
        .links
        .iter()
        .filter(|link| host_of(link) == final_host)
        .count() as u64;
    let total = extraction.links.len() as u64;
    let markdown_chars = extraction.markdown.chars().count() as u64;
    let reason = if audit_degraded {
        format!("{render_reason}; audit degraded: in-memory bounded sink, file unavailable")
    } else {
        render_reason
    };
    Ok(ScrapeResult {
        url: url.to_string(),
        final_url,
        snapshot_id: String::new(),
        status: 200,
        markdown: Some(extraction.markdown),
        links: Some(LinksInfo {
            count: total,
            internal,
            external: total - internal,
            items: extraction.links.clone(),
        }),
        screenshot_id: None,
        extract: None,
        metadata: PageMetadata {
            title: extraction.metadata.title,
            description: extraction.metadata.description,
            og: extraction.metadata.og,
            published_at: extraction.metadata.published_at,
            lang: extraction.metadata.lang,
            content_type: Some("text/html".to_string()),
        },
        source_trust: nyx_iface::SOURCE_TRUST.to_string(),
        usage: Usage {
            render: true,
            render_reason: Some(reason),
            requests: stats.connections,
            retries: 0,
            bytes_in: html.len() as u64,
            duration_ms: started.elapsed().as_millis() as u64,
            markdown_chars,
            token_estimate: markdown_chars / 4,
        },
    })
}

/// Normalise a host for grant comparison (lowercase, strip IPv6
/// brackets and a trailing dot).
fn normalise_grant_host(host: &str) -> String {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    let lowered = trimmed.to_lowercase();
    lowered.strip_suffix('.').unwrap_or(&lowered).to_string()
}

/// Parse `(scheme, host, effective_port)` from an absolute URL without
/// a URL-crate dependency in this layer (authority parsing only).
fn target_scheme_host_port(url: &str) -> Option<(String, String, u16)> {
    let (scheme_raw, rest) = url.trim().split_once("://")?;
    let scheme = scheme_raw.to_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default();
    if authority.is_empty() {
        return None;
    }
    let default_port: u16 = if scheme == "https" { 443 } else { 80 };
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let (host, tail) = stripped.split_once(']')?;
        let port = tail
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(default_port);
        (host.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => match p.parse::<u16>() {
                Ok(port) => (h.to_string(), port),
                Err(_) => (authority.to_string(), default_port),
            },
            None => (authority.to_string(), default_port),
        }
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme, host, port))
}

/// Narrow fetch-path host grants to exact render tuples for the
/// scrape target: only a granted host equal to the target host
/// (normalised) yields a grant, pinned to the target's scheme and
/// effective port. Other granted hosts deliberately get none.
pub fn render_grants_for_target(
    private_grants: &[PrivateHostGrant],
    target_url: &str,
) -> Vec<nyx_render::RenderGrant> {
    let Some((scheme, target_host, target_port)) = target_scheme_host_port(target_url) else {
        return Vec::new();
    };
    let target_norm = normalise_grant_host(&target_host);
    let mut out = Vec::new();
    for grant in private_grants {
        for host in &grant.hosts {
            if normalise_grant_host(host) == target_norm {
                out.push(nyx_render::RenderGrant {
                    scheme: scheme.clone(),
                    host: host.clone(),
                    port: Some(target_port),
                    reason: grant.reason.clone(),
                });
            }
        }
    }
    out
}

/// Browser discovery for render scrapes (doctor-consistent):
/// `$NYX_CHROMIUM_PATH` → system browsers on PATH → managed
/// runtimes dir. Returns `None` (→ `NoBrowser` hint) when absent.
fn discover_browser() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NYX_CHROMIUM_PATH").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let on_path = find_on_path(&SYSTEM_BROWSER_NAMES, std::env::var_os("PATH").as_deref());
    if let Some(first) = on_path.into_iter().next() {
        return Some(PathBuf::from(first));
    }
    let managed = managed_runtimes_dir();
    if let Ok(entries) = std::fs::read_dir(&managed) {
        let mut candidates: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        candidates.sort();
        for dir in candidates {
            for name in SYSTEM_BROWSER_NAMES {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// State dir for render audit persistence: `$NYX_DB` parent when set,
/// else `~/.nyx` (doctor/store-consistent).
fn render_state_dir() -> PathBuf {
    if let Some(db) = std::env::var_os("NYX_DB") {
        if let Some(parent) = Path::new(&db).parent() {
            if !parent.as_os_str().is_empty() {
                return parent.to_path_buf();
            }
        }
    }
    match std::env::var_os("HOME") {
        Some(home) => PathBuf::from(home).join(".nyx"),
        None => PathBuf::from(".nyx"),
    }
}

// ---------------------------------------------------------------------------
// Persistent config (~/.nyx/nyx.toml, flat key=value — Batch A)
// ---------------------------------------------------------------------------
//
// Format: one `key = value` per line, `#` comments and blank lines
// ignored, no quoting/escaping (values are paths/numbers/UA strings
// without newlines). Keys the binary actually reads:
//   db          store path override (below $NYX_DB precedence)
//   timeout_ms  default fetch timeout for scrape/map/extract fetches
//   user_agent  default User-Agent for fetches
// Error policy (documented in `nyx config --help`): unknown key or
// invalid value on `set` = usage error (exit 2); a corrupt/unreadable
// config file = exit 6 (internal) wherever it is loaded explicitly
// (`config get/set/profile`, `doctor`); implicit loads (db path /
// timeout / UA resolution for scrape etc.) fall back to defaults on
// parse errors rather than breaking the operation.

/// Config keys the binary actually reads.
pub const CONFIG_KNOWN_KEYS: [&str; 3] = ["db", "timeout_ms", "user_agent"];

/// Config-file errors, mapped to exit codes by the CLI surface.
#[derive(Debug)]
pub enum ConfigError {
    /// Unknown key / invalid value (exit 2).
    Usage(String),
    /// Malformed file content (exit 6).
    Parse(String),
    /// Filesystem failure (exit 6).
    Io(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Usage(m) | ConfigError::Parse(m) | ConfigError::Io(m) => {
                write!(f, "{m}")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// Config path: `$NYX_CONFIG` when set, else `~/.nyx/nyx.toml`
/// (relative `.nyx/nyx.toml` fallback when `$HOME` is unset).
pub fn config_path() -> PathBuf {
    if let Some(path) = std::env::var_os("NYX_CONFIG") {
        return PathBuf::from(path);
    }
    match std::env::var_os("HOME") {
        Some(home) => PathBuf::from(home).join(".nyx").join("nyx.toml"),
        None => PathBuf::from(".nyx/nyx.toml"),
    }
}

/// Parse a flat key=value config file. A missing file parses as empty.
pub fn load_config_from(path: &Path) -> Result<BTreeMap<String, String>, ConfigError> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(BTreeMap::new());
        }
        Err(e) => {
            return Err(ConfigError::Io(format!(
                "read config {}: {e}",
                path.display()
            )));
        }
    };
    parse_config(&raw).map_err(|m| ConfigError::Parse(format!("{}: {m}", path.display())))
}

fn parse_config(raw: &str) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for (index, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            return Err(format!(
                "line {}: expected key = value, got {line:?}",
                index + 1
            ));
        };
        let (key, value) = (key.trim(), value.trim());
        if key.is_empty() {
            return Err(format!("line {}: empty key", index + 1));
        }
        if map.insert(key.to_string(), value.to_string()).is_some() {
            return Err(format!("line {}: duplicate key {key:?}", index + 1));
        }
    }
    Ok(map)
}

/// Set one known key in the config file at `path`, atomically
/// (temp file in the same directory + rename). Unknown keys already
/// in the file are preserved.
pub fn set_config_value(path: &Path, key: &str, value: &str) -> Result<(), ConfigError> {
    if !CONFIG_KNOWN_KEYS.contains(&key) {
        return Err(ConfigError::Usage(format!(
            "unknown config key {key:?} (known: {})",
            CONFIG_KNOWN_KEYS.join(", ")
        )));
    }
    if key == "timeout_ms" && value.trim().parse::<u32>().is_err() {
        return Err(ConfigError::Usage(format!(
            "timeout_ms must be a u32 number of milliseconds, got {value:?}"
        )));
    }
    if value.contains('\n') {
        return Err(ConfigError::Usage(
            "config values must not contain newlines".to_string(),
        ));
    }
    let mut map = load_config_from(path)?;
    map.insert(key.to_string(), value.to_string());
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ConfigError::Io(format!("create {}: {e}", parent.display())))?;
        }
    }
    let mut rendered = String::new();
    for (k, v) in &map {
        rendered.push_str(&format!("{k} = {v}\n"));
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, rendered)
        .map_err(|e| ConfigError::Io(format!("write {}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        ConfigError::Io(format!(
            "rename {} -> {}: {e}",
            tmp.display(),
            path.display()
        ))
    })?;
    Ok(())
}

fn load_config_lenient() -> BTreeMap<String, String> {
    load_config_from(&config_path()).unwrap_or_default()
}

/// Configured default fetch timeout (ms), when set in the config file.
pub fn config_timeout_ms() -> Option<u32> {
    load_config_lenient()
        .get("timeout_ms")
        .and_then(|v| v.parse().ok())
}

/// Configured default User-Agent, when set and non-empty.
pub fn config_user_agent() -> Option<String> {
    load_config_lenient()
        .get("user_agent")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Build fetch options applying config defaults (timeout_ms from
/// config wins over the caller's; user_agent from config when set).
fn fetch_options(
    timeout_ms: u32,
    private_grants: Vec<PrivateHostGrant>,
    robots_override: Option<RobotsOverride>,
) -> FetchOptions {
    let effective_timeout = config_timeout_ms().unwrap_or(timeout_ms);
    let mut opts = FetchOptions {
        timeout: Duration::from_millis(u64::from(
            effective_timeout.clamp(1, MAX_SCRAPE_TIMEOUT_MS),
        )),
        private_grants,
        robots_override,
        ..FetchOptions::default()
    };
    if let Some(ua) = config_user_agent() {
        opts.user_agent = ua;
    }
    opts
}

/// Fetch one URL and return (html, final_url) — shared by map/extract.
pub async fn fetch_page(
    url: &str,
    private_grants: Vec<PrivateHostGrant>,
    robots_override: Option<RobotsOverride>,
    timeout_ms: u32,
) -> Result<(String, String), FetchError> {
    let opts = fetch_options(timeout_ms, private_grants, robots_override);
    let cache = nyx_fetch::RobotsCache::new();
    let outcome = nyx_fetch::fetch_url_with_cache(url, &opts, &cache).await?;
    Ok((
        String::from_utf8_lossy(&outcome.body).into_owned(),
        outcome.final_url,
    ))
}

/// Map one URL: fetch (SSRF/robots policy applies) and return the
/// final URL plus extracted absolute links in document order.
/// Delegates to `nyx_jobs::execute_map` (Batch 2 shared execution).
pub async fn map_url(
    url: &str,
    private_grants: Vec<PrivateHostGrant>,
    robots_override: Option<RobotsOverride>,
    timeout_ms: u32,
) -> Result<(String, Vec<String>), FetchError> {
    let req = nyx_iface::MapRequest {
        url: url.to_string(),
        include: Vec::new(),
        respect_robots: true,
    };
    let opts = nyx_jobs::MapExecutionOptions {
        fetch: fetch_options(timeout_ms, private_grants, robots_override),
        ..nyx_jobs::MapExecutionOptions::default()
    };
    match nyx_jobs::execute_map(url, &req, &opts).await {
        Ok(result) => Ok((result.url, result.links)),
        Err(nyx_jobs::JobError::Fetch(e)) => Err(e),
        Err(other) => Err(FetchError::Http(other.to_string())),
    }
}

/// Default on-disk store path: `$NYX_DB` when set, else config `db`,
/// else `~/.nyx/nyx.db` (relative `.nyx/nyx.db` fallback when `$HOME`
/// is unset). Config parse errors fall through to the default.
pub fn default_db_path() -> PathBuf {
    if let Some(path) = std::env::var_os("NYX_DB") {
        return PathBuf::from(path);
    }
    if let Some(db) = load_config_lenient().get("db") {
        if !db.trim().is_empty() {
            return PathBuf::from(db.trim());
        }
    }
    match std::env::var_os("HOME") {
        Some(home) => PathBuf::from(home).join(".nyx").join("nyx.db"),
        None => PathBuf::from(".nyx/nyx.db"),
    }
}

// ---------------------------------------------------------------------------
// Doctor (Batch A)
// ---------------------------------------------------------------------------

/// Doctor hard failures (the only non-zero doctor exits).
#[derive(Debug)]
pub enum DoctorError {
    /// Config file unparseable/unreadable (exit 6).
    Config(String),
    /// Store present but integrity check failed (exit 5).
    Storage(String),
}

impl std::fmt::Display for DoctorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DoctorError::Config(m) => write!(f, "config: {m}"),
            DoctorError::Storage(m) => write!(f, "storage: {m}"),
        }
    }
}

impl std::error::Error for DoctorError {}

/// Exit code for a doctor hard failure (5 storage, 6 config/internal).
pub fn doctor_exit_code(error: &DoctorError) -> i32 {
    match error {
        DoctorError::Storage(_) => 5,
        DoctorError::Config(_) => 6,
    }
}

/// Doctor report (serialised with `--json`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorReport {
    /// Binary version.
    pub version: String,
    /// Config file path + parse status.
    pub config: DoctorLine,
    /// Store path + presence/integrity status.
    pub storage: DoctorLine,
    /// Selected storage backends (`sqlite+local`, `postgres+s3`, …).
    pub storage_backend: String,
    /// Managed runtime dir entries found.
    pub browser_managed: Vec<String>,
    /// System browsers found on PATH.
    pub browser_system: Vec<String>,
    /// Remote browser endpoint configuration status.
    pub browser_remote: String,
    /// Network posture statements.
    pub network: Vec<String>,
}

/// One `path + status` doctor line.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorLine {
    /// File path concerned.
    pub path: String,
    /// Status text.
    pub status: String,
}

/// Pure helper: sorted entry names of a directory (empty when absent).
pub fn list_dir_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    names
}

/// Pure helper: first existing executable per name along a PATH value.
/// `#[cfg(windows)]` also tries the `.exe` suffix.
pub fn find_on_path(names: &[&str], path_var: Option<&std::ffi::OsStr>) -> Vec<String> {
    let Some(path_var) = path_var else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for name in names {
        for dir in std::env::split_paths(path_var) {
            let plain = dir.join(name);
            #[cfg(windows)]
            let plain = if plain.is_file() {
                plain
            } else {
                dir.join(format!("{name}.exe"))
            };
            if plain.is_file() {
                found.push(plain.display().to_string());
                break;
            }
        }
    }
    found
}

/// Managed browser runtimes directory (`~/.nyx/runtimes`).
pub fn managed_runtimes_dir() -> PathBuf {
    match std::env::var_os("HOME") {
        Some(home) => PathBuf::from(home).join(".nyx").join("runtimes"),
        None => PathBuf::from(".nyx/runtimes"),
    }
}

/// System browser executable names probed on PATH (doctor).
pub const SYSTEM_BROWSER_NAMES: [&str; 4] = [
    "chromium",
    "google-chrome",
    "chromium-browser",
    "microsoft-edge",
];

/// Run doctor checks. Hard failures (config parse, DB integrity) are
/// `Err`; everything else is reported as warnings inside the report.
pub async fn doctor() -> Result<DoctorReport, DoctorError> {
    let cfg_path = config_path();
    let config_status = if cfg_path.exists() {
        match load_config_from(&cfg_path) {
            Ok(map) => format!("ok ({} keys)", map.len()),
            Err(e) => return Err(DoctorError::Config(e.to_string())),
        }
    } else {
        "absent (defaults in use)".to_string()
    };
    let db_path = default_db_path();
    let backend_cfg = BackendConfig::from_env(|k| std::env::var(k).ok(), db_path)
        .map_err(|e| DoctorError::Storage(format!("backend configuration: {e}")))?;
    let storage_backend = backend_cfg.describe();
    let (storage_path, storage_status) = match backend_cfg.database_kind() {
        DatabaseKind::Sqlite => {
            let path = backend_cfg.sqlite_path.clone();
            let status = if path.exists() {
                let (store, blobs) = nyx_store::connect_backend(&backend_cfg)
                    .await
                    .map_err(|e| DoctorError::Storage(e.to_string()))?;
                store
                    .ping()
                    .await
                    .map_err(|e| DoctorError::Storage(e.to_string()))?;
                blobs
                    .ping()
                    .await
                    .map_err(|e| DoctorError::Storage(e.to_string()))?;
                "present, integrity ok".to_string()
            } else {
                "absent (will be created on first use)".to_string()
            };
            (
                path.display().to_string(),
                format!("{status} (backend: {storage_backend})"),
            )
        }
        DatabaseKind::Postgres => {
            let (store, blobs) = nyx_store::connect_backend(&backend_cfg)
                .await
                .map_err(|e| DoctorError::Storage(e.to_string()))?;
            store
                .ping()
                .await
                .map_err(|e| DoctorError::Storage(e.to_string()))?;
            blobs
                .ping()
                .await
                .map_err(|e| DoctorError::Storage(e.to_string()))?;
            (
                "postgres (NYX_DATABASE_URL; credentials hidden)".to_string(),
                format!("reachable, ping ok (backend: {storage_backend})"),
            )
        }
    };
    let remote = match std::env::var_os("NYX_BROWSER_REMOTE") {
        Some(v) if !v.is_empty() => "configured via NYX_BROWSER_REMOTE (value hidden)",
        _ => "not configured",
    };
    Ok(DoctorReport {
        version: env!("CARGO_PKG_VERSION").to_string(),
        config: DoctorLine {
            path: cfg_path.display().to_string(),
            status: config_status,
        },
        storage: DoctorLine {
            path: storage_path,
            status: storage_status,
        },
        storage_backend,
        browser_managed: list_dir_names(&managed_runtimes_dir()),
        browser_system: find_on_path(&SYSTEM_BROWSER_NAMES, std::env::var_os("PATH").as_deref()),
        browser_remote: remote.to_string(),
        network: vec![
            "no Nyx-operated hosts are contacted in any mode".to_string(),
            "fetch/render egress goes only to operator-chosen targets".to_string(),
        ],
    })
}

/// Run (or resume) a crawl against the store at `store_path`
/// (Phase 1 batch 1): opens/creates the DB + blob dir, applies schema
/// migrations, and drives the durable frontier via
/// `nyx_crawl::driver::run_crawl`. Re-invoking with the same `job_id`
/// resumes where the frontier left off.
pub async fn crawl_seeds(
    store_path: &Path,
    job_id: &str,
    seeds: &[String],
    cfg: &CrawlConfig,
) -> Result<CrawlStats, CrawlError> {
    if let Some(parent) = store_path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(nyx_store::StoreError::Io)?;
        }
    }
    let backend_cfg = BackendConfig::from_env(|k| std::env::var(k).ok(), store_path.to_path_buf())?;
    let (store, _blobs) = nyx_store::connect_backend(&backend_cfg).await?;
    store.init_schema().await?;
    // Startup integrity sweep (R3d): flag snapshot rows with missing
    // blobs (power-loss window accepted when per-blob fsync was
    // dropped; process-crash safety does not depend on fsync).
    match store.health().await {
        Ok(health) if health.missing_blobs > 0 => {
            eprintln!(
                "warning: store health: {} of {} snapshot blobs missing",
                health.missing_blobs, health.snapshot_rows
            );
        }
        Ok(_) => {}
        Err(e) => eprintln!("warning: store health sweep failed: {e}"),
    }
    let owner = format!("cli-{}", std::process::id());
    nyx_crawl::driver::run_crawl(&store, job_id, seeds, cfg, &owner).await
}

/// Host portion of an absolute URL (small local helper; the crawl crate
/// owns full URL handling).
fn host_of(url: &str) -> String {
    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = after_scheme.split('/').next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    authority
        .strip_prefix('[')
        .map(|rest| rest.split(']').next().unwrap_or(rest).to_string())
        .unwrap_or_else(|| authority.split(':').next().unwrap_or(authority).to_string())
}

/// Output formats the direct `scrape` personality can honour today
/// (markdown/json/links via the `ScrapeResult`; html/screenshot pending).
pub fn slice_formats() -> Vec<OutputFormat> {
    vec![
        OutputFormat::Markdown,
        OutputFormat::Json,
        OutputFormat::Links,
    ]
}

// ---------------------------------------------------------------------------
// Platform commands (Batch 3): datasets/monitors/webhooks on the
// embedded engine (direct store + JobService, owner principal).
// ---------------------------------------------------------------------------

use nyx_auth::PrincipalService;
use nyx_iface::Principal;
use nyx_jobs::{JobService, WorkerConfig};
use nyx_store::{
    DatasetItemRecord, DatasetRecord, DiffRecord, MonitorRecord, StoreError, WebhookRecord,
};

/// Platform CLI failures (exit mapping lives in main.rs).
#[derive(Debug)]
pub enum PlatformCliError {
    /// Store failure.
    Store(StoreError),
    /// Job service failure.
    Jobs(nyx_jobs::JobsError),
    /// Auth failure.
    Auth(nyx_auth::AuthError),
    /// Validation/message failure (usage-class).
    Message(String),
}

impl std::fmt::Display for PlatformCliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlatformCliError::Store(e) => write!(f, "{e}"),
            PlatformCliError::Jobs(e) => write!(f, "{e}"),
            PlatformCliError::Auth(e) => write!(f, "{e}"),
            PlatformCliError::Message(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for PlatformCliError {}

impl From<StoreError> for PlatformCliError {
    fn from(e: StoreError) -> Self {
        PlatformCliError::Store(e)
    }
}

impl From<nyx_jobs::JobsError> for PlatformCliError {
    fn from(e: nyx_jobs::JobsError) -> Self {
        PlatformCliError::Jobs(e)
    }
}

impl From<nyx_auth::AuthError> for PlatformCliError {
    fn from(e: nyx_auth::AuthError) -> Self {
        PlatformCliError::Auth(e)
    }
}

type PlatformResult<T> = Result<T, PlatformCliError>;

async fn platform_owner(
    store: &std::sync::Arc<AnyStore>,
) -> PlatformResult<(nyx_auth::PrincipalService<AnyStore>, Principal)> {
    let auth = PrincipalService::new(std::sync::Arc::clone(store));
    let owner = auth.bootstrap_owner(nyx_store::now_unix()).await?;
    Ok((auth, owner))
}

async fn open_platform_store(db_path: &Path) -> PlatformResult<std::sync::Arc<AnyStore>> {
    let backend_cfg = BackendConfig::from_env(|k| std::env::var(k).ok(), db_path.to_path_buf())?;
    let (store, _blobs) = nyx_store::connect_backend(&backend_cfg).await?;
    let store = std::sync::Arc::new(store);
    store.init_schema().await?;
    Ok(store)
}

/// Resolve a dataset by name or entity id.
async fn resolve_dataset_record(
    store: &AnyStore,
    name_or_id: &str,
) -> PlatformResult<DatasetRecord> {
    if let Some(rec) = store.get_dataset_by_name(name_or_id).await? {
        return Ok(rec);
    }
    if let Some(rec) = store.get_dataset_by_id(name_or_id).await? {
        return Ok(rec);
    }
    Err(PlatformCliError::Message(format!(
        "dataset '{name_or_id}' not found"
    )))
}

/// `nyx dataset ls`
pub async fn dataset_ls(db_path: &Path) -> PlatformResult<Vec<DatasetRecord>> {
    let store = open_platform_store(db_path).await?;
    Ok(store.list_datasets().await?)
}

/// `nyx dataset items <name|id> [--limit N]`
pub async fn dataset_items(
    db_path: &Path,
    name_or_id: &str,
    limit: usize,
) -> PlatformResult<Vec<DatasetItemRecord>> {
    let store = open_platform_store(db_path).await?;
    let rec = resolve_dataset_record(&store, name_or_id).await?;
    Ok(store
        .list_dataset_items_page(&rec.name, None, limit)
        .await?)
}

async fn submit_and_run_to_terminal(
    jobs: &JobService,
    job_id: &str,
) -> PlatformResult<nyx_iface::JobStatus> {
    let cfg = WorkerConfig::default();
    for _ in 0..600 {
        let _ = jobs
            .run_worker_once("cli-worker", &cfg, nyx_store::now_unix())
            .await?;
        let status = jobs
            .get(job_id)
            .await?
            .ok_or_else(|| PlatformCliError::Message(format!("job {job_id} vanished")))?;
        if matches!(
            status.state,
            nyx_iface::JobState::Completed
                | nyx_iface::JobState::Failed
                | nyx_iface::JobState::Canceled
        ) {
            return Ok(status);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(PlatformCliError::Message(format!(
        "job {job_id} did not reach a terminal state in time"
    )))
}

/// `nyx dataset export <name> [--fmt] [--out]`: submits + runs the
/// export job embedded, writes artefact bytes to `out` when given.
/// Returns (status, artifact bytes when completed).
pub async fn dataset_export(
    db_path: &Path,
    name_or_id: &str,
    format: &str,
    out: Option<&Path>,
) -> PlatformResult<(nyx_iface::JobStatus, Option<Vec<u8>>)> {
    let store = open_platform_store(db_path).await?;
    let rec = resolve_dataset_record(&store, name_or_id).await?;
    let (auth, owner) = platform_owner(&store).await?;
    let jobs = JobService::new(std::sync::Arc::clone(&store), std::sync::Arc::new(auth));
    let status = jobs
        .submit(
            "dataset.export",
            serde_json::json!({"dataset": rec.name, "format": format}),
            None,
            &owner,
            Some(&rec.name),
            nyx_store::now_unix(),
        )
        .await?;
    let status = submit_and_run_to_terminal(&jobs, &status.id).await?;
    if status.state == nyx_iface::JobState::Failed {
        return Err(PlatformCliError::Message(format!(
            "export job {} failed (see job events)",
            status.id
        )));
    }
    let mut artefact: Option<Vec<u8>> = None;
    if status.state == nyx_iface::JobState::Completed {
        let events = store.list_job_events(&status.id, 0, 100).await?;
        if let Some(ev) = events.iter().rev().find(|e| e.kind == "export") {
            let payload: serde_json::Value =
                serde_json::from_str(&ev.payload).unwrap_or(serde_json::Value::Null);
            if let Some(snap) = payload["artifact_snapshot_id"].as_str() {
                artefact = store.get_snapshot_body(snap).await?;
            }
        }
        if let (Some(bytes), Some(path)) = (&artefact, out) {
            tokio::fs::write(path, bytes)
                .await
                .map_err(|e| PlatformCliError::Message(format!("write {path:?}: {e}")))?;
        }
    }
    Ok((status, artefact))
}

/// `nyx dataset reprocess <name|id> [--schema f|--recipe id]`
pub async fn dataset_reprocess(
    db_path: &Path,
    name_or_id: &str,
    schema: Option<serde_json::Value>,
    recipe_id: Option<String>,
    pipeline_version: Option<String>,
    strategy: &str,
) -> PlatformResult<(nyx_iface::JobStatus, Option<i64>)> {
    let store = open_platform_store(db_path).await?;
    let rec = resolve_dataset_record(&store, name_or_id).await?;
    let (auth, owner) = platform_owner(&store).await?;
    let jobs = JobService::new(std::sync::Arc::clone(&store), std::sync::Arc::new(auth));
    let mut spec = serde_json::json!({"dataset": rec.name, "strategy": strategy});
    if let Some(s) = schema {
        spec["schema"] = s;
    }
    if let Some(r) = recipe_id {
        spec["recipe_id"] = serde_json::json!(r);
    }
    if let Some(p) = pipeline_version {
        spec["pipeline_version"] = serde_json::json!(p);
    }
    let status = jobs
        .submit(
            "dataset.reprocess",
            spec,
            None,
            &owner,
            Some(&rec.name),
            nyx_store::now_unix(),
        )
        .await?;
    let status = submit_and_run_to_terminal(&jobs, &status.id).await?;
    let mut version_seq = None;
    if status.state == nyx_iface::JobState::Completed {
        let events = store.list_job_events(&status.id, 0, 100).await?;
        if let Some(ev) = events.iter().rev().find(|e| e.kind == "reprocess") {
            let payload: serde_json::Value =
                serde_json::from_str(&ev.payload).unwrap_or(serde_json::Value::Null);
            version_seq = payload["version_seq"].as_i64();
        }
    }
    Ok((status, version_seq))
}

/// `nyx monitor ls`
pub async fn monitor_ls(db_path: &Path) -> PlatformResult<Vec<MonitorRecord>> {
    let store = open_platform_store(db_path).await?;
    Ok(store.list_monitors().await?)
}

/// `nyx monitor add <url>... [--threshold N] [--webhook-id ID]`
pub async fn monitor_add(
    db_path: &Path,
    targets: Vec<String>,
    threshold: u32,
    webhook_id: Option<String>,
) -> PlatformResult<MonitorRecord> {
    if targets.is_empty() {
        return Err(PlatformCliError::Message(
            "monitor add requires at least one target URL".into(),
        ));
    }
    let store = open_platform_store(db_path).await?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let rec = MonitorRecord {
        id: format!("mon_{}_{nanos}", nyx_store::now_unix()),
        targets,
        threshold,
        webhook_id,
        enabled: true,
        created_at: nyx_store::now_unix(),
        check_interval_secs: 3600,
        last_checked_at: None,
        last_error: None,
    };
    store.create_monitor(&rec).await?;
    Ok(rec)
}

/// `nyx monitor diffs <id>`
pub async fn monitor_diffs(db_path: &Path, id: &str) -> PlatformResult<Vec<DiffRecord>> {
    let store = open_platform_store(db_path).await?;
    Ok(store.list_diffs(id, 100).await?)
}

/// `nyx webhook ls` (enabled only; secrets never included — the store
/// record carries them, this helper strips to the registration view
/// in main.rs output mapping).
pub async fn webhook_ls(db_path: &Path) -> PlatformResult<Vec<WebhookRecord>> {
    let store = open_platform_store(db_path).await?;
    Ok(store
        .list_webhooks()
        .await?
        .into_iter()
        .filter(|w| w.enabled)
        .collect())
}

/// `nyx webhook add <https-url> --event E... --secret S|--secret-env V`
/// CLI runs as the local owner; `--allow-private-host` presence marks
/// the registration-time private entitlement (owner-local config).
pub async fn webhook_add(
    db_path: &Path,
    url: &str,
    events: Vec<String>,
    secret: String,
    allow_private: bool,
) -> PlatformResult<WebhookRecord> {
    if secret.chars().count() < 16 {
        return Err(PlatformCliError::Message(
            "webhook secret must be at least 16 characters".into(),
        ));
    }
    nyx_jobs::webhooks::validate_webhook_target(url, allow_private)
        .await
        .map_err(PlatformCliError::Message)?;
    let store = open_platform_store(db_path).await?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let rec = WebhookRecord {
        id: format!("wh_{}_{nanos}", nyx_store::now_unix()),
        url: url.to_string(),
        events,
        secret_hash: String::new(),
        secret,
        allow_private,
        enabled: true,
        created_at: nyx_store::now_unix(),
    };
    store.create_webhook(&rec).await?;
    Ok(rec)
}

/// `nyx webhook rm <id>`
pub async fn webhook_rm(db_path: &Path, id: &str) -> PlatformResult<bool> {
    let store = open_platform_store(db_path).await?;
    let exists = store.list_webhooks().await?.iter().any(|w| w.id == id);
    if !exists {
        return Err(PlatformCliError::Message(format!(
            "webhook '{id}' not found"
        )));
    }
    Ok(store.delete_webhook(id).await?)
}

/// Resolve the MCP stdio principal (Batch 4): `--as-owner` only on a
/// TTY (stdin+stdout), `--agent <name>` must exist and be live;
/// neither is a usage error (fail closed, never silently owner).
pub async fn mcp_principal(
    db_path: &Path,
    agent: Option<&str>,
    as_owner: bool,
) -> PlatformResult<Principal> {
    use std::io::IsTerminal as _;
    let store = open_platform_store(db_path).await?;
    let auth = PrincipalService::new(std::sync::Arc::clone(&store));
    if as_owner {
        if !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
            return Err(PlatformCliError::Message(
                "--as-owner requires an interactive TTY (stdin and stdout); use --agent for non-interactive launches"
                    .into(),
            ));
        }
        return Ok(auth.bootstrap_owner(nyx_store::now_unix()).await?);
    }
    let Some(name) = agent else {
        return Err(PlatformCliError::Message(
            "nyx mcp requires --agent <name> (provisioned agent principal) or --as-owner on a TTY"
                .into(),
        ));
    };
    let rec = store.get_principal_by_name(name).await?.ok_or_else(|| {
        PlatformCliError::Message(format!(
            "agent principal '{name}' not found; provision it first (nyx auth key create)"
        ))
    })?;
    if rec.revoked {
        return Err(PlatformCliError::Message(format!(
            "agent principal '{name}' is revoked"
        )));
    }
    if rec.kind == "owner" {
        return Err(PlatformCliError::Message(
            "the owner principal is only available via --as-owner on a TTY".into(),
        ));
    }
    Ok(nyx_auth::principal_from_record(&rec))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// One-shot loopback HTTP server: robots.txt then the fixture page.
    fn serve_fixture() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let body = if request.contains("/robots.txt") {
                    "User-agent: *\nAllow: /\n".to_string()
                } else {
                    "<html><head><title>Fixture</title></head><body><main>\
                     <h1>Fixture Page</h1><p>Hello <a href=\"/next\">next</a></p>\
                     </main></body></html>"
                        .to_string()
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        format!("http://127.0.0.1:{port}/page")
    }

    #[tokio::test]
    async fn scrape_url_end_to_end_on_fixture() {
        let url = serve_fixture();
        let grants = vec![PrivateHostGrant {
            hosts: vec!["127.0.0.1".to_string()],
            reason: "hermetic loopback fixture".to_string(),
        }];
        let result = scrape_url(&url, RenderMode::Never, true, grants, None, 5_000)
            .await
            .unwrap();
        assert_eq!(result.status, 200);
        assert!(result.snapshot_id.starts_with("sha256:"));
        let markdown = result.markdown.as_deref().unwrap_or("");
        assert!(markdown.contains("# Fixture Page"), "md: {markdown}");
        assert!(markdown.contains("[next]("), "md: {markdown}");
        assert_eq!(result.source_trust, "untrusted_web_content");
        assert_eq!(result.metadata.title.as_deref(), Some("Fixture"));
        // Usage counts include the robots.txt request (F-20).
        assert_eq!(result.usage.requests, 2);
    }

    #[test]
    fn scrape_errors_map_to_codes_and_exits() {
        assert_eq!(
            scrape_error_code(&FetchError::SsrfBlocked("x".to_string())),
            "ssrf_blocked"
        );
        assert_eq!(
            scrape_exit_code(&FetchError::SsrfBlocked("x".to_string())),
            4
        );
        assert_eq!(
            scrape_error_code(&FetchError::RobotsDisallowed("/x".to_string())),
            "robots_disallow"
        );
        assert_eq!(
            scrape_exit_code(&FetchError::RobotsDisallowed("/x".to_string())),
            4
        );
        assert_eq!(scrape_error_code(&FetchError::Timeout), "timeout");
        assert_eq!(scrape_exit_code(&FetchError::Timeout), 3);
        assert_eq!(
            scrape_error_code(&FetchError::TooLarge { limit: 1 }),
            "too_large"
        );
        assert_eq!(scrape_exit_code(&FetchError::TooLarge { limit: 1 }), 3);
    }

    #[test]
    fn host_of_parses_authorities() {
        assert_eq!(host_of("https://user@example.com:8080/a"), "example.com");
        assert_eq!(host_of("http://127.0.0.1:9/x"), "127.0.0.1");
        assert_eq!(host_of("https://[::1]:443/x"), "::1");
    }

    fn temp_config_path(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "nyx-config-{tag}-{}-{nanos}.toml",
            std::process::id()
        ))
    }

    #[test]
    fn config_round_trip_on_temp_file() {
        let path = temp_config_path("roundtrip");
        let _ = std::fs::remove_file(&path);
        // Missing file loads as empty.
        assert!(load_config_from(&path).unwrap().is_empty());
        set_config_value(&path, "user_agent", "nyx-test/1.0").unwrap();
        set_config_value(&path, "timeout_ms", "7000").unwrap();
        set_config_value(&path, "db", "/tmp/somewhere.db").unwrap();
        let map = load_config_from(&path).unwrap();
        assert_eq!(
            map.get("user_agent").map(String::as_str),
            Some("nyx-test/1.0")
        );
        assert_eq!(map.get("timeout_ms").map(String::as_str), Some("7000"));
        assert_eq!(map.get("db").map(String::as_str), Some("/tmp/somewhere.db"));
        // Unknown keys and bad values are usage errors.
        assert!(matches!(
            set_config_value(&path, "nope", "x"),
            Err(ConfigError::Usage(_))
        ));
        assert!(matches!(
            set_config_value(&path, "timeout_ms", "soon"),
            Err(ConfigError::Usage(_))
        ));
        // Rewriting preserves other keys and stays parseable.
        set_config_value(&path, "timeout_ms", "9000").unwrap();
        let map = load_config_from(&path).unwrap();
        assert_eq!(map.get("timeout_ms").map(String::as_str), Some("9000"));
        assert_eq!(
            map.get("user_agent").map(String::as_str),
            Some("nyx-test/1.0")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn config_corrupt_file_is_parse_error() {
        let path = temp_config_path("corrupt");
        std::fs::write(&path, "this line has no equals sign\n").unwrap();
        let err = load_config_from(&path).unwrap_err();
        assert!(
            matches!(err, ConfigError::Parse(_)),
            "expected Parse error, got {err:?}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn find_on_path_uses_injected_path_entries() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root =
            std::env::temp_dir().join(format!("nyx-doctor-path-{}-{nanos}", std::process::id()));
        let dir_a = root.join("a");
        let dir_b = root.join("b");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        std::fs::write(dir_b.join("chromium"), "").unwrap();
        std::fs::write(dir_a.join("google-chrome"), "").unwrap();
        let path_var = std::env::join_paths([&dir_a, &dir_b]).unwrap();
        let found = find_on_path(
            &["chromium", "google-chrome", "microsoft-edge"],
            Some(path_var.as_os_str()),
        );
        assert_eq!(found.len(), 2, "found: {found:?}");
        assert!(found[0].ends_with("chromium"), "found: {found:?}");
        assert!(found[1].ends_with("google-chrome"), "found: {found:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn map_url_on_loopback_fixture() {
        let url = serve_fixture();
        let grants = vec![PrivateHostGrant {
            hosts: vec!["127.0.0.1".to_string()],
            reason: "loopback map fixture".to_string(),
        }];
        let (final_url, links) = map_url(&url, grants, None, 5_000).await.unwrap();
        assert_eq!(final_url, url);
        assert!(
            links.iter().any(|l| l.ends_with("/next")),
            "links: {links:?}"
        );
    }
}

#[cfg(test)]
mod render_grant_narrowing_tests {
    use super::*;

    fn grant(host: &str) -> PrivateHostGrant {
        PrivateHostGrant {
            hosts: vec![host.to_string()],
            reason: "loopback test".to_string(),
        }
    }

    #[test]
    fn render_grants_narrow_to_exact_target_tuple() {
        let grants = vec![grant("127.0.0.1"), grant("10.0.0.5")];
        let out = render_grants_for_target(&grants, "http://127.0.0.1:8080/page");
        assert_eq!(
            out.len(),
            1,
            "non-target granted host must not widen into render grants"
        );
        assert_eq!(out[0].scheme, "http");
        assert_eq!(out[0].host, "127.0.0.1");
        assert_eq!(out[0].port, Some(8080));
        assert_eq!(out[0].reason, "loopback test");
    }

    #[test]
    fn render_grants_default_ports_and_normalisation() {
        let one = render_grants_for_target(&[grant("example.com.")], "https://Example.COM/docs");
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].scheme, "https");
        assert_eq!(one[0].port, Some(443));

        let v6 = render_grants_for_target(&[grant("::1")], "http://[::1]:9000/x");
        assert_eq!(v6.len(), 1);
        assert_eq!(v6[0].port, Some(9000));

        let none = render_grants_for_target(&[grant("10.0.0.5")], "http://127.0.0.1:8080/");
        assert!(none.is_empty());
        let bad = render_grants_for_target(&[grant("127.0.0.1")], "file:///etc/passwd");
        assert!(bad.is_empty(), "non-http(s) targets mint no render grants");
    }
}
