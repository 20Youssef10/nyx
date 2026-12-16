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

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use nyx_fetch::{fetch_url_with_cache, FetchError, FetchOptions, RobotsCache};
use nyx_store::{
    now_unix, CompletePage, FrontierClaim, FrontierOutcome, PageSnapshot, StateStore, StoreError,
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
    /// Optional structured-extraction schema (extract.batch, Batch 1):
    /// when set, each page additionally runs the ladder's
    /// `extract_record` with `extract_strategy`. The dataset row still
    /// stores url+snapshot refs (payload column lands with the Batch 3
    /// dataset entity work); the extraction validates per-page and its
    /// outcome feeds the simhash input like markdown otherwise.
    pub extract_schema: Option<serde_json::Value>,
    /// Extraction strategy for `extract_schema` (`auto` default).
    pub extract_strategy: Option<String>,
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
            extract_schema: None,
            extract_strategy: None,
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
    /// Sub-counter of `store_ms`: blob writes (`put_blob` incl. fsync).
    pub blob_ms: u64,
    /// Sub-counter of `store_ms`: page-completion transactions
    /// (`complete_page`, incl. folded link enqueue).
    pub tx_ms: u64,
    /// Accumulated worker-milliseconds claiming frontier rows
    /// (`claim_frontier_batch` refills; not part of `store_ms`).
    pub claim_ms: u64,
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
struct Shared<S> {
    store: Arc<S>,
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
    blob_ms: AtomicU64,
    tx_ms: AtomicU64,
    claim_ms: AtomicU64,
    /// Local claim queue refilled in batches (owner kept per item for
    /// fencing-guarded completion by whichever worker processes it).
    claim_queue: StdMutex<VecDeque<(FrontierClaim, String)>>,
    /// Buffered progress events, flushed via record_events_batch.
    /// Durability tradeoff (documented): at most the unflushed tail
    /// (<=100 events / <=1s worth) is lost on kill-9; pages, dataset
    /// items and frontier state persist in the completion tx first —
    /// events are observability, completion is truth.
    events_buffer: StdMutex<Vec<(String, String)>>,
    last_flush: StdMutex<Instant>,
    batch_size: usize,
}

impl<S> Shared<S> {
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

/// Flush buffered progress events in one transaction (counted in
/// `store_ms`). No-op when the buffer is empty.
async fn flush_events<S: StateStore>(shared: &Shared<S>) -> Result<(), CrawlError> {
    let events: Vec<(String, String)> = {
        let mut buf = shared.events_buffer.lock().unwrap();
        std::mem::take(&mut *buf)
    };
    if events.is_empty() {
        return Ok(());
    }
    let t_store = Instant::now();
    shared
        .store
        .record_events_batch(&shared.job_id, &events, now_unix())
        .await?;
    shared
        .store_ms
        .fetch_add(t_store.elapsed().as_millis() as u64, Ordering::SeqCst);
    *shared.last_flush.lock().unwrap() = Instant::now();
    Ok(())
}

/// Buffer one progress event; flushes at >=100 buffered or when the
/// caller checks the 1s window (worker loop). See `events_buffer`
/// for the durability tradeoff: <=100 events may be lost on kill-9,
/// pages/dataset/frontier persist first in the completion tx.
async fn push_event<S: StateStore>(
    shared: &Shared<S>,
    kind: &str,
    payload: String,
) -> Result<(), CrawlError> {
    let full = {
        let mut buf = shared.events_buffer.lock().unwrap();
        buf.push((kind.to_string(), payload));
        buf.len() >= 100
    };
    if full {
        flush_events(shared).await?;
    }
    Ok(())
}

/// Process one claimed URL end-to-end (fetch -> snapshot blob ->
/// extract -> single-transaction completion incl. folded link
/// enqueue -> buffered progress event). Fetch failures are recorded
/// on the frontier/pages rows, not returned; store errors propagate
/// so the run aborts (claims expire and resume later).
///
/// Completion atomicity: dataset append, frontier completion, pages
/// upsert, snapshot row and folded link enqueue commit in ONE store
/// transaction (`Store::complete_page`); progress events are buffered
/// and flushed in batches (see `events_buffer` tradeoff).
///
/// Phase timings accumulate into the shared atomics (fetch / extract /
/// store {blob, tx} / claim / other-politeness) for `CrawlStats`.
async fn process_claim<S: StateStore>(
    shared: &Shared<S>,
    claim: &FrontierClaim,
    owner: &str,
) -> Result<(), CrawlError> {
    let store = &shared.store;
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
                        payload: None,
                        snapshot: None,
                        event: None,
                        links: &[],
                        link_depth: 0,
                        now: now_unix(),
                    })
                    .await?;
                let elapsed = t_store.elapsed().as_millis() as u64;
                shared.store_ms.fetch_add(elapsed, Ordering::SeqCst);
                shared.tx_ms.fetch_add(elapsed, Ordering::SeqCst);
                if result.completed {
                    if terminal {
                        shared.pages_failed.fetch_add(1, Ordering::SeqCst);
                    }
                    push_event(shared, "page_failed", payload).await?;
                }
                return Ok(());
            }
            let content_type = fetched
                .headers
                .iter()
                .find(|(name, _)| name == "content-type")
                .map(|(_, value)| value.clone());
            let t_blob = Instant::now();
            let snapshot_id = if fetched.status == 304 {
                None
            } else {
                Some(store.put_blob(&fetched.body, now_unix()).await?)
            };
            let blob_elapsed = t_blob.elapsed().as_millis() as u64;
            shared.store_ms.fetch_add(blob_elapsed, Ordering::SeqCst);
            shared.blob_ms.fetch_add(blob_elapsed, Ordering::SeqCst);
            let t_extract = Instant::now();
            let html = String::from_utf8_lossy(&fetched.body);
            let extraction = nyx_extract::extract(
                &html,
                Some(&fetched.final_url),
                &nyx_extract::ExtractOptions::default(),
            );
            // Batch 1 (extract.batch): run the schema ladder per page
            // when configured. Records are validated here; persistence
            // rides the dataset payload work in Batch 3 (see field docs).
            // Batch 3: when a schema is configured, the first ladder
            // record (if any) becomes the dataset item payload.
            let mut dataset_payload: Option<String> = None;
            if let Some(schema) = &cfg.extract_schema {
                let record_outcome = nyx_extract::extract_record(
                    &html,
                    Some(&fetched.final_url),
                    schema,
                    cfg.extract_strategy.as_deref().unwrap_or("auto"),
                );
                if let Some(first) = record_outcome.records.first() {
                    dataset_payload = serde_json::to_string(&first.data).ok();
                }
            }
            let simhash = simhash_of_text(&extraction.markdown);
            // Links folded into the completion tx below. Depth/scope
            // gating ONLY (never the done gate — see Batch B starvation
            // note): done<max_pages must not gate enqueue or resume
            // starves at the boundary.
            let new_urls: Vec<String> = if claim.depth < cfg.max_depth as i64 {
                extraction
                    .links
                    .iter()
                    .filter_map(|link| canonicalize_url(link))
                    .filter(|url| url_in_scope(url, cfg))
                    .collect()
            } else {
                Vec::new()
            };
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
                    payload: dataset_payload.as_deref(),
                    snapshot,
                    event: None,
                    links: &new_urls,
                    link_depth: claim.depth + 1,
                    now: now_unix(),
                })
                .await?;
            let tx_elapsed = t_store.elapsed().as_millis() as u64;
            shared.store_ms.fetch_add(tx_elapsed, Ordering::SeqCst);
            shared.tx_ms.fetch_add(tx_elapsed, Ordering::SeqCst);
            if result.dataset_appended {
                shared.dataset_items.fetch_add(1, Ordering::SeqCst);
            }
            if result.completed {
                shared.done_total.fetch_add(1, Ordering::SeqCst);
                shared
                    .urls_enqueued
                    .fetch_add(result.links_enqueued, Ordering::SeqCst);
                push_event(shared, "page", payload).await?;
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
                    payload: None,
                    snapshot: None,
                    event: None,
                    links: &[],
                    link_depth: 0,
                    now: now_unix(),
                })
                .await?;
            let elapsed = t_store.elapsed().as_millis() as u64;
            shared.store_ms.fetch_add(elapsed, Ordering::SeqCst);
            shared.tx_ms.fetch_add(elapsed, Ordering::SeqCst);
            if result.completed {
                if terminal {
                    shared.pages_failed.fetch_add(1, Ordering::SeqCst);
                }
                push_event(shared, "page_failed", payload).await?;
            }
            Ok(())
        }
    }
}

