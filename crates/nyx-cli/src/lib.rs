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

use std::collections::{BTreeMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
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
        ScrapeRenderError::Render(nyx_render::RenderError::ElementNotFound(_)) => {
            "element_not_found"
        }
        ScrapeRenderError::Render(nyx_render::RenderError::StaleRef(_)) => "element_not_found",
        ScrapeRenderError::Render(nyx_render::RenderError::EvaluateDenied(_)) => "evaluate_denied",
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
/// Render-audit sink selection (Gate B F-B3 closeout): an explicit
/// audit file (`NYX_RENDER_AUDIT_FILE`) must open or the render
/// fails closed — silently degrading an explicitly-requested audit
/// trail is not acceptable. Without an explicit file, the default
/// path falls back to a bounded in-memory ring whose handle is
/// RETAINED by the caller for the whole scrape, whose dropped
/// counter is wired into policy stats, and whose degradation is
/// surfaced (stderr + `render_reason`) — never a discarding sink.
pub struct RenderAuditSelection {
    /// File sink keepalive (Some in file mode).
    pub _file: Option<std::sync::Arc<nyx_render::FileAuditSink>>,
    /// Ring log keepalive (Some in degraded mode).
    pub _log: Option<std::sync::Arc<std::sync::Mutex<nyx_render::AuditLog>>>,
    /// The audit callback handed to the runtime.
    pub audit: nyx_render::PolicyAudit,
    /// Dropped-event counter wired into `RenderPolicy`.
    pub dropped_counter: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    /// True when running on the degraded in-memory fallback.
    pub degraded: bool,
}

pub fn open_render_audit(
    explicit: Option<PathBuf>,
    default_path: PathBuf,
) -> Result<RenderAuditSelection, nyx_render::RenderError> {
    if let Some(path) = explicit {
        let (sink, audit) = nyx_render::file_audit_sink(path)?;
        let counter = sink.dropped_counter();
        return Ok(RenderAuditSelection {
            _file: Some(sink),
            _log: None,
            audit,
            dropped_counter: Some(counter),
            degraded: false,
        });
    }
    match nyx_render::file_audit_sink(default_path) {
        Ok((sink, audit)) => {
            let counter = sink.dropped_counter();
            Ok(RenderAuditSelection {
                _file: Some(sink),
                _log: None,
                audit,
                dropped_counter: Some(counter),
                degraded: false,
            })
        }
        Err(e) => {
            eprintln!(
                "warning: render audit file unavailable ({e}); using bounded in-memory audit sink (degraded)"
            );
            let (log, audit) = nyx_render::bounded_recording_audit(1024);
            let counter = log.lock().unwrap().dropped_counter();
            Ok(RenderAuditSelection {
                _file: None,
                _log: Some(log),
                audit,
                dropped_counter: Some(counter),
                degraded: true,
            })
        }
    }
}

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
    // Audit sink selection (F-B3): an explicit NYX_RENDER_AUDIT_FILE
    // must open or the render fails closed; the default path degrades
    // to a retained bounded ring with truthful dropped accounting.
    let explicit_audit = std::env::var_os("NYX_RENDER_AUDIT_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let selection = open_render_audit(explicit_audit, state_dir.join("render-audit.jsonl"))?;
    let audit = selection.audit.clone();
    let audit_dropped_counter = selection.dropped_counter.clone();
    let audit_degraded = selection.degraded;
    let _keepalive = selection;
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
        format!(
            "{render_reason}; audit degraded: in-memory bounded sink, file unavailable (dropped={})",
            stats.audit_dropped
        )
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

/// Validate a profile name: 1-64 chars of `[A-Za-z0-9._-]`, never
/// `.`/`..` (the name is used as a single path component under
/// `~/.nyx/profiles/`).
pub fn valid_profile_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Active profile: `$NYX_PROFILE` when set and valid. The CLI
/// `--profile` flag sets the env var for the process (see main), so
/// one resolution path serves flag, env, and library callers.
pub fn active_profile() -> Option<String> {
    let raw = std::env::var("NYX_PROFILE").ok()?;
    let name = raw.trim();
    if valid_profile_name(name) {
        Some(name.to_string())
    } else {
        None
    }
}

fn nyx_home() -> PathBuf {
    match std::env::var_os("HOME") {
        Some(home) => PathBuf::from(home).join(".nyx"),
        None => PathBuf::from(".nyx"),
    }
}

/// Profile config file: `~/.nyx/profiles/<name>.toml` (flat
/// key=value content, same loader as the default config).
pub fn profile_config_path(name: &str) -> PathBuf {
    nyx_home().join("profiles").join(format!("{name}.toml"))
}

/// Profile default store: `~/.nyx/profiles/<name>/nyx.db`.
pub fn profile_db_path(name: &str) -> PathBuf {
    nyx_home().join("profiles").join(name).join("nyx.db")
}

/// Config path: `$NYX_CONFIG` when set, else the active profile's
/// file, else `~/.nyx/nyx.toml` (relative `.nyx/nyx.toml` fallback
/// when `$HOME` is unset).
pub fn config_path() -> PathBuf {
    if let Some(path) = std::env::var_os("NYX_CONFIG") {
        return PathBuf::from(path);
    }
    if let Some(profile) = active_profile() {
        return profile_config_path(&profile);
    }
    nyx_home().join("nyx.toml")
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
/// Whether a config key may be set: the known flat keys, or a plugin
/// toggle `plugin.<id>.enabled` (Batch 8; id chars `[a-z0-9:_-]+`).
pub fn config_key_allowed(key: &str) -> bool {
    if CONFIG_KNOWN_KEYS.contains(&key) {
        return true;
    }
    match key
        .strip_prefix("plugin.")
        .and_then(|r| r.strip_suffix(".enabled"))
    {
        Some(id) => {
            !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':'))
        }
        None => false,
    }
}

pub fn set_config_value(path: &Path, key: &str, value: &str) -> Result<(), ConfigError> {
    if !config_key_allowed(key) {
        return Err(ConfigError::Usage(format!(
            "unknown config key {key:?} (known: {}, plugin.<id>.enabled)",
            CONFIG_KNOWN_KEYS.join(", ")
        )));
    }
    if key.starts_with("plugin.") && value != "true" && value != "false" {
        return Err(ConfigError::Usage(format!(
            "plugin toggle values must be true|false, got {value:?}"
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
/// else the active profile's `~/.nyx/profiles/<name>/nyx.db`, else
/// `~/.nyx/nyx.db` (relative `.nyx/nyx.db` fallback when `$HOME` is
/// unset). Config parse errors fall through to the default.
pub fn default_db_path() -> PathBuf {
    if let Some(path) = std::env::var_os("NYX_DB") {
        return PathBuf::from(path);
    }
    if let Some(db) = load_config_lenient().get("db") {
        if !db.trim().is_empty() {
            return PathBuf::from(db.trim());
        }
    }
    if let Some(profile) = active_profile() {
        return profile_db_path(&profile);
    }
    nyx_home().join("nyx.db")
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
    /// LLM configuration status (Batch 4): configured-or-not with
    /// provider/endpoint-host/model only — never the API key.
    pub llm: String,
    /// Network posture statements.
    pub network: Vec<String>,
}

/// Doctor LLM line: configured-or-not, provider, endpoint host,
/// and model — the key's value is never shown (presence only).
pub fn llm_doctor_line() -> String {
    let cfg = nyx_llm::config::resolve_from_env_and_file();
    let desc = cfg.describe();
    if desc.configured {
        format!(
            "configured: provider={} endpoint={} model={} key_present={}",
            desc.provider.as_deref().unwrap_or("?"),
            desc.endpoint_host.as_deref().unwrap_or("?"),
            desc.model.as_deref().unwrap_or("?"),
            if desc.key_present { "yes" } else { "no" }
        )
    } else {
        "not configured (set [llm] provider/base_url/model in nyx.toml or NYX_LLM_PROVIDER/NYX_LLM_BASE_URL/NYX_LLM_MODEL)"
            .to_string()
    }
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
        llm: llm_doctor_line(),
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
    /// Target not found / target-state failure (exit 3).
    Target(String),
    /// Advertised but not configured/enabled (exit 3, §8 shape in main).
    ConfigRequired(String),
}

impl std::fmt::Display for PlatformCliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlatformCliError::Store(e) => write!(f, "{e}"),
            PlatformCliError::Jobs(e) => write!(f, "{e}"),
            PlatformCliError::Auth(e) => write!(f, "{e}"),
            PlatformCliError::Message(m) => write!(f, "{m}"),
            PlatformCliError::Target(m) => write!(f, "{m}"),
            PlatformCliError::ConfigRequired(m) => write!(f, "{m}"),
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

// ---------------------------------------------------------------------------
// Batch 8 additions: jobs / schedules / auth / recall / store gc+purge /
// export --everything / plugin registry / bench locator / studio opener.
// ---------------------------------------------------------------------------

async fn open_backend(
    db_path: &Path,
) -> PlatformResult<(std::sync::Arc<AnyStore>, nyx_store::AnyBlobStore)> {
    let backend_cfg = BackendConfig::from_env(|k| std::env::var(k).ok(), db_path.to_path_buf())?;
    let (store, blobs) = nyx_store::connect_backend(&backend_cfg).await?;
    let store = std::sync::Arc::new(store);
    store.init_schema().await?;
    Ok((store, blobs))
}

/// `nyx job ls` — newest first, optional state/op filters.
pub async fn job_ls(
    db_path: &Path,
    limit: usize,
    state: Option<&str>,
    op: Option<&str>,
) -> PlatformResult<Vec<nyx_iface::JobStatus>> {
    let store = open_platform_store(db_path).await?;
    let (auth, _) = platform_owner(&store).await?;
    let jobs = JobService::new(std::sync::Arc::clone(&store), std::sync::Arc::new(auth));
    let mut rows = jobs.list(limit, state).await?;
    if let Some(op) = op {
        rows.retain(|j| j.op == op);
    }
    Ok(rows)
}

/// `nyx job get` — one job's status (Target error when missing).
pub async fn job_get(db_path: &Path, job_id: &str) -> PlatformResult<nyx_iface::JobStatus> {
    let store = open_platform_store(db_path).await?;
    let (auth, _) = platform_owner(&store).await?;
    let jobs = JobService::new(std::sync::Arc::clone(&store), std::sync::Arc::new(auth));
    jobs.get(job_id)
        .await?
        .ok_or_else(|| PlatformCliError::Target(format!("job {job_id} not found")))
}

/// `nyx job cancel` — cancel, then return the resulting status
/// (idempotent for already-terminal jobs, mirroring REST).
pub async fn job_cancel(db_path: &Path, job_id: &str) -> PlatformResult<nyx_iface::JobStatus> {
    let store = open_platform_store(db_path).await?;
    let (auth, owner) = platform_owner(&store).await?;
    let jobs = JobService::new(std::sync::Arc::clone(&store), std::sync::Arc::new(auth));
    if jobs.get(job_id).await?.is_none() {
        return Err(PlatformCliError::Target(format!("job {job_id} not found")));
    }
    jobs.cancel(job_id, &owner, nyx_store::now_unix()).await?;
    jobs.get(job_id)
        .await?
        .ok_or_else(|| PlatformCliError::Target(format!("job {job_id} not found")))
}

/// `nyx job logs` — durable job_events rows (seq-ordered).
pub async fn job_logs(
    db_path: &Path,
    job_id: &str,
    limit: usize,
) -> PlatformResult<Vec<nyx_store::JobEventRecord>> {
    let store = open_platform_store(db_path).await?;
    if store.get_job(job_id).await?.is_none() {
        return Err(PlatformCliError::Target(format!("job {job_id} not found")));
    }
    Ok(store.list_job_events(job_id, 0, limit).await?)
}

/// `nyx schedule add` — cron-validated create; creator stamped (v6)
/// for execution-time grant derivation.
pub async fn schedule_add(
    db_path: &Path,
    op: &str,
    cron: &str,
    dataset: Option<String>,
    spec: serde_json::Value,
) -> PlatformResult<nyx_store::ScheduleRecord> {
    if op.trim().is_empty() {
        return Err(PlatformCliError::Message(
            "schedule op must not be empty".into(),
        ));
    }
    let now = nyx_store::now_unix();
    let next_due = nyx_jobs::cron_next_after(cron, now).map_err(PlatformCliError::Message)?;
    let store = open_platform_store(db_path).await?;
    let (auth, owner) = platform_owner(&store).await?;
    let rec = nyx_store::ScheduleRecord {
        id: format!("sch_{}_{}", now, std::process::id()),
        op: op.to_string(),
        spec: serde_json::to_string(&spec).unwrap_or_else(|_| "{}".into()),
        cron_expr: Some(cron.to_string()),
        every_seconds: None,
        dataset,
        enabled: true,
        next_due,
        created_at: now,
        created_by: Some(owner.id.clone()),
    };
    store.create_schedule_full(&rec).await?;
    auth.audit_best_effort(
        &owner.id,
        "schedule.create",
        &rec.id,
        "allow",
        &format!("{{\"op\":\"{op}\"}}"),
        now,
    )
    .await;
    Ok(rec)
}

/// `nyx schedule ls`.
pub async fn schedule_ls(db_path: &Path) -> PlatformResult<Vec<nyx_store::ScheduleRecord>> {
    let store = open_platform_store(db_path).await?;
    Ok(store.list_schedules().await?)
}

/// `nyx schedule rm`.
pub async fn schedule_rm(db_path: &Path, id: &str) -> PlatformResult<nyx_store::ScheduleRecord> {
    let store = open_platform_store(db_path).await?;
    let rec = store
        .get_schedule(id)
        .await?
        .ok_or_else(|| PlatformCliError::Target(format!("schedule {id} not found")))?;
    store.delete_schedule(id).await?;
    Ok(rec)
}

/// `nyx auth key create` — returns (principal, plaintext key ONCE).
pub async fn auth_key_create(
    db_path: &Path,
    name: &str,
    scopes: Vec<String>,
    budget_pages: Option<u64>,
    budget_requests: Option<u64>,
) -> PlatformResult<(nyx_iface::Principal, String)> {
    let store = open_platform_store(db_path).await?;
    let (auth, owner) = platform_owner(&store).await?;
    let created = auth
        .create_principal(
            &nyx_iface::CreatePrincipalRequest {
                name: name.to_string(),
                kind: nyx_iface::PrincipalKind::Agent,
                scopes,
                budget: nyx_iface::Budget {
                    max_pages_per_day: budget_pages,
                    max_requests_per_day: budget_requests,
                    llm_calls_per_day: None,
                    llm_tokens_per_day: None,
                },
            },
            &owner,
            nyx_store::now_unix(),
        )
        .await?;
    Ok((created.principal, created.api_key))
}

/// `nyx auth key list` — principals only; never keys or hashes.
pub async fn auth_key_list(db_path: &Path) -> PlatformResult<Vec<nyx_iface::Principal>> {
    let store = open_platform_store(db_path).await?;
    let (auth, owner) = platform_owner(&store).await?;
    Ok(auth.list_principals(&owner).await?)
}

/// `nyx auth key revoke` by principal id or unique name.
pub async fn auth_key_revoke(
    db_path: &Path,
    name_or_id: &str,
) -> PlatformResult<nyx_iface::Principal> {
    let store = open_platform_store(db_path).await?;
    let (auth, owner) = platform_owner(&store).await?;
    let rec = match store.get_principal(name_or_id).await? {
        Some(r) => r,
        None => store
            .get_principal_by_name(name_or_id)
            .await?
            .ok_or_else(|| {
                PlatformCliError::Target(format!("principal '{name_or_id}' not found"))
            })?,
    };
    auth.revoke_principal(&owner, &rec.id, nyx_store::now_unix())
        .await?;
    let mut principal = nyx_auth::principal_from_record(&rec);
    principal.revoked = true;
    Ok(principal)
}

/// `nyx recall <query>` — own-corpus lexical search (shared service).
pub async fn cli_recall(
    db_path: &Path,
    query: String,
    limit: u32,
    cursor: Option<String>,
    dataset: Option<String>,
) -> PlatformResult<nyx_iface::RecallResult> {
    let store = open_platform_store(db_path).await?;
    let req = nyx_iface::RecallRequest {
        query,
        limit,
        cursor,
    };
    // CLI personality acts as the platform owner: unscoped corpus.
    nyx_jobs::recall_text(&*store, &req, dataset.as_deref(), None)
        .await
        .map_err(|e| PlatformCliError::Message(e.to_string()))
}

// ------------------------------------------------------------------ store gc

/// Outcome of a `nyx store gc` sweep.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcReport {
    /// Blob-shaped files scanned under the blob root.
    pub scanned_blobs: usize,
    /// Orphan blobs found (not referenced by any snapshots row).
    pub orphan_blobs: usize,
    /// Bytes held by orphan blobs.
    pub orphan_bytes: u64,
    /// Orphans moved to `.trash/<ts>/` (0 on dry-run).
    pub trashed_blobs: usize,
    /// Files deleted from trash entries older than 7 days.
    pub deleted_trash_files: usize,
    /// Whether this was a dry run.
    pub dry_run: bool,
}

fn is_blob_relpath(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    parts.len() == 3
        && parts[0].len() == 2
        && parts[1].len() == 2
        && parts[2].len() == 64
        && parts
            .iter()
            .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn collect_blob_files(
    dir: &Path,
    root: &Path,
    out: &mut Vec<(String, PathBuf, u64)>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            if rel == ".trash" {
                continue;
            }
            collect_blob_files(&path, root, out)?;
        } else if path.is_file() && is_blob_relpath(&rel) {
            out.push((rel, path, entry.metadata()?.len()));
        }
    }
    Ok(())
}

fn count_files_recursive(dir: &Path) -> usize {
    let mut n = 0usize;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                n += count_files_recursive(&p);
            } else {
                n += 1;
            }
        }
    }
    n
}

const TRASH_RETENTION_SECS: i64 = 7 * 86_400;

/// `nyx store gc [--dry-run]` — orphan blobs (local backend) move to
/// `blobs/.trash/<unix-ts>/`; trash older than 7 days is deleted.
pub async fn store_gc(db_path: &Path, dry_run: bool) -> PlatformResult<GcReport> {
    let (store, blobs) = open_backend(db_path).await?;
    let root = match &blobs {
        nyx_store::AnyBlobStore::Local(lb) => lb.root().to_path_buf(),
        nyx_store::AnyBlobStore::S3(_) => {
            return Err(PlatformCliError::ConfigRequired(
                "store gc supports the local blob backend only (S3 backend GC is not implemented)"
                    .into(),
            ));
        }
    };
    let referenced: HashSet<String> = store.list_snapshot_relpaths().await?.into_iter().collect();
    let mut files: Vec<(String, PathBuf, u64)> = Vec::new();
    if root.exists() {
        collect_blob_files(&root, &root, &mut files)
            .map_err(|e| PlatformCliError::Store(StoreError::Io(e)))?;
    }
    let now = nyx_store::now_unix();
    let orphans: Vec<&(String, PathBuf, u64)> = files
        .iter()
        .filter(|(rel, _, _)| !referenced.contains(rel))
        .collect();
    let mut report = GcReport {
        scanned_blobs: files.len(),
        orphan_blobs: orphans.len(),
        orphan_bytes: orphans.iter().map(|(_, _, n)| *n).sum(),
        dry_run,
        ..Default::default()
    };
    if !dry_run {
        if !orphans.is_empty() {
            let trash_root = root.join(".trash").join(now.to_string());
            for (rel, abs, _) in &orphans {
                let dest = trash_root.join(rel);
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| PlatformCliError::Store(StoreError::Io(e)))?;
                }
                std::fs::rename(abs, &dest)
                    .map_err(|e| PlatformCliError::Store(StoreError::Io(e)))?;
                report.trashed_blobs += 1;
            }
        }
        // Retention sweep: delete trash entries older than 7 days.
        let trash_base = root.join(".trash");
        if trash_base.is_dir() {
            for entry in std::fs::read_dir(&trash_base)
                .map_err(|e| PlatformCliError::Store(StoreError::Io(e)))?
                .flatten()
            {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if let Ok(ts) = name.parse::<i64>() {
                    if now - ts > TRASH_RETENTION_SECS {
                        report.deleted_trash_files += count_files_recursive(&p);
                        std::fs::remove_dir_all(&p)
                            .map_err(|e| PlatformCliError::Store(StoreError::Io(e)))?;
                    }
                }
            }
        }
    }
    Ok(report)
}

