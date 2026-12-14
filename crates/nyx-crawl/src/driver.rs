//! `nyx-crawl` driver (Phase 1 Batch B: parallel over the durable
//! frontier; Batch 1 was the sequential v0 with identical semantics).
//!
//! [`run_crawl`] drives the durable store frontier (`nyx-store` v0)
//! with a pool of `cfg.workers` tokio tasks sharing one `Arc<Store>`,
//! one `Arc<RobotsCache>`, one politeness map, and atomic counters:
//! enqueue canonical seeds → workers claim (lease/fencing) →
//! per-host politeness reserve+wait → fetch (shared robots cache,
//! `Crawl-delay` floors) → snapshot blob + extraction + SimHash →
//! fencing-guarded completion → dataset append → scoped link enqueue.
//!
//! Termination argument: a worker exits only when a claim attempt
//! returns nothing *and* a fresh `frontier_counts` shows
//! `queued == 0 && fetching == 0` (quiescence — no worker holds an
//! item that could enqueue more), or when the done counter reaches
//! `max_pages` (remaining queued frontier stays for resume). Claim
//! `None` alone never terminates a worker while another holds a
//! fetching item. Kill-safety is unchanged from Batch 1: claims are
//! lease/fencing-guarded in the store, expired leases reclaimable,
//! duplicates collapse on the `(job_id, canonical_url)` primary key.
//!
//! The in-memory [`crate::Frontier`] is retained (future parallel
//! scheduling core per Batch 1 notes); the durable store frontier is
//! the queue in this driver.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use nyx_fetch::{fetch_url_with_cache, FetchError, FetchOptions, RobotsCache};
use nyx_store::{
    now_unix, CompletePage, FrontierClaim, FrontierOutcome, PageSnapshot, Store, StoreError,
};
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
    /// Minimum per-host delay between fetch starts (seconds).
    pub politeness_delay_secs: i64,
    /// Frontier claim lease TTL (seconds).
    pub lease_ttl_secs: i64,
    /// Concurrent worker tasks (default 4; 1 = sequential).
    pub workers: usize,
    /// Dataset name appended on each completed page
    /// (`dataset_items`); defaults to the job id when `None`.
    pub dataset: Option<String>,
    /// Cooperative stop deadline (unix seconds): workers finish the
    /// page in flight (bounded by the fetch timeout) and then exit
    /// without claiming more. `None` = run to quiescence/`max_pages`.
    /// Used by the bench throughput/soak suites to bound a window
    /// without aborting tasks mid-write.
    pub deadline_unix_secs: Option<i64>,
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
            workers: 4,
            dataset: None,
            deadline_unix_secs: None,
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
    /// Dataset items newly appended by this invocation.
    pub dataset_items: usize,
    /// Accumulated worker-milliseconds in the fetch phase (SSRF-guarded
    /// HTTP incl. robots; summed across workers, so may exceed wall time).
    pub fetch_ms: u64,
    /// Accumulated worker-milliseconds in extraction (extract + SimHash).
    pub extract_ms: u64,
    /// Accumulated worker-milliseconds in store calls (blob write,
    /// single-tx page completion, frontier enqueue).
    pub store_ms: u64,
    /// Accumulated worker-milliseconds elsewhere (politeness waits).
    pub other_ms: u64,
}

/// Driver-level failures (per-page fetch failures are recorded on the
/// frontier/pages rows instead of aborting the crawl).
#[derive(Debug)]
pub enum CrawlError {
    /// Underlying store failure (incl. bounded `storage_busy`).
    Store(StoreError),
    /// Worker task panicked/joined abnormally.
    Internal(String),
}

impl std::fmt::Display for CrawlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CrawlError::Store(e) => write!(f, "crawl store error: {e}"),
            CrawlError::Internal(m) => write!(f, "crawl internal error: {m}"),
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

/// Retryable classification for fetch-layer failures (transport/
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

/// State shared across worker tasks for one `run_crawl` invocation.
struct Shared {
    store: Arc<Store>,
    cache: Arc<RobotsCache>,
    job_id: String,
    cfg: Arc<CrawlConfig>,
    dataset: String,
    owner_base: String,
    /// host -> (last reserved fetch-start, crawl-delay floor secs).
    politeness: StdMutex<HashMap<String, (i64, i64)>>,
    /// Durable done count seeded at start + completions this run
    /// (the `max_pages` gate reads this counter).
    done_total: AtomicUsize,
    pages_failed: AtomicUsize,
    urls_enqueued: AtomicUsize,
    dataset_items: AtomicUsize,
    fetch_ms: AtomicU64,
    extract_ms: AtomicU64,
    store_ms: AtomicU64,
    other_ms: AtomicU64,
}