/// Release queued-but-unprocessed claims back to `queued` (worker
/// exit paths: done gate / deadline). Prevents batch-claimed items
/// stranding in `fetching` until lease expiry at stop boundaries.
async fn drain_queue_release<S: StateStore>(shared: &Shared<S>) -> Result<(), CrawlError> {
    let items: Vec<(FrontierClaim, String)> = {
        let mut queue = shared.claim_queue.lock().unwrap();
        queue.drain(..).collect()
    };
    for (claim, owner) in &items {
        shared
            .store
            .release_frontier(claim, owner, now_unix())
            .await?;
    }
    Ok(())
}

/// One worker loop: draw claimed items from the shared batch queue
/// (refilling via `claim_frontier_batch` when empty) -> process until
/// quiescence or the done gate. See the module docs for the
/// termination argument; queue items are claimed work in flight, so
/// quiescence still requires a fresh frontier count showing nothing
/// queued or fetching. Unprocessed queue items are released back to
/// `queued` on exit (done gate / deadline), never stranded.
async fn worker_loop<S: StateStore + Send + Sync + 'static>(
    shared: Arc<Shared<S>>,
    index: usize,
) -> Result<(), CrawlError> {
    let owner = format!("{}-w{index}", shared.owner_base);
    loop {
        let popped = {
            let mut queue = shared.claim_queue.lock().unwrap();
            queue.pop_front()
        };
        let past_deadline = shared
            .cfg
            .deadline_unix_secs
            .is_some_and(|deadline| now_unix() >= deadline);
        let done_reached = shared.done_total.load(Ordering::SeqCst) >= shared.cfg.max_pages;
        if past_deadline || done_reached {
            if let Some((claim, claim_owner)) = &popped {
                shared
                    .store
                    .release_frontier(claim, claim_owner, now_unix())
                    .await?;
            }
            drain_queue_release(&shared).await?;
            return Ok(());
        }
        let (claim, claim_owner) = match popped {
            Some(item) => item,
            None => {
                let counts = shared.store.frontier_counts(&shared.job_id).await?;
                if counts.done as usize >= shared.cfg.max_pages {
                    return Ok(());
                }
                let remaining = shared
                    .cfg
                    .max_pages
                    .saturating_sub(shared.done_total.load(Ordering::SeqCst));
                let want = shared.batch_size.min(remaining.max(1));
                let t_claim = Instant::now();
                let batch = shared
                    .store
                    .claim_frontier_batch(
                        &shared.job_id,
                        &owner,
                        want,
                        shared.cfg.lease_ttl_secs,
                        now_unix(),
                    )
                    .await?;
                shared
                    .claim_ms
                    .fetch_add(t_claim.elapsed().as_millis() as u64, Ordering::SeqCst);
                if batch.is_empty() {
                    // Quiescence check on a FRESH count: exit only when
                    // nothing is queued and nobody is fetching (a peer
                    // still fetching may enqueue more). Otherwise poll.
                    let fresh = shared.store.frontier_counts(&shared.job_id).await?;
                    if fresh.queued == 0 && fresh.fetching == 0 {
                        return Ok(());
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
                let mut queue = shared.claim_queue.lock().unwrap();
                for c in batch {
                    queue.push_back((c, owner.clone()));
                }
                queue.pop_front().expect("queue just refilled")
            }
        };
        process_claim(&shared, &claim, &claim_owner).await?;
        // Time-based event flush window (1s).
        let due = {
            let last = *shared.last_flush.lock().unwrap();
            last.elapsed() >= Duration::from_secs(1)
        };
        if due {
            flush_events(&shared).await?;
        }
    }
}

/// Run (or resume) a crawl job to `max_pages` done pages with a pool
/// of `cfg.workers` tasks. Re-running with the same `job_id` resumes —
/// done pages are skipped by the claim query, expired claims are
/// reclaimable, and links that are already enqueued collapse on the
/// frontier primary key.
pub async fn run_crawl<S>(
    store: &S,
    job_id: &str,
    seeds: &[String],
    cfg: &CrawlConfig,
    owner: &str,
) -> Result<CrawlStats, CrawlError>
where
    S: StateStore + Clone + Send + Sync + 'static,
{
    // The jobs row must exist (job_events FKs to it); enqueue_job with
    // a deterministic idempotency key makes re-runs return the same row.
    // Batch 1: `nyx-jobs` may already have submitted the row (with
    // principal/dataset attribution) — reuse it instead of colliding.
    if store.get_job(job_id).await?.is_none() {
        store
            .enqueue_job(
                job_id,
                "crawl",
                "{}",
                Some(&format!("crawl-job:{job_id}")),
                now_unix(),
            )
            .await?;
    }
    let canonical_seeds: Vec<String> = seeds.iter().filter_map(|s| canonicalize_url(s)).collect();
    let seed_inserted = store
        .enqueue_frontier(job_id, &canonical_seeds, 0, now_unix())
        .await?;
    let seeded_done = store.frontier_counts(job_id).await?.done as usize;

    let dataset_name = cfg.dataset.clone().unwrap_or_else(|| job_id.to_string());
    // Direct-personality crawls (embedded CLI, bench harness) bypass
    // `JobService::submit`, which is where the dataset entity row is
    // normally created; ensure it here — before any worker appends —
    // so `dataset ls|export` can resolve the name (Batch 9
    // experiment finding; JobService paths unaffected, idempotent).
    store.ensure_dataset(&dataset_name, now_unix()).await?;

    let shared = Arc::new(Shared {
        store: Arc::new(store.clone()),
        cache: Arc::new(RobotsCache::new()),
        job_id: job_id.to_string(),
        cfg: Arc::new(cfg.clone()),
        dataset: dataset_name,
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
        blob_ms: AtomicU64::new(0),
        tx_ms: AtomicU64::new(0),
        claim_ms: AtomicU64::new(0),
        claim_queue: StdMutex::new(VecDeque::new()),
        events_buffer: StdMutex::new(Vec::new()),
        last_flush: StdMutex::new(Instant::now()),
        batch_size: (cfg.workers.max(1)) * 2,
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
    // Final event flush (best-effort on the error path: progress
    // events are observability; completion already persisted).
    if first_err.is_none() {
        flush_events(&shared).await?;
    } else {
        let _ = flush_events(&shared).await;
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
        blob_ms: shared.blob_ms.load(Ordering::SeqCst),
        tx_ms: shared.tx_ms.load(Ordering::SeqCst),
        claim_ms: shared.claim_ms.load(Ordering::SeqCst),
    })
}

/// Batch-job page processing (scrape.batch / extract.batch, Batch 1):
/// runs the exact crawl pipeline over a fixed URL list. Callers set
/// `cfg.max_depth = 0` (no link following) and
/// `cfg.max_pages = urls.len()`. Shares every mechanism with
/// [`run_crawl`] (frontier claims, politeness, fetch, snapshot,
/// extraction, single-tx completion) — only the enqueue policy differs.
pub async fn run_batch<S>(
    store: &S,
    job_id: &str,
    urls: &[String],
    cfg: &CrawlConfig,
    owner: &str,
) -> Result<CrawlStats, CrawlError>
where
    S: StateStore + Clone + Send + Sync + 'static,
{
    run_crawl(store, job_id, urls, cfg, owner).await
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