/// Outcome of a `nyx store purge` erasure.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PurgeReport {
    /// URLs read from the url-set file (non-comment lines).
    pub urls: usize,
    /// Rows deleted per table.
    pub pages: u64,
    pub dataset_items: u64,
    pub frontier: u64,
    /// Orphan snapshot blobs moved to trash (local backend only).
    pub blobs_trashed: usize,
    /// True when the blob backend is local (trash applied).
    pub blob_backend_local: bool,
}

/// `nyx store purge --url-set <file>` — delete rows for the listed
/// URLs, then trash blobs of snapshots left unreferenced.
pub async fn store_purge(db_path: &Path, url_set: &Path) -> PlatformResult<PurgeReport> {
    let raw =
        std::fs::read_to_string(url_set).map_err(|e| PlatformCliError::Store(StoreError::Io(e)))?;
    let mut urls: Vec<String> = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        urls.push(nyx_crawl::canonicalize_url(t).unwrap_or_else(|| t.to_string()));
    }
    let (store, blobs) = open_backend(db_path).await?;
    let outcome = store.purge_urls(&urls).await?;
    let mut report = PurgeReport {
        urls: urls.len(),
        pages: outcome.pages,
        dataset_items: outcome.dataset_items,
        frontier: outcome.frontier,
        ..Default::default()
    };
    if let nyx_store::AnyBlobStore::Local(lb) = &blobs {
        report.blob_backend_local = true;
        let root = lb.root().to_path_buf();
        let now = nyx_store::now_unix();
        for snap in &outcome.orphan_snapshot_ids {
            let Ok(rel) = nyx_store::blob::blob_relpath(snap) else {
                continue;
            };
            let abs = root.join(&rel);
            if abs.exists() {
                let dest = root.join(".trash").join(now.to_string()).join(&rel);
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| PlatformCliError::Store(StoreError::Io(e)))?;
                }
                std::fs::rename(&abs, &dest)
                    .map_err(|e| PlatformCliError::Store(StoreError::Io(e)))?;
                report.blobs_trashed += 1;
            }
        }
    }
    Ok(report)
}