impl Shared {
    /// Reserve this host's next fetch-start slot (max of config delay
    /// and robots floor since the last reserved start), record it,
    /// and return how long to sleep before fetching.
    async fn reserve_fetch_start(&self, host: &str) {
        let wait_secs = {
            let mut map = self.politeness.lock().unwrap();
            let now = now_unix();
            let entry = map.entry(host.to_string()).or_insert((i64::MIN, 0));
            let delay = self.cfg.politeness_delay_secs.max(entry.1);
            let ready_at = if entry.0 == i64::MIN {
                now
            } else {
                (entry.0 + delay).max(now)
            };
            entry.0 = ready_at;
            ready_at - now
        };
        if wait_secs > 0 {
            tokio::time::sleep(Duration::from_secs(wait_secs as u64)).await;
        }
    }

    fn raise_delay_floor(&self, host: &str, delay_secs: i64) {
        let mut map = self.politeness.lock().unwrap();
        let entry = map.entry(host.to_string()).or_insert((i64::MIN, 0));
        entry.1 = entry.1.max(delay_secs);
    }
}

/// Process one claimed URL end-to-end (fetch -> snapshot blob ->
/// extract -> single-transaction completion -> link enqueue). Fetch
/// failures are recorded on the frontier/pages rows, not returned;
/// store errors propagate so the run aborts (claims expire and resume
/// later).
///
/// Completion atomicity (Batch C2-fix) subsumes the Batch B/C2
/// append-before-complete ordering fix: dataset append, frontier
/// completion, pages upsert, snapshot row and the job event now commit
/// in ONE store transaction (`Store::complete_page`), so there is no
/// kill window with a done page missing its dataset item (crash before
/// commit -> lease reclaim refetches; after -> everything present).
///
/// Phase timings accumulate into the shared atomics (fetch / extract /
/// store / other-politeness) for `CrawlStats`.
async fn process_claim(
    shared: &Shared,
    claim: &FrontierClaim,
    owner: &str,
) -> Result<(), CrawlError> {
    let store = &shared.store;
    let job_id = &shared.job_id;
    let cfg = &shared.cfg;
    let host = host_of(&claim.url);
    let t_other = Instant::now();
    shared.reserve_fetch_start(&host).await;
    shared
        .other_ms
        .fetch_add(t_other.elapsed().as_millis() as u64, Ordering::SeqCst);

    let t_fetch = Instant::now();
    let outcome = fetch_url_with_cache(&claim.url, &cfg.fetch, &shared.cache).await;
    shared
        .fetch_ms
        .fetch_add(t_fetch.elapsed().as_millis() as u64, Ordering::SeqCst);
    match outcome {
        Ok(fetched) => {
            if let Some(delay_secs) = fetched.crawl_delay_secs {
                shared.raise_delay_floor(&host, delay_secs as i64);
            }
            if let Some((error_kind, retryable)) = classify_http_status(fetched.status) {
                let terminal = !retryable || claim.attempts + 1 >= 3;
                let payload = format!(
                    "{{\"url\":\"{}\",\"error_kind\":\"{}\"}}",
                    json_escape(&claim.url),
                    json_escape(&error_kind)
                );
                let t_store = Instant::now();
                let result = store
                    .complete_page(&CompletePage {
                        claim,
                        owner,
                        outcome: &FrontierOutcome::Failure {
                            error_kind,
                            retryable,
                            status: Some(i64::from(fetched.status)),
                        },
                        dataset: None,
                        snapshot: None,
                        event_kind: "page_failed",
                        event_payload: &payload,
                        now: now_unix(),
                    })
                    .await?;
                shared
                    .store_ms
                    .fetch_add(t_store.elapsed().as_millis() as u64, Ordering::SeqCst);
                if result.completed && terminal {
                    shared.pages_failed.fetch_add(1, Ordering::SeqCst);
                }
                return Ok(());
            }
            let content_type = fetched
                .headers
                .iter()
                .find(|(name, _)| name == "content-type")
                .map(|(_, value)| value.clone());
            let t_store = Instant::now();
            let snapshot_id = if fetched.status == 304 {
                None
            } else {
                Some(store.put_blob(&fetched.body, now_unix()).await?)
            };
            shared
                .store_ms
                .fetch_add(t_store.elapsed().as_millis() as u64, Ordering::SeqCst);
            let t_extract = Instant::now();
            let html = String::from_utf8_lossy(&fetched.body);
            let extraction = nyx_extract::extract(
                &html,
                Some(&fetched.final_url),
                &nyx_extract::ExtractOptions::default(),
            );
            let simhash = simhash_of_text(&extraction.markdown);
            shared
                .extract_ms
                .fetch_add(t_extract.elapsed().as_millis() as u64, Ordering::SeqCst);
            let snapshot = snapshot_id.as_deref().map(|id| PageSnapshot {
                snapshot_id: id,
                content_type: content_type.as_deref(),
                size_bytes: fetched.body.len() as i64,
            });
            let payload = format!(
                "{{\"url\":\"{}\",\"status\":{},\"snapshot_id\":{}}}",
                json_escape(&claim.url),
                fetched.status,
                match &snapshot_id {
                    Some(id) => format!("\"{}\"", json_escape(id)),
                    None => "null".to_string(),
                }
            );
            let t_store = Instant::now();
            let result = store
                .complete_page(&CompletePage {
                    claim,
                    owner,
                    outcome: &FrontierOutcome::Success {
                        status: i64::from(fetched.status),
                        final_url: fetched.final_url.clone(),
                        snapshot_id: snapshot_id.clone(),
                        simhash,
                    },
                    dataset: Some(&shared.dataset),
                    snapshot,
                    event_kind: "page",
                    event_payload: &payload,
                    now: now_unix(),
                })
                .await?;
            shared
                .store_ms
                .fetch_add(t_store.elapsed().as_millis() as u64, Ordering::SeqCst);
            if result.dataset_appended {
                shared.dataset_items.fetch_add(1, Ordering::SeqCst);
            }
            if result.completed {
                shared.done_total.fetch_add(1, Ordering::SeqCst);
                // Enqueue is gated by depth/scope only — NOT by the
                // done gate. Gating enqueue on done<max_pages starves
                // the frontier at the boundary (the last completed
                // pages' links never enqueue, so a later resume with a
                // higher max_pages has nothing to claim: observed in
                // parallel_resume on the msrv runner). The done gate
                // limits *fetching* (claim loop), not bookkeeping.
                if claim.depth < cfg.max_depth as i64 {
                    let new_urls: Vec<String> = extraction
                        .links
                        .iter()
                        .filter_map(|link| canonicalize_url(link))
                        .filter(|url| url_in_scope(url, cfg))
                        .collect();
                    let t_store = Instant::now();
                    let inserted = store
                        .enqueue_frontier(job_id, &new_urls, claim.depth + 1, now_unix())
                        .await?;
                    shared
                        .store_ms
                        .fetch_add(t_store.elapsed().as_millis() as u64, Ordering::SeqCst);
                    shared.urls_enqueued.fetch_add(inserted, Ordering::SeqCst);
                }
            }
            Ok(())
        }
        Err(e) => {
            let (error_kind, retryable) = classify_fetch_error(&e);
            let terminal = !retryable || claim.attempts + 1 >= 3;
            let payload = format!(
                "{{\"url\":\"{}\",\"error_kind\":\"{}\"}}",
                json_escape(&claim.url),
                json_escape(&error_kind)
            );
            let t_store = Instant::now();
            let result = store
                .complete_page(&CompletePage {
                    claim,
                    owner,
                    outcome: &FrontierOutcome::Failure {
                        error_kind,
                        retryable,
                        status: None,
                    },
                    dataset: None,
                    snapshot: None,
                    event_kind: "page_failed",
                    event_payload: &payload,
                    now: now_unix(),
                })
                .await?;
            shared
                .store_ms
                .fetch_add(t_store.elapsed().as_millis() as u64, Ordering::SeqCst);
            if result.completed && terminal {
                shared.pages_failed.fetch_add(1, Ordering::SeqCst);
            }
            Ok(())
        }
    }
}

