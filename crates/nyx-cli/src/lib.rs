//! `nyx-cli` library surface: the direct (embedded-engine) personality's
//! operations, shared by the `nyx` binary and integration tests.
//!
//! Phase 1 slice: `scrape` runs the real HTTP fetch path (`nyx-fetch`,
//! SSRF-guarded) plus the v0 extraction pipeline (`nyx-extract`) and
//! returns the canonical `nyx-iface` `ScrapeResult`. Browser rendering
//! (`render=auto|always`) lands with the `nyx-render` adapter wiring; the
//! HTTP slice reports that honestly in `usage.render_reason` instead of
//! pretending to render.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub use nyx_crawl::driver::{CrawlConfig, CrawlError, CrawlStats};
use nyx_fetch::{FetchError, FetchOptions, PrivateHostGrant, RobotsOverride};
use nyx_iface::{LinksInfo, OutputFormat, PageMetadata, RenderMode, ScrapeResult, Usage};
use nyx_store::Store;

/// Cap for caller-supplied scrape timeouts (security review F-15):
/// `timeout_ms` beyond two minutes is clamped, never honoured as-is.
pub const MAX_SCRAPE_TIMEOUT_MS: u32 = 120_000;

/// Canonical api-spec §8 error code for a fetch failure (M11).
pub fn scrape_error_code(error: &FetchError) -> &'static str {
    match error {
        FetchError::SsrfBlocked(_) => "ssrf_blocked",
        FetchError::RobotsDisallowed(_) => "robots_disallow",
        FetchError::TooLarge { .. } => "too_large",
        FetchError::Timeout => "timeout",
        FetchError::TooManyRedirects => "too_many_redirects",
        FetchError::InvalidUrl(_) => "invalid_url",
        FetchError::Http(_) => "http_error",
    }
}

/// Stable CLI exit code for a scrape failure (api-spec §5: 4 = policy/
/// robots block, 3 = target error).
pub fn scrape_exit_code(error: &FetchError) -> i32 {
    match error {
        FetchError::SsrfBlocked(_) | FetchError::RobotsDisallowed(_) => 4,
        _ => 3,
    }
}

/// Scrape one URL over HTTP and extract Markdown (Phase 1 slice).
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
) -> Result<ScrapeResult, FetchError> {
    let started = Instant::now();
    let opts = FetchOptions {
        timeout: Duration::from_millis(u64::from(timeout_ms.clamp(1, MAX_SCRAPE_TIMEOUT_MS))),
        private_grants,
        robots_override,
        ..FetchOptions::default()
    };
    let outcome = nyx_fetch::fetch_url(url, &opts).await?;
    let html = String::from_utf8_lossy(&outcome.body);
    let extract_opts = nyx_extract::ExtractOptions {
        only_main_content,
        ..nyx_extract::ExtractOptions::default()
    };
    let extraction = nyx_extract::extract(&html, Some(&outcome.final_url), &extract_opts);

    let final_host = host_of(&outcome.final_url);
    let internal = extraction
        .links
        .iter()
        .filter(|link| host_of(link) == final_host)
        .count() as u64;
    let total = extraction.links.len() as u64;
    let markdown_chars = extraction.markdown.chars().count() as u64;

    let content_type = outcome
        .headers
        .iter()
        .find(|(name, _)| name == "content-type")
        .map(|(_, value)| value.clone());

    Ok(ScrapeResult {
        url: url.to_string(),
        final_url: outcome.final_url.clone(),
        snapshot_id: outcome.snapshot_id.clone(),
        status: outcome.status,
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
            content_type,
        },
        source_trust: nyx_iface::SOURCE_TRUST.to_string(),
        usage: Usage {
            render: false,
            render_reason: if render == RenderMode::Never {
                None
            } else {
                Some("render requested; Phase 1 HTTP slice used (browser rendering lands with nyx-render wiring)".to_string())
            },
            requests: outcome.requests,
            retries: 0,
            bytes_in: outcome.body.len() as u64,
            duration_ms: started.elapsed().as_millis() as u64,
            markdown_chars,
            token_estimate: markdown_chars / 4,
        },
    })
}

/// Default on-disk store path for the direct `crawl` personality:
/// `$NYX_DB` when set, else `~/.nyx/nyx.db` (relative `.nyx/nyx.db`
/// fallback when `$HOME` is unset).
pub fn default_db_path() -> PathBuf {
    if let Some(path) = std::env::var_os("NYX_DB") {
        return PathBuf::from(path);
    }
    match std::env::var_os("HOME") {
        Some(home) => PathBuf::from(home).join(".nyx").join("nyx.db"),
        None => PathBuf::from(".nyx/nyx.db"),
    }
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
    let store = Store::connect(store_path).await?;
    store.init_schema().await?;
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
}