// ------------------------------------------------------------------ export

/// Manifest written by `nyx export --everything`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ExportManifest {
    /// Export time (RFC 3339 UTC).
    pub created_at: String,
    /// Datasets exported with live item counts.
    pub datasets: Vec<ExportDatasetEntry>,
    /// Jobs exported (rows in jobs.jsonl).
    pub jobs: usize,
    /// Audit rows exported (rows in audit.jsonl).
    pub audit: usize,
    /// Snapshot blobs copied (rows in snapshots/).
    pub snapshots: usize,
    /// Snapshot rows whose blob bytes were missing (skipped copies).
    pub missing_blobs: usize,
}

/// One dataset entry in the export manifest.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ExportDatasetEntry {
    /// Dataset name.
    pub name: String,
    /// Live item count at export time.
    pub item_count: i64,
}

/// `nyx export --everything <dir>` — full local dump (copy, not move).
/// Refuses a non-empty target directory unless `force` is set.
pub async fn export_everything(
    db_path: &Path,
    dir: &Path,
    force: bool,
) -> PlatformResult<ExportManifest> {
    if dir.exists() && !force {
        let non_empty = std::fs::read_dir(dir)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false);
        if non_empty {
            return Err(PlatformCliError::Message(format!(
                "target directory {} is not empty (use --force to overwrite into it)",
                dir.display()
            )));
        }
    }
    let (store, blobs) = open_backend(db_path).await?;
    let io_err = |e: std::io::Error| PlatformCliError::Store(StoreError::Io(e));
    std::fs::create_dir_all(dir.join("datasets")).map_err(io_err)?;
    std::fs::create_dir_all(dir.join("snapshots")).map_err(io_err)?;

    // Datasets as NDJSON.
    let mut manifest_datasets = Vec::new();
    for ds in store.list_datasets().await? {
        let mut lines = String::new();
        let mut after: Option<(i64, i64, String)> = None;
        loop {
            let page = store
                .list_dataset_items_page(&ds.name, after.clone(), 500)
                .await?;
            if page.is_empty() {
                break;
            }
            for item in &page {
                lines.push_str(&format!(
                    "{}\n",
                    serde_json::json!({
                        "url": item.url_key,
                        "snapshot_id": item.snapshot_id,
                        "payload": item.payload.as_deref()
                            .and_then(|p| serde_json::from_str::<serde_json::Value>(p).ok())
                            .unwrap_or(serde_json::Value::Null),
                        "seq": item.seq,
                    })
                ));
            }
            let last = page.last().expect("non-empty page");
            after = Some((last.created_at, last.seq, last.url_key.clone()));
        }
        let safe = ds.name.replace(['/', '\\'], "_");
        std::fs::write(dir.join("datasets").join(format!("{safe}.jsonl")), lines)
            .map_err(io_err)?;
        manifest_datasets.push(ExportDatasetEntry {
            name: ds.name.clone(),
            item_count: ds.item_count,
        });
    }

    // Jobs as NDJSON (keyset walk).
    let mut jobs_lines = String::new();
    let mut jobs_count = 0usize;
    let mut after: Option<(i64, String)> = None;
    loop {
        let page = store
            .list_jobs_keyset(500, None, None, after.clone())
            .await?;
        if page.is_empty() {
            break;
        }
        for j in &page {
            jobs_lines.push_str(&format!(
                "{}\n",
                serde_json::json!({
                    "id": j.id, "op": j.op, "state": j.state,
                    "spec": serde_json::from_str::<serde_json::Value>(&j.spec).unwrap_or(serde_json::Value::Null),
                    "submitted_by": j.submitted_by, "dataset": j.dataset,
                    "created_at": nyx_auth::rfc3339(j.created_at),
                    "updated_at": nyx_auth::rfc3339(j.updated_at),
                    "pages": j.pages, "queued": j.queued, "errors": j.errors,
                })
            ));
            jobs_count += 1;
        }
        let last = page.last().expect("non-empty page");
        after = Some((last.created_at, last.id.clone()));
    }
    std::fs::write(dir.join("jobs.jsonl"), jobs_lines).map_err(io_err)?;

    // Audit as NDJSON (newest first, as listed).
    let audit_rows = store.list_audit(1_000_000).await?;
    let mut audit_lines = String::new();
    for a in &audit_rows {
        audit_lines.push_str(&format!(
            "{}\n",
            serde_json::json!({
                "id": a.id, "principal_id": a.principal_id, "action": a.action,
                "target": a.target, "decision": a.decision,
                "detail": serde_json::from_str::<serde_json::Value>(&a.detail_json).unwrap_or(serde_json::Value::Null),
                "created_at": nyx_auth::rfc3339(a.created_at),
            })
        ));
    }
    std::fs::write(dir.join("audit.jsonl"), &audit_lines).map_err(io_err)?;

    // Snapshot blob copies (referenced relpaths -> bytes by id).
    let mut snapshots_copied = 0usize;
    let mut missing_blobs = 0usize;
    for rel in store.list_snapshot_relpaths().await? {
        let hex = rel.rsplit('/').next().unwrap_or_default();
        let snap_id = format!("sha256:{hex}");
        match nyx_store::BlobStore::get(&blobs, &snap_id).await? {
            Some(bytes) => {
                std::fs::write(dir.join("snapshots").join(format!("{hex}.bin")), bytes)
                    .map_err(io_err)?;
                snapshots_copied += 1;
            }
            None => missing_blobs += 1,
        }
    }

    let manifest = ExportManifest {
        created_at: nyx_auth::rfc3339(nyx_store::now_unix()),
        datasets: manifest_datasets,
        jobs: jobs_count,
        audit: audit_rows.len(),
        snapshots: snapshots_copied,
        missing_blobs,
    };
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest).unwrap_or_default(),
    )
    .map_err(io_err)?;
    Ok(manifest)
}