/// One worker loop: claim → process until quiescence or the done
/// gate. See the module docs for the termination argument.
async fn worker_loop(shared: Arc<Shared>, index: usize) -> Result<(), CrawlError> {
    let owner = format!("{}-w{index}", shared.owner_base);
    loop {
        if shared
            .cfg
            .deadline_unix_secs
            .is_some_and(|deadline| now_unix() >= deadline)
        {
            return Ok(());
        }
        if shared.done_total.load(Ordering::SeqCst) >= shared.cfg.max_pages {
            return Ok(());
        }
        let counts = shared.store.frontier_counts(&shared.job_id).await?;
        if counts.done as usize >= shared.cfg.max_pages {
            return Ok(());
        }
        let claim = shared
            .store
            .claim_frontier(
                &shared.job_id,
                &owner,
                shared.cfg.lease_ttl_secs,
                now_unix(),
            )
            .await?;
        match claim {
            Some(claim) => {
                process_claim(&shared, &claim, &owner).await?;
            }
            None => {
                // Quiescence check on a FRESH count: exit only when
                // nothing is queued and nobody is fetching (a peer
                // still fetching may enqueue more). Otherwise poll.
                let fresh = shared.store.frontier_counts(&shared.job_id).await?;
                if fresh.queued == 0 && fresh.fetching == 0 {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

/// Run (or resume) a crawl job to `max_pages` done pages with a pool
/// of `cfg.workers` tasks. Re-running with the same `job_id` resumes —
/// done pages are skipped by the claim query, expired claims are
/// reclaimable, and links that are already enqueued collapse on the
/// frontier primary key.
pub async fn run_crawl(
    store: &Store,
    job_id: &str,
    seeds: &[String],
    cfg: &CrawlConfig,
    owner: &str,
) -> Result<CrawlStats, CrawlError> {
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
    let seed_inserted = store
        .enqueue_frontier(job_id, &canonical_seeds, 0, now_unix())
        .await?;
    let seeded_done = store.frontier_counts(job_id).await?.done as usize;

    let shared = Arc::new(Shared {
        store: Arc::new(store.clone()),
        cache: Arc::new(RobotsCache::new()),
        job_id: job_id.to_string(),
        cfg: Arc::new(cfg.clone()),
        dataset: cfg.dataset.clone().unwrap_or_else(|| job_id.to_string()),
        owner_base: owner.to_string(),
        politeness: StdMutex::new(HashMap::new()),
        done_total: AtomicUsize::new(seeded_done),
        pages_failed: AtomicUsize::new(0),
        urls_enqueued: AtomicUsize::new(0),
        dataset_items: AtomicUsize::new(0),
        fetch_ms: AtomicU64::new(0),
        extract_ms: AtomicU64::new(0),
        store_ms: AtomicU64::new(0),
        other_ms: AtomicU64::new(0),
    });
    let workers = cfg.workers.max(1);
    let mut handles = Vec::new();
    for index in 0..workers {
        let shared = Arc::clone(&shared);
        handles.push(tokio::spawn(worker_loop(shared, index)));
    }
    let mut first_err: Option<CrawlError> = None;
    for handle in handles {
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(join_err) => {
                if first_err.is_none() {
                    first_err = Some(CrawlError::Internal(format!(
                        "worker task failed: {join_err}"
                    )));
                }
            }
        }
    }
    if let Some(e) = first_err {
        return Err(e);
    }
    Ok(CrawlStats {
        pages_done: shared
            .done_total
            .load(Ordering::SeqCst)
            .saturating_sub(seeded_done),
        pages_failed: shared.pages_failed.load(Ordering::SeqCst),
        urls_enqueued: seed_inserted + shared.urls_enqueued.load(Ordering::SeqCst),
        dataset_items: shared.dataset_items.load(Ordering::SeqCst),
        fetch_ms: shared.fetch_ms.load(Ordering::SeqCst),
        extract_ms: shared.extract_ms.load(Ordering::SeqCst),
        store_ms: shared.store_ms.load(Ordering::SeqCst),
        other_ms: shared.other_ms.load(Ordering::SeqCst),
    })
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
        assert!(classify_fetch_error(&FetchError::Timeout).1);
        assert!(classify_fetch_error(&FetchError::Http("dns".to_string())).1);
        assert!(!classify_fetch_error(&FetchError::SsrfBlocked("x".to_string())).1);
        assert!(!classify_fetch_error(&FetchError::RobotsDisallowed("x".to_string())).1);
        assert!(!classify_fetch_error(&FetchError::TooLarge { limit: 1 }).1);
        assert!(classify_http_status(503).unwrap().1);
        assert!(classify_http_status(429).unwrap().1);
        assert!(!classify_http_status(404).unwrap().1);
        assert_eq!(classify_http_status(200), None);
    }
}
