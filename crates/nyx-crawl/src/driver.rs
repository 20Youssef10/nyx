//! `nyx-crawl` driver (Phase 1 batch 1, sequential v0).
//!
//! [`run_crawl`] drives the durable store frontier (`nyx-store` v0):
//! enqueue canonical seeds → claim (lease/fencing) → fetch with the
//! SSRF-guarded `nyx-fetch` path (shared robots cache, per-host
//! `Crawl-delay` raised into the driver's politeness map) → snapshot
//! blob + extraction + SimHash → fencing-guarded completion → enqueue
//! extracted links. Because every transition is durable and claims are
//! lease-guarded, stopping at `max_pages` (or crashing) and re-running
//! `run_crawl` on the same job resumes exactly where the frontier
//! left off: `done` pages are never refetched, expired `fetching`
//! leases are reclaimable, and duplicate links collapse on the
//! `(job_id, canonical_url)` primary key.
//!
//! Politeness note: the in-memory [`crate::Frontier`] remains the
//! scheduling core for the future parallel driver; this sequential v0
//! driver keeps per-host last-fetch times and robots delay floors in a
//! local map (the store surface has no host-delay table in v0) and
//! sleeps out the remaining delay before fetching a claimed URL.

use std::collections::HashMap;
use std::time::Duration;

use nyx_fetch::{fetch_url_with_cache, FetchError, FetchOptions, RobotsCache};
use nyx_store::{now_unix, FrontierOutcome, Store, StoreError};
use url::Url;

use crate::{canonicalize_url, simhash_of_text};

/// Driver configuration for one crawl job.
#[derive(Debug, Clone)]
pub struct CrawlConfig {
    /// Stop after this many pages are `done` for the job (across
    /// invocations — the durable frontier count is authoritative).
    pub max_pages: usize,
    /// Maximum link depth to enqueue (seeds are depth 0).
    pub max_depth: usize,
    /// `*`-wildcard include globs matched against link paths; empty
    /// means include everything (subject to `exclude`).
    pub include: Vec<String>,
    /// `*`-wildcard exclude globs matched against link paths.
    pub exclude: Vec<String>,
    /// Minimum per-host delay between fetches (seconds).
    pub politeness_delay_secs: i64,
    /// Frontier claim lease TTL (seconds).
    pub lease_ttl_secs: i64,
    /// Fetch-layer options (SSRF grants, robots override, timeouts).
    pub fetch: FetchOptions,
}

impl Default for CrawlConfig {
    fn default() -> Self {
        CrawlConfig {
            max_pages: 100,
            max_depth: 3,
            include: Vec::new(),
            exclude: Vec::new(),
            politeness_delay_secs: 1,
            lease_ttl_secs: 30,
            fetch: FetchOptions::default(),
        }
    }
}

/// Counts produced by one [`run_crawl`] invocation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrawlStats {
    /// Pages completed by this invocation.
    pub pages_done: usize,
    /// Pages that reached the terminal `failed` state in this run.
    pub pages_failed: usize,
    /// Frontier rows newly inserted by this invocation (seeds + links).
    pub urls_enqueued: usize,
}

/// Driver-level failures (per-page fetch failures are recorded on the
/// frontier/pages rows instead of aborting the crawl).
#[derive(Debug)]
pub enum CrawlError {
    /// Underlying store failure (incl. bounded `storage_busy`).
    Store(StoreError),
}

impl std::fmt::Display for CrawlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CrawlError::Store(e) => write!(f, "crawl store error: {e}"),
        }
    }
}

impl std::error::Error for CrawlError {}

impl From<StoreError> for CrawlError {
    fn from(e: StoreError) -> Self {
        CrawlError::Store(e)
    }
}

/// Anchored `*`-wildcard match: `*` matches any sequence (including
/// empty and `/`); the pattern must match the whole string.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let segs: Vec<&str> = pattern.split('*').collect();
    if segs.len() == 1 {
        return text == segs[0];
    }
    if !text.starts_with(segs[0]) {
        return false;
    }
    let last = segs[segs.len() - 1];
    if !text.ends_with(last) {
        return false;
    }
    let mut pos = segs[0].len();
    for seg in &segs[1..segs.len() - 1] {
        if seg.is_empty() {
            continue;
        }
        match text[pos..].find(seg) {
            Some(i) => pos += i + seg.len(),
            None => return false,
        }
    }
    text.len() - last.len() >= pos
}

fn path_of(url: &str) -> String {
    Url::parse(url)
        .map(|u| u.path().to_string())
        .unwrap_or_default()
}

fn host_of(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str().map(|h| {
                h.trim_start_matches('[')
                    .trim_end_matches(']')
                    .to_lowercase()
            })
        })
        .unwrap_or_default()
}