// ------------------------------------------------------------------ plugins

/// One extraction-strategy slot in the v1 plugin registry.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PluginInfo {
    /// Strategy/plugin id (`css`, `xpath`, `jsonld`, `auto`, `llm:<provider>`).
    pub id: String,
    /// `builtin` (ladder strategy) or `slot` (configuration-only).
    pub kind: String,
    /// Effective enabled state (config `plugin.<id>.enabled`, default on
    /// for builtins, off for llm slots).
    pub enabled: bool,
    /// Honest status note.
    pub note: String,
}

/// The v1 plugin registry evaluated against a config map.
pub fn plugin_registry_with(config: &BTreeMap<String, String>) -> Vec<PluginInfo> {
    let toggled = |id: &str| {
        config
            .get(&format!("plugin.{id}.enabled"))
            .map(|v| v == "true")
    };
    let mut out: Vec<PluginInfo> = Vec::new();
    for id in ["auto", "css", "xpath", "jsonld"] {
        out.push(PluginInfo {
            id: id.to_string(),
            kind: "builtin".to_string(),
            enabled: toggled(id).unwrap_or(true),
            note: "built-in extraction ladder strategy".to_string(),
        });
    }
    for id in ["llm:openai", "llm:anthropic"] {
        out.push(PluginInfo {
            id: id.to_string(),
            kind: "slot".to_string(),
            enabled: false,
            note: "configuration_required: LLM strategies land in Phase 3".to_string(),
        });
    }
    out
}

/// The v1 plugin registry against the live config file.
pub fn plugin_registry() -> Vec<PluginInfo> {
    plugin_registry_with(&load_config_lenient())
}

/// Whether a strategy plugin is enabled in config (default: enabled).
pub fn plugin_enabled(id: &str) -> bool {
    load_config_lenient()
        .get(&format!("plugin.{id}.enabled"))
        .map(|v| v == "true")
        .unwrap_or(true)
}

/// Persist a plugin toggle (`plugin.<id>.enabled`) in the config file.
/// Builtin strategies only; llm slots refuse honestly until Phase 3.
pub fn plugin_set_enabled(id: &str, enabled: bool) -> PlatformResult<PluginInfo> {
    let registry = plugin_registry();
    let info = registry
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| {
            PlatformCliError::Message(format!(
                "unknown plugin '{id}' (known: {})",
                registry
                    .iter()
                    .map(|p| p.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })?
        .clone();
    if info.kind == "slot" {
        return Err(PlatformCliError::ConfigRequired(format!(
            "plugin '{id}' is a configuration slot: {note}",
            note = info.note
        )));
    }
    set_config_value(
        &config_path(),
        &format!("plugin.{id}.enabled"),
        if enabled { "true" } else { "false" },
    )
    .map_err(|e| match e {
        ConfigError::Usage(m) => PlatformCliError::Message(m),
        other => PlatformCliError::Store(StoreError::Blob(other.to_string())),
    })?;
    Ok(PluginInfo { enabled, ..info })
}

// ------------------------------------------------------------------ bench

/// Locate the `nyx-bench` harness binary: `$NYX_BENCH`, else a sibling
/// of the current executable, else PATH. (No cli→bench-harness edge.)
pub fn bench_binary() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("NYX_BENCH") {
        if !v.is_empty() {
            return Some(PathBuf::from(v));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("nyx-bench");
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    let path_var = std::env::var_os("PATH");
    find_on_path(&["nyx-bench"], path_var.as_deref())
        .into_iter()
        .next()
        .map(PathBuf::from)
}

// ------------------------------------------------------------------ studio

/// Result of a successful `nyx studio` launch (child still running
/// when returned in error-free operation is *not* the case: this
/// helper waits for the child to exit before returning).
#[derive(Debug, Clone)]
pub struct StudioInfo {
    /// Studio URL printed for the user.
    pub url: String,
    /// Loopback port the child serves on.
    pub port: u16,
}

fn tcp_http_ok(port: u16, path: &str) -> bool {
    use std::io::{BufRead, BufReader};
    let mut stream = match std::net::TcpStream::connect(("127.0.0.1", port)) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let req = format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n");
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return false;
    }
    first.contains(" 200")
}

fn free_loopback_port() -> std::io::Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

/// `nyx studio` — spawn this binary's `serve` on a free loopback port
/// (or `--port`), wait for `/healthz`, print the Studio URL, open the
/// browser unless `no_open`, then wait for the child. Terminal Ctrl-C
/// reaches the whole foreground process group (child included).
pub async fn studio_open(
    db_path: &Path,
    port: Option<u16>,
    no_open: bool,
) -> Result<StudioInfo, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
    let chosen = match port {
        Some(p) => p,
        None => free_loopback_port().map_err(|e| format!("pick free port: {e}"))?,
    };
    let url = format!("http://127.0.0.1:{chosen}/ui/");
    let tmpdir = std::env::temp_dir().join(format!("nyx-studio-{}", std::process::id()));
    std::fs::create_dir_all(&tmpdir).map_err(|e| format!("temp dir: {e}"))?;
    let log_path = tmpdir.join("serve.log");
    let log_file = std::fs::File::create(&log_path).map_err(|e| format!("serve log: {e}"))?;
    let mut child = std::process::Command::new(&exe)
        .args(["serve", "--addr", &format!("127.0.0.1:{chosen}")])
        .env("NYX_DB", db_path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::from(log_file))
        .spawn()
        .map_err(|e| format!("spawn `{}` serve: {e}", exe.display()))?;

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(code) = child.try_wait().map_err(|e| e.to_string())? {
            let tail = std::fs::read_to_string(&log_path).unwrap_or_default();
            return Err(format!(
                "nyx serve exited early ({code}); log tail: {}",
                tail.chars()
                    .rev()
                    .take(1000)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect::<String>()
            ));
        }
        if tcp_http_ok(chosen, "/healthz") {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let tail = std::fs::read_to_string(&log_path).unwrap_or_default();
            return Err(format!(
                "nyx serve did not become healthy on 127.0.0.1:{chosen} within 30s; log tail: {}",
                tail.chars()
                    .rev()
                    .take(1000)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect::<String>()
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    println!("Nyx Studio: {url}");
    if !no_open {
        let (opener, args): (&str, Vec<String>) = if cfg!(target_os = "macos") {
            ("open", vec![url.clone()])
        } else if cfg!(target_os = "windows") {
            (
                "cmd",
                vec!["/C".into(), "start".into(), "".into(), url.clone()],
            )
        } else {
            ("xdg-open", vec![url.clone()])
        };
        match std::process::Command::new(opener).args(&args).spawn() {
            Ok(_) => {}
            Err(e) => {
                eprintln!("warning: could not open browser ({opener}: {e}); URL above still works")
            }
        }
    }

    child
        .wait()
        .map_err(|e| format!("wait for serve child: {e}"))?;
    Ok(StudioInfo { url, port: chosen })
}

/// Resolve the MCP stdio principal (Batch 4): `--as-owner` only on a
/// TTY (stdin+stdout), `--agent <name>` must exist and be live;
/// neither is a usage error (fail closed, never silently owner).
///
/// Startup authentication is audited (R4, Phase 3 Batch 0): every
/// resolution outcome lands an `authn.success` / `authn.failure` row
/// (target `mcp.stdio`) before this function returns or fails, so
/// stdio launches are as accountable as HTTP bearer authentication.
/// Unresolved-agent failures audit under principal `unresolved`
/// with the attempted name in the detail (ids only, no secrets);
/// if the audit append itself fails, `audit_best_effort` still
/// counts/logs it (the launch error follows either way).
/// Build the embedded session service for `nyx session …` (CLI one-shot
/// host, architecture §1.6): store-backed, owner principal, real
/// Chromium factory. Returns `ConfigRequired` honestly when no browser
/// is discoverable (never a fake success). Loopback fixture grants in
/// tests ride via `NYX_SESSION_ALLOW_LOOPBACK=127.0.0.1` (host config,
/// exact-host, reason-stamped — the same posture as render grants).
pub async fn session_service_for_cli(
    db_path: &Path,
) -> PlatformResult<(
    std::sync::Arc<nyx_session::SessionService<AnyStore>>,
    Principal,
)> {
    let executable = discover_browser().ok_or_else(|| {
        PlatformCliError::ConfigRequired(
            "no Chromium browser found: install Chromium/Chrome, set NYX_CHROMIUM_PATH, or run `nyx doctor` to see discovery paths".to_string(),
        )
    })?;
    let store = open_platform_store(db_path).await?;
    let auth = std::sync::Arc::new(PrincipalService::new(std::sync::Arc::clone(&store)));
    let owner = auth.bootstrap_owner(nyx_store::now_unix()).await?;
    let audit_sink = std::sync::Arc::new(nyx_session::PrincipalAuditSink::new(Arc::clone(&auth)));
    let mut factory = nyx_session::ChromiumDriverFactory::new(
        Some(executable),
        std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1"),
    );
    if let Ok(hosts) = std::env::var("NYX_SESSION_ALLOW_LOOPBACK") {
        for host in hosts.split(',').map(str::trim).filter(|h| !h.is_empty()) {
            factory.private_grants.push(nyx_render::RenderGrant {
                scheme: "http".to_string(),
                host: host.to_string(),
                port: None,
                reason: format!("cli session loopback grant principal {}", owner.id),
            });
            factory.private_grants.push(nyx_render::RenderGrant {
                scheme: "https".to_string(),
                host: host.to_string(),
                port: None,
                reason: format!("cli session loopback grant principal {}", owner.id),
            });
        }
    }
    let config = nyx_session::SessionConfig {
        cdp_allowlist: std::env::var("NYX_SESSION_CDP_ALLOWLIST")
            .map(|v| {
                v.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        ..nyx_session::SessionConfig::default()
    };
    // Batch 2: attach the vault lease/profile surfaces. The owner
    // passphrase comes from NYX_VAULT_PASSPHRASE (owner-local host
    // processes only); unlock failure leaves the vault locked and
    // credential/profile actions deny typed — never a prompt here.
    let vault = std::sync::Arc::new(nyx_vault::VaultService::new(std::sync::Arc::clone(&store)));
    if let Ok(passphrase) = std::env::var("NYX_VAULT_PASSPHRASE") {
        if let Err(e) = vault.unlock(&passphrase).await {
            eprintln!("warning: nyx CLI session host: vault remains locked: {e}");
        }
    }
    let credentials: std::sync::Arc<dyn nyx_vault::CredentialProvider> = vault.clone();
    let profiles: std::sync::Arc<dyn nyx_vault::ProfileProvider> = vault;
    let service = std::sync::Arc::new(
        nyx_session::SessionService::new(
            std::sync::Arc::clone(&store),
            Arc::clone(&auth),
            audit_sink,
            Arc::new(factory),
            config,
        )
        .with_vault_providers(credentials, profiles),
    );
    Ok((service, owner))
}

/// `nyx session create` (embedded one-shot host): create a real session
/// and print its `SessionInfo` JSON. The browser lives only for this
/// invocation (CLI sessions are one-shot by design, architecture §1.6);
/// the durable row + ActionLog persist for inspection/replay.
pub async fn session_create_cli(
    db_path: &Path,
    req: &nyx_iface::CreateSessionRequest,
) -> PlatformResult<nyx_iface::SessionInfo> {
    let (service, owner) = session_service_for_cli(db_path).await?;
    service
        .create_session(&owner, req)
        .await
        .map_err(session_cli_error)
}

/// `nyx session run <script.yaml>` (embedded one-shot host):
/// create → run steps → close in one process (architecture §1.6).
pub async fn session_run_cli(
    db_path: &Path,
    script_text: &str,
) -> PlatformResult<(nyx_iface::SessionInfo, Vec<nyx_iface::ActionResult>)> {
    let script = nyx_session::script::parse_script(script_text)
        .map_err(|e| PlatformCliError::Message(format!("session script: {e}")))?;
    let (service, owner) = session_service_for_cli(db_path).await?;
    service
        .run_script(&owner, &script)
        .await
        .map_err(session_cli_error)
}

fn vault_cli_error(e: nyx_vault::VaultError) -> PlatformCliError {
    match e {
        nyx_vault::VaultError::Store(s) => PlatformCliError::Store(s),
        nyx_vault::VaultError::PermissionDenied(_) => {
            PlatformCliError::Auth(nyx_auth::AuthError::ScopeMissing {
                scope: "owner".to_string(),
            })
        }
        nyx_vault::VaultError::NotFound => {
            PlatformCliError::Target("vault secret or profile not found".to_string())
        }
        other if other.code() == "configuration_required" => {
            PlatformCliError::ConfigRequired(other.to_string())
        }
        other => PlatformCliError::Message(other.to_string()),
    }
}

/// Vault service + owner principal for `nyx vault …` / `nyx profile …`
/// (Batch 2): the CLI runs as the local owner; the passphrase is
/// resolved by the binary (env `NYX_VAULT_PASSPHRASE` or TTY prompt)
/// and never logged. `passphrase = None` leaves the vault locked
/// (describe/list paths still work).
pub async fn vault_service_for_cli(
    db_path: &Path,
    passphrase: Option<&str>,
) -> PlatformResult<(Arc<nyx_vault::VaultService<AnyStore>>, Principal)> {
    let store = open_platform_store(db_path).await?;
    let auth = Arc::new(PrincipalService::new(Arc::clone(&store)));
    let owner = auth.bootstrap_owner(nyx_store::now_unix()).await?;
    let service = Arc::new(nyx_vault::VaultService::new(store));
    if let Some(passphrase) = passphrase {
        service.unlock(passphrase).await.map_err(vault_cli_error)?;
    }
    Ok((service, owner))
}

/// `nyx vault init`: create the vault header (production KDF params).
pub async fn vault_init_cli(db_path: &Path, passphrase: &str) -> PlatformResult<()> {
    let (service, _owner) = vault_service_for_cli(db_path, None).await?;
    service
        .initialise(
            passphrase,
            nyx_vault::KdfParams::default(),
            nyx_store::now_unix(),
        )
        .await
        .map_err(vault_cli_error)
}

/// `nyx vault set`: seal one origin-bound secret (value resolved by
/// the binary from env/TTY — never an argv string, never logged).
#[allow(clippy::too_many_arguments)]
pub async fn vault_set_cli(
    db_path: &Path,
    passphrase: &str,
    alias: &str,
    key_name: &str,
    value: &str,
    origins: &[String],
) -> PlatformResult<nyx_vault::SecretDescribe> {
    let (service, owner) = vault_service_for_cli(db_path, Some(passphrase)).await?;
    service
        .set_secret(
            &owner,
            alias,
            key_name,
            value,
            origins,
            nyx_store::now_unix(),
        )
        .await
        .map_err(vault_cli_error)
}

/// `nyx vault list`: describe-only references (no values exist to show).
pub async fn vault_list_cli(db_path: &Path) -> PlatformResult<Vec<nyx_vault::SecretDescribe>> {
    let (service, owner) = vault_service_for_cli(db_path, None).await?;
    service.list_secrets(&owner).await.map_err(vault_cli_error)
}

/// `nyx vault delete`: remove one secret by reference.
pub async fn vault_delete_cli(
    db_path: &Path,
    passphrase: &str,
    alias: &str,
    key_name: &str,
) -> PlatformResult<bool> {
    let (service, owner) = vault_service_for_cli(db_path, Some(passphrase)).await?;
    service
        .delete_secret(&owner, alias, key_name)
        .await
        .map_err(vault_cli_error)
}

/// `nyx vault rotate`: re-wrap under a new passphrase (params upgrade).
pub async fn vault_rotate_cli(
    db_path: &Path,
    passphrase: &str,
    new_passphrase: &str,
) -> PlatformResult<()> {
    let (service, owner) = vault_service_for_cli(db_path, Some(passphrase)).await?;
    service
        .rotate_passphrase(
            &owner,
            new_passphrase,
            nyx_vault::KdfParams::default(),
            nyx_store::now_unix(),
        )
        .await
        .map_err(vault_cli_error)
}

/// `nyx profile create`: new profile (owner principal). The
/// IndexedDB flag is a stored label only — no claim, no restore.
pub async fn profile_create_cli(
    db_path: &Path,
    name: &str,
    credentialed: bool,
    experimental_indexeddb: bool,
) -> PlatformResult<nyx_vault::ProfileMeta> {
    let (service, owner) = vault_service_for_cli(db_path, None).await?;
    service
        .create_profile(
            &owner,
            name,
            credentialed,
            experimental_indexeddb,
            nyx_store::now_unix(),
        )
        .await
        .map_err(vault_cli_error)
}

/// `nyx profile ls`: describe-only profile metadata.
pub async fn profile_list_cli(db_path: &Path) -> PlatformResult<Vec<nyx_vault::ProfileMeta>> {
    let (service, owner) = vault_service_for_cli(db_path, None).await?;
    service.list_profiles(&owner).await.map_err(vault_cli_error)
}

/// `nyx profile grant <profile> <principal>`: ACL-grant mount access.
pub async fn profile_grant_cli(
    db_path: &Path,
    profile_ref: &str,
    principal_ref: &str,
) -> PlatformResult<nyx_vault::ProfileMeta> {
    let (service, owner) = vault_service_for_cli(db_path, None).await?;
    let meta = service
        .profile_meta(profile_ref)
        .await
        .map_err(vault_cli_error)?
        .ok_or_else(|| PlatformCliError::Target("profile not found".to_string()))?;
    let store = open_platform_store(db_path).await?;
    let principal_id = match store.get_principal_by_name(principal_ref).await? {
        Some(rec) => rec.id,
        None => match store.get_principal(principal_ref).await? {
            Some(rec) => rec.id,
            None => return Err(PlatformCliError::Target("principal not found".to_string())),
        },
    };
    service
        .grant_profile(&owner, &meta.id, &principal_id)
        .await
        .map_err(vault_cli_error)?;
    Ok(meta)
}

/// `nyx recipe learn --schema <file> <snapshot-files…>`:
/// deterministic heuristic learning over a frozen file set into a
/// versioned store row (schema v9). The training files are the
/// caller's frozen set — learning never sees any other pages.
/// There is deliberately no `recipe import` command in v1 (F-1:
/// the public import surface is gated on a product-spec §8
/// amendment; export + store-load are the internal boundary).
pub async fn recipe_learn_cli(
    db_path: &Path,
    schema_path: &Path,
    files: &[std::path::PathBuf],
) -> PlatformResult<nyx_extract::Recipe> {
    let schema_text = std::fs::read_to_string(schema_path)
        .map_err(|e| PlatformCliError::Message(format!("cannot read schema file: {e}")))?;
    let schema: serde_json::Value = serde_json::from_str(&schema_text)
        .map_err(|e| PlatformCliError::Message(format!("schema file is not valid JSON: {e}")))?;
    let mut inputs: Vec<nyx_extract::LearnInput> = Vec::new();
    for file in files {
        let html = std::fs::read_to_string(file).map_err(|e| {
            PlatformCliError::Message(format!("cannot read snapshot {file:?}: {e}"))
        })?;
        inputs.push(nyx_extract::LearnInput {
            snapshot_id: nyx_extract::snapshot_id_for_html(&html),
            html,
        });
    }
    let recipe = nyx_extract::learn_recipe(&inputs, &schema).map_err(PlatformCliError::Message)?;
    let store = open_platform_store(db_path).await?;
    let record = nyx_store::RecipeVersionRecord {
        id: recipe.recipe_id.clone(),
        version: i64::from(recipe.version),
        recipe_hash: recipe.recipe_hash.clone(),
        artefact_json: nyx_extract::recipe_to_json(&recipe).map_err(PlatformCliError::Message)?,
        provenance_json: serde_json::json!({
            "learner_version": recipe.learner_version,
            "pipeline_version": recipe.pipeline_version,
            "schema_hash": recipe.schema_hash,
            "source_snapshots": recipe.source_snapshots,
        })
        .to_string(),
        created_at: nyx_store::now_unix(),
    };
    store.create_recipe_version(&record).await?;
    Ok(recipe)
}

/// `nyx recipe ls`: stored recipe versions (id/version/hash only —
/// the artefact bodies are fetched via `show`/`export`).
pub async fn recipe_list_cli(
    db_path: &Path,
) -> PlatformResult<Vec<nyx_store::RecipeVersionRecord>> {
    let store = open_platform_store(db_path).await?;
    store.list_recipe_versions().await.map_err(Into::into)
}

/// `nyx recipe show <id>`: load the latest stored artefact and
/// fully validate it (allowlist + hash pin) before returning it —
/// a tampered or off-allowlist row is a typed rejection, never
/// recipe output.
pub async fn recipe_show_cli(db_path: &Path, id: &str) -> PlatformResult<nyx_extract::Recipe> {
    let store = open_platform_store(db_path).await?;
    let record = store
        .latest_recipe_version(id)
        .await?
        .ok_or_else(|| PlatformCliError::Target(format!("recipe '{id}' not found in store")))?;
    nyx_extract::parse_recipe_json(&record.artefact_json).map_err(PlatformCliError::Message)
}

/// `nyx recipe export <id> --out <file>`: write the validated
/// artefact in the internal JSON file format. Export only — the
/// matching import surface stays gated (F-1).
pub async fn recipe_export_cli(
    db_path: &Path,
    id: &str,
    out: &Path,
) -> PlatformResult<nyx_extract::Recipe> {
    let recipe = recipe_show_cli(db_path, id).await?;
    let text = nyx_extract::recipe_to_json(&recipe).map_err(PlatformCliError::Message)?;
    std::fs::write(out, text)
        .map_err(|e| PlatformCliError::Message(format!("cannot write export file: {e}")))?;
    Ok(recipe)
}

/// `nyx answer` (Batch 4): cited answer over the local store's
/// snapshots as the owner principal. Unconfigured LLM config is
/// the honest `ConfigRequired` (exit 3), never a fake answer.
pub async fn answer_cli(
    db_path: &Path,
    req: &nyx_iface::AnswerRequest,
) -> PlatformResult<nyx_iface::AnswerResult> {
    let store = open_platform_store(db_path).await?;
    let auth = std::sync::Arc::new(nyx_auth::PrincipalService::<nyx_store::AnyStore>::new(
        std::sync::Arc::clone(&store),
    ));
    let owner = auth.bootstrap_owner(nyx_store::now_unix()).await?;
    let mut jobs = nyx_jobs::JobService::new(std::sync::Arc::clone(&store), Arc::clone(&auth));
    jobs.configure_llm_from_operator_config()
        .map_err(|e| PlatformCliError::Message(e.to_string()))?;
    jobs.answer(&owner, req, nyx_store::now_unix())
        .await
        .map_err(|e| match e {
            nyx_jobs::AnswerError::Unconfigured(m) => PlatformCliError::ConfigRequired(m),
            nyx_jobs::AnswerError::Auth(a) => PlatformCliError::Auth(a),
            nyx_jobs::AnswerError::Store(s) => PlatformCliError::Store(s),
            nyx_jobs::AnswerError::NotFound(m) => PlatformCliError::Target(m),
            nyx_jobs::AnswerError::InvalidRequest(m) => PlatformCliError::Message(m),
            nyx_jobs::AnswerError::Provider(e) => {
                PlatformCliError::Message(format!("llm provider error ({})", e.kind()))
            }
        })
}

fn session_cli_error(e: nyx_session::SessionError) -> PlatformCliError {
    match &e {
        nyx_session::SessionError::NotFound => PlatformCliError::Target("session not found".into()),
        nyx_session::SessionError::ConfigurationRequired(m)
        | nyx_session::SessionError::NotYetAvailable(m) => {
            PlatformCliError::ConfigRequired(m.clone())
        }
        nyx_session::SessionError::InvalidRequest(m) => PlatformCliError::Message(m.clone()),
        nyx_session::SessionError::ScopeMissing(s) => {
            PlatformCliError::Auth(nyx_auth::AuthError::ScopeMissing { scope: s.clone() })
        }
        nyx_session::SessionError::Auth(a) => PlatformCliError::Auth(match a {
            nyx_auth::AuthError::ScopeMissing { scope } => nyx_auth::AuthError::ScopeMissing {
                scope: scope.clone(),
            },
            _ => nyx_auth::AuthError::Revoked,
        }),
        nyx_session::SessionError::Store(s) => PlatformCliError::Store(match s {
            nyx_store::StoreError::Busy => nyx_store::StoreError::Busy,
            nyx_store::StoreError::LeaseLost => nyx_store::StoreError::LeaseLost,
            other => nyx_store::StoreError::Blob(other.to_string()),
        }),
        _ => PlatformCliError::Message(e.detail().message.clone()),
    }
}

pub async fn mcp_principal(
    db_path: &Path,
    agent: Option<&str>,
    as_owner: bool,
) -> PlatformResult<Principal> {
    use std::io::IsTerminal as _;
    let store = open_platform_store(db_path).await?;
    let auth = PrincipalService::new(std::sync::Arc::clone(&store));
    let now = nyx_store::now_unix();
    if as_owner {
        if !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
            auth.audit_best_effort(
                "unresolved",
                "authn.failure",
                "mcp.stdio",
                "deny",
                "{\"via\":\"stdio_owner\",\"reason\":\"tty_required\"}",
                now,
            )
            .await;
            return Err(PlatformCliError::Message(
                "--as-owner requires an interactive TTY (stdin and stdout); use --agent for non-interactive launches"
                    .into(),
            ));
        }
        let owner = auth.bootstrap_owner(now).await?;
        auth.audit_best_effort(
            &owner.id,
            "authn.success",
            "mcp.stdio",
            "allow",
            "{\"via\":\"stdio_owner\"}",
            now,
        )
        .await;
        return Ok(owner);
    }
    let Some(name) = agent else {
        auth.audit_best_effort(
            "unresolved",
            "authn.failure",
            "mcp.stdio",
            "deny",
            "{\"via\":\"stdio_agent\",\"reason\":\"missing_agent\"}",
            now,
        )
        .await;
        return Err(PlatformCliError::Message(
            "nyx mcp requires --agent <name> (provisioned agent principal) or --as-owner on a TTY"
                .into(),
        ));
    };
    let Some(rec) = store.get_principal_by_name(name).await? else {
        auth.audit_best_effort(
            "unresolved",
            "authn.failure",
            "mcp.stdio",
            "deny",
            &format!(
                "{{\"via\":\"stdio_agent\",\"reason\":\"agent_not_found\",\"agent\":\"{name}\"}}"
            ),
            now,
        )
        .await;
        return Err(PlatformCliError::Message(format!(
            "agent principal '{name}' not found; provision it first (nyx auth key create)"
        )));
    };
    if rec.revoked {
        auth.audit_best_effort(
            &rec.id,
            "authn.failure",
            "mcp.stdio",
            "deny",
            "{\"via\":\"stdio_agent\",\"reason\":\"revoked\"}",
            now,
        )
        .await;
        return Err(PlatformCliError::Message(format!(
            "agent principal '{name}' is revoked"
        )));
    }
    if rec.kind == "owner" {
        auth.audit_best_effort(
            &rec.id,
            "authn.failure",
            "mcp.stdio",
            "deny",
            "{\"via\":\"stdio_agent\",\"reason\":\"owner_via_agent_forbidden\"}",
            now,
        )
        .await;
        return Err(PlatformCliError::Message(
            "the owner principal is only available via --as-owner on a TTY".into(),
        ));
    }
    let principal = nyx_auth::principal_from_record(&rec);
    auth.audit_best_effort(
        &principal.id,
        "authn.success",
        "mcp.stdio",
        "allow",
        "{\"via\":\"stdio_agent\"}",
        now,
    )
    .await;
    Ok(principal)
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

    /// Multi-request variant of serve_fixture (crawls fetch robots +
    /// several pages).
    fn serve_fixture_many() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(64) {
                let Ok(mut stream) = stream else { continue };
                let mut buf = [0u8; 8192];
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
        format!("http://127.0.0.1:{port}")
    }

    fn temp_db_path(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("nyx-cli-b8-{tag}-{}-{nanos}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("nyx.db")
    }

    #[tokio::test]
    async fn job_ls_get_cancel_logs_on_completed_crawl() {
        let db = temp_db_path("jobs");
        let base = serve_fixture_many();
        // Drive a real JobService completion (submit → claim → run):
        // the synchronous CLI crawl personality leaves its carrier
        // row queued by design, so completion assertions go through
        // the job lifecycle like REST/MCP submissions do. Loopback
        // fetches ride the submitter's net:private grant propagation.
        let store = open_platform_store(&db).await.unwrap();
        let (auth, owner) = platform_owner(&store).await.unwrap();
        let jobs = JobService::new(std::sync::Arc::clone(&store), std::sync::Arc::new(auth));
        let submitted = jobs
            .submit(
                "crawl",
                serde_json::json!({
                    "seeds": [format!("{base}/page")],
                    "max_pages": 10,
                    "depth": 1,
                    "dataset": "b8ds",
                }),
                None,
                &owner,
                Some("b8ds"),
                1_782_000_000,
            )
            .await
            .unwrap();
        let cfg = WorkerConfig {
            politeness_delay_secs: 0,
            workers: 1,
            ..Default::default()
        };
        let executed = jobs
            .run_worker_once("test-worker", &cfg, 1_782_000_001)
            .await
            .unwrap()
            .expect("submitted job executes");
        assert_eq!(executed.job_id, submitted.id);

        let listed = job_ls(&db, 50, None, None).await.unwrap();
        assert!(
            listed.iter().any(|j| j.id == submitted.id),
            "ls: {listed:?}"
        );
        let got = job_get(&db, &submitted.id).await.unwrap();
        assert_eq!(format!("{:?}", got.state).to_lowercase(), "completed");
        let logs = job_logs(&db, &submitted.id, 200).await.unwrap();
        assert!(
            logs.iter().any(|e| e.kind == "page"),
            "logs contain page events: {logs:?}"
        );
        assert!(job_get(&db, "job_missing").await.is_err());

        // Cancel a queued job → canceled state readable afterwards.
        let store = open_platform_store(&db).await.unwrap();
        store
            .enqueue_job("job_b8_cancel", "crawl", "{}", None, 1_782_000_000)
            .await
            .unwrap();
        let canceled = job_cancel(&db, "job_b8_cancel").await.unwrap();
        assert_eq!(format!("{:?}", canceled.state).to_lowercase(), "canceled");
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }

    #[tokio::test]
    async fn schedule_add_ls_tick_rm() {
        let db = temp_db_path("sched");
        let base = serve_fixture_many();
        let rec = schedule_add(
            &db,
            "crawl",
            "* * * * *",
            Some("sched8".to_string()),
            serde_json::json!({"seeds": [format!("{base}/page")]}),
        )
        .await
        .unwrap();
        assert_eq!(rec.created_by.as_deref(), Some("owner"));
        let listed = schedule_ls(&db).await.unwrap();
        assert!(listed.iter().any(|r| r.id == rec.id));

        // Fire via the real tick at the schedule's next_due instant,
        // then execute the fired job to completion.
        let store = open_platform_store(&db).await.unwrap();
        let (auth, _owner) = platform_owner(&store).await.unwrap();
        let jobs = JobService::new(std::sync::Arc::clone(&store), std::sync::Arc::new(auth));
        let fired = jobs
            .tick("test-tick", &WorkerConfig::default(), rec.next_due)
            .await
            .unwrap();
        assert_eq!(fired.len(), 1, "fired: {fired:?}");
        let cfg = WorkerConfig {
            politeness_delay_secs: 0,
            ..Default::default()
        };
        let executed = jobs
            .run_worker_once("test-tick", &cfg, rec.next_due + 1)
            .await
            .unwrap()
            .expect("one executed job");
        assert_eq!(executed.job_id, fired[0]);
        let items = store
            .list_dataset_items_page("sched8", None, 10)
            .await
            .unwrap();
        assert!(!items.is_empty(), "scheduled crawl wrote dataset items");

        let removed = schedule_rm(&db, &rec.id).await.unwrap();
        assert_eq!(removed.id, rec.id);
        assert!(schedule_ls(&db).await.unwrap().is_empty());
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }

    #[tokio::test]
    async fn dataset_export_writes_rows_and_reprocess_versions() {
        let db = temp_db_path("dsx");
        let store = open_platform_store(&db).await.unwrap();
        store
            .enqueue_job("job_seed8", "crawl", "{}", None, 1_782_000_000)
            .await
            .unwrap();
        store
            .create_dataset("ds_x8", "x8", 1_782_000_000)
            .await
            .unwrap();
        let html = "<html><body><main><h1>Title X</h1></main></body></html>";
        let snap = store
            .put_snapshot(html.as_bytes(), Some("text/html"), 1_782_000_000)
            .await
            .unwrap();
        store
            .append_dataset_item_with_payload(
                "job_seed8",
                "x8",
                "https://example.com/x",
                &snap,
                Some("{\"title\":\"X\"}"),
                1_782_000_000,
            )
            .await
            .unwrap();

        let out = db.parent().unwrap().join("export.jsonl");
        let (status, artefact) = dataset_export(&db, "x8", "jsonl", Some(&out))
            .await
            .unwrap();
        assert_eq!(format!("{:?}", status.state).to_lowercase(), "completed");
        assert!(artefact.is_some());
        let text = std::fs::read_to_string(&out).unwrap();
        assert!(
            text.contains("https://example.com/x"),
            "export rows: {text}"
        );

        let schema = serde_json::json!({
            "type": "object",
            "properties": {"title": {"type": "string", "x-css": "h1"}},
            "required": ["title"],
        });
        let (rstatus, version) = dataset_reprocess(&db, "x8", Some(schema), None, None, "css")
            .await
            .unwrap();
        assert_eq!(format!("{:?}", rstatus.state).to_lowercase(), "completed");
        assert_eq!(version, Some(1));
        let items = store
            .list_dataset_items_page("x8@v1", None, 10)
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }

    #[tokio::test]
    async fn monitor_and_webhook_lifecycle() {
        let db = temp_db_path("monwh");
        let rec = monitor_add(&db, vec!["https://example.com/".into()], 3, None)
            .await
            .unwrap();
        let listed = monitor_ls(&db).await.unwrap();
        assert!(listed.iter().any(|m| m.id == rec.id));
        assert!(monitor_diffs(&db, &rec.id).await.unwrap().is_empty());

        let hook = webhook_add(
            &db,
            "https://127.0.0.1/hook",
            vec!["job.completed".to_string()],
            "0123456789abcdef-secret".to_string(),
            true,
        )
        .await
        .unwrap();
        assert!(webhook_ls(&db)
            .await
            .unwrap()
            .iter()
            .any(|w| w.id == hook.id));
        // http (non-https) registration is rejected by validation.
        assert!(webhook_add(
            &db,
            "http://127.0.0.1/hook",
            vec!["job.completed".to_string()],
            "0123456789abcdef-secret".to_string(),
            true,
        )
        .await
        .is_err());
        webhook_rm(&db, &hook.id).await.unwrap();
        assert!(webhook_ls(&db).await.unwrap().is_empty());
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }

    #[tokio::test]
    async fn auth_key_create_authenticate_revoke() {
        let db = temp_db_path("auth");
        let (principal, key) =
            auth_key_create(&db, "agent8", vec!["job".to_string()], Some(100), None)
                .await
                .unwrap();
        assert!(key.starts_with("nyx_"));
        let store = open_platform_store(&db).await.unwrap();
        let auth = PrincipalService::new(std::sync::Arc::clone(&store));
        let authed = auth.authenticate(&key, 1_782_000_000).await.unwrap();
        assert_eq!(authed.id, principal.id);
        let listed = auth_key_list(&db).await.unwrap();
        assert!(listed.iter().any(|p| p.id == principal.id));
        auth_key_revoke(&db, "agent8").await.unwrap();
        assert!(auth.authenticate(&key, 1_782_000_000).await.is_err());
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }

    #[tokio::test]
    async fn store_gc_dry_run_then_trash_and_purge() {
        let db = temp_db_path("gc");
        let dir = db.parent().unwrap().to_path_buf();
        let store = open_platform_store(&db).await.unwrap();
        let kept = store
            .put_snapshot(b"keep-me", Some("text/plain"), 1_782_000_000)
            .await
            .unwrap();
        let blobs = dir.join("blobs");
        let orphan_rel = format!("ff/ff/{}", "f".repeat(64));
        let orphan_abs = blobs.join(&orphan_rel);
        std::fs::create_dir_all(orphan_abs.parent().unwrap()).unwrap();
        std::fs::write(&orphan_abs, b"orphan-bytes").unwrap();
        let old_trash_file = blobs
            .join(".trash")
            .join("1000")
            .join("aa")
            .join("bb")
            .join("a".repeat(64));
        std::fs::create_dir_all(old_trash_file.parent().unwrap()).unwrap();
        std::fs::write(&old_trash_file, b"ancient").unwrap();

        let dry = store_gc(&db, true).await.unwrap();
        assert_eq!(dry.orphan_blobs, 1, "dry report: {dry:?}");
        assert!(orphan_abs.exists(), "dry-run moves nothing");

        let real = store_gc(&db, false).await.unwrap();
        assert_eq!(real.trashed_blobs, 1);
        assert!(!orphan_abs.exists());
        assert!(real.deleted_trash_files >= 1, "old trash swept: {real:?}");
        let kept_rel = nyx_store::blob::blob_relpath(&kept).unwrap();
        assert!(blobs.join(&kept_rel).exists(), "referenced blob kept");

        // Purge: seed a page+item+frontier row for one URL sharing the
        // kept snapshot, plus its own snapshot that becomes orphaned.
        let gone_snap = store
            .put_snapshot(b"erase-me", Some("text/plain"), 1_782_000_001)
            .await
            .unwrap();
        store
            .enqueue_job("job_purge8", "crawl", "{}", None, 1_782_000_001)
            .await
            .unwrap();
        store
            .enqueue_frontier(
                "job_purge8",
                &["https://example.com/erase-me".to_string()],
                0,
                1_782_000_001,
            )
            .await
            .unwrap();
        store
            .append_dataset_item_with_payload(
                "job_purge8",
                "purgeds",
                "https://example.com/erase-me",
                &gone_snap,
                None,
                1_782_000_001,
            )
            .await
            .unwrap();
        store
            .upsert_page_baseline(
                "job_purge8",
                "https://example.com/erase-me",
                "https://example.com/erase-me",
                200,
                &gone_snap,
                42,
                1_782_000_001,
            )
            .await
            .unwrap();
        let url_set = dir.join("urls.txt");
        std::fs::write(&url_set, "# erase subject\nhttps://example.com/erase-me\n").unwrap();
        let report = store_purge(&db, &url_set).await.unwrap();
        assert_eq!(report.pages, 1, "purge: {report:?}");
        assert_eq!(report.dataset_items, 1);
        assert_eq!(report.frontier, 1);
        assert_eq!(report.blobs_trashed, 1);
        assert!(store
            .sorted_page_urls("job_purge8")
            .await
            .unwrap()
            .is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn export_everything_manifest_and_refusal() {
        let db = temp_db_path("exportall");
        let dir = db.parent().unwrap().to_path_buf();
        let store = open_platform_store(&db).await.unwrap();
        store
            .enqueue_job("job_exp8", "crawl", "{}", None, 1_782_000_000)
            .await
            .unwrap();
        store
            .create_dataset("ds_exp8", "exp8", 1_782_000_000)
            .await
            .unwrap();
        let snap = store
            .put_snapshot(b"export-body", Some("text/plain"), 1_782_000_000)
            .await
            .unwrap();
        store
            .append_dataset_item_with_payload(
                "job_exp8",
                "exp8",
                "https://example.com/exp",
                &snap,
                Some("{\"k\":1}"),
                1_782_000_000,
            )
            .await
            .unwrap();
        store
            .append_audit("owner", "test.op", "job_exp8", "allow", "{}", 1_782_000_000)
            .await
            .unwrap();

        let out_dir = dir.join("dump");
        let manifest = export_everything(&db, &out_dir, false).await.unwrap();
        assert_eq!(manifest.datasets.len(), 1);
        assert!(manifest.jobs >= 1 && manifest.audit >= 1 && manifest.snapshots >= 1);
        assert!(out_dir.join("manifest.json").exists());
        let ds_text = std::fs::read_to_string(out_dir.join("datasets/exp8.jsonl")).unwrap();
        assert!(ds_text.contains("https://example.com/exp"));
        assert!(out_dir.join("jobs.jsonl").exists());
        assert!(out_dir.join("audit.jsonl").exists());
        assert_eq!(
            std::fs::read_dir(out_dir.join("snapshots"))
                .unwrap()
                .count(),
            manifest.snapshots
        );
        // Non-empty target without --force refuses.
        assert!(export_everything(&db, &out_dir, false).await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plugin_toggle_config_round_trip() {
        let dir = std::env::temp_dir().join(format!(
            "nyx-cli-plugin-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("nyx.toml");
        set_config_value(&cfg, "plugin.css.enabled", "false").unwrap();
        let map = load_config_from(&cfg).unwrap();
        let registry = plugin_registry_with(&map);
        let css = registry.iter().find(|p| p.id == "css").unwrap();
        assert!(!css.enabled);
        assert!(registry.iter().find(|p| p.id == "xpath").unwrap().enabled);
        assert!(set_config_value(&cfg, "plugin.css.enabled", "maybe").is_err());
        assert!(set_config_value(&cfg, "bogus.key", "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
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

    #[test]
    fn render_audit_explicit_file_fails_closed_default_degrades() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("nyx-raudit-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, b"x").unwrap();

        // Explicit audit file that cannot open -> Err (fail closed).
        assert!(
            open_render_audit(Some(blocker.join("audit.jsonl")), dir.join("default.jsonl"))
                .is_err(),
            "explicit audit file must fail closed"
        );

        // Explicit good path -> file mode, file created.
        let good =
            open_render_audit(Some(dir.join("good.jsonl")), dir.join("default.jsonl")).unwrap();
        assert!(!good.degraded);
        assert!(dir.join("good.jsonl").exists());
        drop(good);

        // Default path unwritable -> degraded bounded ring, retained,
        // with dropped counter wired for stats.
        let degraded = open_render_audit(None, blocker.join("default.jsonl")).unwrap();
        assert!(degraded.degraded);
        assert!(degraded.dropped_counter.is_some());
        assert!(degraded._log.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