/// Include/exclude scope check for a canonical link URL (applied to
/// the URL path; seeds bypass scope — they are operator-chosen).
fn url_in_scope(url: &str, cfg: &CrawlConfig) -> bool {
    let path = path_of(url);
    if !cfg.include.is_empty() && !cfg.include.iter().any(|p| glob_match(p, &path)) {
        return false;
    }
    !cfg.exclude.iter().any(|p| glob_match(p, &path))
}

/// Retryable classification for fetch-layer failures (brief: transport/
/// timeout/5xx retryable; SSRF/robots/too-large/invalid terminal).
fn classify_fetch_error(error: &FetchError) -> (String, bool) {
    match error {
        FetchError::Timeout => ("timeout".to_string(), true),
        FetchError::Http(_) => ("transport".to_string(), true),
        FetchError::SsrfBlocked(_) => ("ssrf_blocked".to_string(), false),
        FetchError::RobotsDisallowed(_) => ("robots_disallowed".to_string(), false),
        FetchError::TooLarge { .. } => ("too_large".to_string(), false),
        FetchError::InvalidUrl(_) => ("invalid_url".to_string(), false),
        FetchError::TooManyRedirects => ("too_many_redirects".to_string(), false),
    }
}

/// Failure classification for HTTP statuses returned as outcomes:
/// 429/5xx retryable, other ≥400 terminal, <400 is a success path.
fn classify_http_status(status: u16) -> Option<(String, bool)> {
    if status == 429 || status >= 500 {
        Some((format!("http_{status}"), true))
    } else if status >= 400 {
        Some((format!("http_{status}"), false))
    } else {
        None
    }
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Run (or resume) a crawl job to `max_pages` done pages.
///
/// Sequential v0 loop over the durable frontier: see the module docs.
/// Re-running with the same `job_id` resumes — done pages are skipped
/// by the claim query, expired claims are reclaimable, and links that
/// are already enqueued collapse on the frontier primary key.
pub async fn run_crawl(
    store: &Store,
    job_id: &str,
    seeds: &[String],
    cfg: &CrawlConfig,
    owner: &str,
) -> Result<CrawlStats, CrawlError> {
    let mut stats = CrawlStats::default();
    // The jobs row must exist (job_events FKs to it); enqueue_job with
    // a deterministic idempotency key makes re-runs return the same row.
    store
        .enqueue_job(
            job_id,
            "crawl",
            "{}",
            Some(&format!("crawl-job:{job_id}")),
            now_unix(),
        )
        .await?;
    let canonical_seeds: Vec<String> = seeds.iter().filter_map(|s| canonicalize_url(s)).collect();
    stats.urls_enqueued += store
        .enqueue_frontier(job_id, &canonical_seeds, 0, now_unix())
        .await?;

    let mut cache = RobotsCache::new();
    let mut last_fetch_by_host: HashMap<String, i64> = HashMap::new();
    let mut delay_floor_by_host: HashMap<String, i64> = HashMap::new();

    loop {
        let counts = store.frontier_counts(job_id).await?;
        if counts.done as usize >= cfg.max_pages {
            break;
        }
        let Some(claim) = store
            .claim_frontier(job_id, owner, cfg.lease_ttl_secs, now_unix())
            .await?
        else {
            break;
        };
        let host = host_of(&claim.url);
        let delay = cfg
            .politeness_delay_secs
            .max(delay_floor_by_host.get(&host).copied().unwrap_or(0));
        if let Some(last) = last_fetch_by_host.get(&host).copied() {
            let ready_at = last + delay;
            let now = now_unix();
            if ready_at > now {
                tokio::time::sleep(Duration::from_secs((ready_at - now) as u64)).await;
            }
        }

        let outcome = fetch_url_with_cache(&claim.url, &cfg.fetch, &mut cache).await;
        last_fetch_by_host.insert(host.clone(), now_unix());
        match outcome {
            Ok(fetched) => {
                if let Some(delay_secs) = fetched.crawl_delay_secs {
                    let entry = delay_floor_by_host.entry(host.clone()).or_insert(0);
                    *entry = (*entry).max(delay_secs as i64);
                }
                if let Some((error_kind, retryable)) = classify_http_status(fetched.status) {
                    let terminal = !retryable || claim.attempts + 1 >= 3;
                    let completed = store
                        .complete_frontier(
                            &claim,
                            owner,
                            &FrontierOutcome::Failure {
                                error_kind: error_kind.clone(),
                                retryable,
                                status: Some(i64::from(fetched.status)),
                            },
                            now_unix(),
                        )
                        .await?;
                    if completed && terminal {
                        stats.pages_failed += 1;
                    }
                    if completed {
                        store
                            .record_event(
                                job_id,
                                "page_failed",
                                &format!(
                                    "{{\"url\":\"{}\",\"error_kind\":\"{}\"}}",
                                    json_escape(&claim.url),
                                    json_escape(&error_kind)
                                ),
                                now_unix(),
                            )
                            .await?;
                    }
                    continue;
                }
                let content_type = fetched
                    .headers
                    .iter()
                    .find(|(name, _)| name == "content-type")
                    .map(|(_, value)| value.clone());
                let snapshot_id = if fetched.status == 304 {
                    None
                } else {
                    Some(
                        store
                            .put_snapshot(&fetched.body, content_type.as_deref(), now_unix())
                            .await?,
                    )
                };
                let html = String::from_utf8_lossy(&fetched.body);
                let extraction = nyx_extract::extract(
                    &html,
                    Some(&fetched.final_url),
                    &nyx_extract::ExtractOptions::default(),
                );
                let simhash = simhash_of_text(&extraction.markdown);
                let completed = store
                    .complete_frontier(
                        &claim,
                        owner,
                        &FrontierOutcome::Success {
                            status: i64::from(fetched.status),
                            final_url: fetched.final_url.clone(),
                            snapshot_id: snapshot_id.clone(),
                            simhash,
                        },
                        now_unix(),
                    )
                    .await?;
                if completed {
                    stats.pages_done += 1;
                    store
                        .record_event(
                            job_id,
                            "page",
                            &format!(
                                "{{\"url\":\"{}\",\"status\":{},\"snapshot_id\":{}}}",
                                json_escape(&claim.url),
                                fetched.status,
                                match &snapshot_id {
                                    Some(id) => format!("\"{}\"", json_escape(id)),
                                    None => "null".to_string(),
                                }
                            ),
                            now_unix(),
                        )
                        .await?;
                    if claim.depth < cfg.max_depth as i64 {
                        let new_urls: Vec<String> = extraction
                            .links
                            .iter()
                            .filter_map(|link| canonicalize_url(link))
                            .filter(|url| url_in_scope(url, cfg))
                            .collect();
                        stats.urls_enqueued += store
                            .enqueue_frontier(job_id, &new_urls, claim.depth + 1, now_unix())
                            .await?;
                    }
                }
            }
            Err(e) => {
                let (error_kind, retryable) = classify_fetch_error(&e);
                let terminal = !retryable || claim.attempts + 1 >= 3;
                let completed = store
                    .complete_frontier(
                        &claim,
                        owner,
                        &FrontierOutcome::Failure {
                            error_kind: error_kind.clone(),
                            retryable,
                            status: None,
                        },
                        now_unix(),
                    )
                    .await?;
                if completed && terminal {
                    stats.pages_failed += 1;
                }
                if completed {
                    store
                        .record_event(
                            job_id,
                            "page_failed",
                            &format!(
                                "{{\"url\":\"{}\",\"error_kind\":\"{}\"}}",
                                json_escape(&claim.url),
                                json_escape(&error_kind)
                            ),
                            now_unix(),
                        )
                        .await?;
                }
            }
        }
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matcher_covers_patterns() {
        assert!(glob_match("/docs/*", "/docs/a/b"));
        assert!(!glob_match("/docs/*", "/docs"));
        assert!(!glob_match("/docs/*", "/other/a"));
        assert!(glob_match("*.pdf", "/a/b.pdf"));
        assert!(!glob_match("*.pdf", "/a/b.txt"));
        assert!(glob_match("/a/*/c", "/a/b/c"));
        assert!(!glob_match("/a/*/c", "/a/b/d"));
        assert!(glob_match("/exact", "/exact"));
        assert!(!glob_match("/exact", "/exact/"));
        assert!(glob_match("*", "/anything/at/all"));
        assert!(glob_match("/a*b*c", "/aXbYc"));
        assert!(!glob_match("/a*b*c", "/aXbY"));
    }

    #[test]
    fn scope_include_exclude() {
        let cfg = CrawlConfig {
            include: vec!["/docs/*".to_string()],
            exclude: vec!["/docs/private*".to_string()],
            ..CrawlConfig::default()
        };
        assert!(url_in_scope("https://example.com/docs/a", &cfg));
        assert!(!url_in_scope("https://example.com/docs/private/x", &cfg));
        assert!(!url_in_scope("https://example.com/blog/a", &cfg));
        let open = CrawlConfig::default();
        assert!(url_in_scope("https://example.com/anything", &open));
    }

    #[test]
    fn failure_classification_matches_brief() {
        assert_eq!(classify_fetch_error(&FetchError::Timeout).1, true);
        assert_eq!(
            classify_fetch_error(&FetchError::Http("dns".to_string())).1,
            true
        );
        assert_eq!(
            classify_fetch_error(&FetchError::SsrfBlocked("x".to_string())).1,
            false
        );
        assert_eq!(
            classify_fetch_error(&FetchError::RobotsDisallowed("x".to_string())).1,
            false
        );
        assert_eq!(
            classify_fetch_error(&FetchError::TooLarge { limit: 1 }).1,
            false
        );
        assert_eq!(classify_http_status(503).unwrap().1, true);
        assert_eq!(classify_http_status(429).unwrap().1, true);
        assert_eq!(classify_http_status(404).unwrap().1, false);
        assert_eq!(classify_http_status(200), None);
    }
}
