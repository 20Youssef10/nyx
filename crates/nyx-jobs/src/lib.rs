//! `nyx-jobs` — durable job lifecycle, executor, scheduler (Phase 2 Batch 1).
//!
//! [`JobService`] submits jobs (scope + budget checked via `nyx-auth`,
//! audited, idempotency-replayed by the store), `run_worker_once`
//! claims and executes one job (`crawl` via `nyx-crawl`, `scrape.batch`
//! / `extract.batch` via the shared batch page pipeline), and
//! [`JobService::tick`] fires due schedules under the scheduler lease
//! (only `serve` ticks in production — Spike S1 model). Unsupported ops
//! fail the job with a recorded `configuration_required` error kind
//! instead of panicking; Batch 3 lands `export` / `dataset.reprocess` /
//! `monitor.run` executors.

use std::str::FromStr;
use std::sync::Arc;

use nyx_auth::{require_scope, scopes, AuthError, PrincipalService};
use nyx_crawl::driver::{run_batch, run_crawl, CrawlConfig};
use nyx_fetch::FetchOptions;
use nyx_iface::{JobState, JobStats, JobStatus, Principal};
use nyx_store::{now_unix, AnyStore, AuthStore, JobRecord, ScheduleRecord, StateStore, StoreError};
use serde_json::Value;

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-jobs";

pub mod answer;
pub mod export;
pub mod llm_extract;
pub use llm_extract::LlmExtractResult;
pub mod recall;
pub use answer::{AnswerError, REFUSAL_TEXT};
pub mod reprocess;
pub mod scrape;
pub mod webhooks;
pub use recall::{recall_scope, recall_text};
pub use scrape::{
    execute_map, execute_scrape, execute_scrape_no_store, fetch_error_code, host_of_url, JobError,
    MapExecutionOptions, ScrapeExecutionOptions,
};

/// Worker/scheduler configuration.
#[derive(Debug, Clone)]
pub struct WorkerConfig {
    /// Job claim lease TTL (seconds).
    pub lease_ttl_secs: i64,
    /// Scheduler lease TTL (seconds) for `tick`.
    pub scheduler_lease_ttl_secs: i64,
    /// Concurrent crawl workers inside one job execution.
    pub workers: usize,
    /// Per-host politeness delay (seconds).
    pub politeness_delay_secs: i64,
    /// Fetch-layer options (SSRF grants etc.) passed to the driver.
    pub fetch: FetchOptions,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        WorkerConfig {
            lease_ttl_secs: 300,
            scheduler_lease_ttl_secs: 60,
            workers: 4,
            politeness_delay_secs: 1,
            fetch: FetchOptions::default(),
        }
    }
}

/// Outcome of one executed job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobOutcome {
    /// Execution finished; job row completed under its fencing token.
    Completed {
        /// Pages completed by the driver.
        pages_done: usize,
        /// Pages terminally failed.
        pages_failed: usize,
        /// Dataset items appended.
        dataset_items: usize,
    },
    /// Execution failed (unsupported op or driver error); error kind is
    /// recorded on the job event + returned here.
    Failed {
        /// Machine-readable error kind (api-spec §8).
        error_kind: String,
    },
    /// Completion was fencing-rejected (canceled or lease taken over).
    StaleOrCanceled,
}

/// One executed job summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutedJob {
    /// Job identifier.
    pub job_id: String,
    /// Operation id.
    pub op: String,
    /// Terminal-ish outcome.
    pub outcome: JobOutcome,
}

/// Job service failures.
#[derive(Debug)]
pub enum JobsError {
    /// Store failure.
    Store(StoreError),
    /// Auth failure (scope/budget/authn).
    Auth(AuthError),
    /// Crawl driver failure.
    Crawl(nyx_crawl::driver::CrawlError),
    /// Spec payload could not be interpreted for the op.
    InvalidSpec(String),
    /// Scheduler lease not held by this tick caller.
    LeaseLost,
}

impl std::fmt::Display for JobsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JobsError::Store(e) => write!(f, "{e}"),
            JobsError::Auth(e) => write!(f, "{e}"),
            JobsError::Crawl(e) => write!(f, "{e}"),
            JobsError::InvalidSpec(m) => write!(f, "invalid job spec: {m}"),
            JobsError::LeaseLost => write!(f, "scheduler lease not held"),
        }
    }
}

impl std::error::Error for JobsError {}

impl From<StoreError> for JobsError {
    fn from(e: StoreError) -> Self {
        JobsError::Store(e)
    }
}

impl From<AuthError> for JobsError {
    fn from(e: AuthError) -> Self {
        JobsError::Auth(e)
    }
}

impl From<nyx_crawl::driver::CrawlError> for JobsError {
    fn from(e: nyx_crawl::driver::CrawlError) -> Self {
        JobsError::Crawl(e)
    }
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::fill(&mut buf);
    let mut out = String::with_capacity(bytes * 2);
    for b in &buf {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn state_from_str(s: &str) -> JobState {
    match s {
        "running" => JobState::Running,
        "paused" => JobState::Paused,
        "completed" => JobState::Completed,
        "failed" => JobState::Failed,
        "canceled" => JobState::Canceled,
        _ => JobState::Queued,
    }
}

/// Map a store job row to the surface `JobStatus` (shared with REST).
pub fn job_status_from_record(rec: &JobRecord) -> JobStatus {
    JobStatus {
        id: rec.id.clone(),
        op: rec.op.clone(),
        state: state_from_str(&rec.state),
        spec: serde_json::from_str(&rec.spec).unwrap_or(Value::Null),
        created_at: nyx_auth::rfc3339(rec.created_at),
        stats: JobStats {
            pages: rec.pages.max(0) as u64,
            bytes: 0,
            queued: rec.queued.max(0) as u64,
            errors: rec.errors.max(0) as u64,
        },
    }
}

/// Engine crawl defaults mirrored from the `crawl` execution arm in
/// [`JobService::execute`] / `nyx-crawl::CrawlConfig::default`:
/// absent `max_pages` crawls at most 100 pages, absent `depth` is 3.
const ENGINE_DEFAULT_MAX_PAGES: i64 = 100;
/// Declared `max_pages: 0` means unbounded in the engine
/// (`usize::MAX / 4` there); the estimator mirrors that with the
/// widest `i64` hold the budget store can carry, so a capped
/// principal declaring an unbounded crawl is denied at reservation
/// (there is no finite cap such a hold can fit) rather than being
/// allowed to under-reserve.
const UNBOUNDED_ESTIMATE_PAGES: i64 = i64::MAX / 4;

/// Server-side submit-time usage estimate derived from the submitted
/// spec itself (Phase 3 Batch 0, R2) — never from a principal-declared
/// page count alone. One pure derivation shared by submit
/// (reservation), completion (reconcile), failure/cancel accounting,
/// and schedule tick (reservation), so every lifecycle stage prices
/// the same spec identically.
///
/// FLOOR (declaring low cannot under-reserve): the estimate is at
/// least the spec-implied minimum work — distinct seeds for `crawl`,
/// distinct URLs for `scrape.batch` / `extract.batch` (the engine
/// fetches each at least once), 1 for other ops. A declared
/// `max_pages: 1` over 3 seeds therefore still reserves 3.
///
/// CEILING (declaring high cannot hoard beyond what the spec can
/// consume): the estimate never exceeds the spec's hard cap —
/// `depth: 0` crawls can only ever fetch the seeds; batch ops are
/// capped by their URL list (`max_pages = urls.len()` in the
/// engine); other crawls are capped by the engine-effective
/// `max_pages` (declared value, else the engine default 100; a
/// declared 0 is unbounded engine-side and maps to
/// [`UNBOUNDED_ESTIMATE_PAGES`]). Completion reconcile settles any
/// transient hold to actuals, so a floor/ceiling hold is temporary.
///
/// Nested `{spec: {…}}` wrapper shapes (e.g. a serialised
/// `StartCrawl`) are unwrapped one level — the nested `CrawlSpec`
/// fields are the submitted spec the engine reads after the surface
/// layer strips the wrapper.
///
/// Requests are estimated one per estimated page for the frontier
/// ops (`crawl` / `scrape.batch` / `extract.batch`: each attempted
/// page costs at least one fetch) and 1 for other ops, matching the
/// actuals recorded at completion.
pub fn estimate_from_spec(op: &str, spec: &Value) -> (i64, i64) {
    fn core(spec: &Value) -> &Value {
        match spec.get("spec") {
            Some(inner @ Value::Object(_)) => inner,
            _ => spec,
        }
    }
    fn distinct_count(spec: &Value, key: &str) -> i64 {
        let mut seen = std::collections::HashSet::new();
        if let Some(items) = spec.get(key).and_then(Value::as_array) {
            for item in items {
                if let Some(s) = item.as_str() {
                    if !s.is_empty() {
                        seen.insert(s.to_string());
                    }
                }
            }
        }
        seen.len() as i64
    }
    let core = core(spec);
    match op {
        "crawl" => {
            let seeds = distinct_count(core, "seeds");
            let floor = seeds.max(1);
            let depth = core.get("depth").and_then(Value::as_u64).unwrap_or(3);
            let engine_cap = match core.get("max_pages").and_then(Value::as_u64) {
                None => ENGINE_DEFAULT_MAX_PAGES,
                Some(0) => UNBOUNDED_ESTIMATE_PAGES,
                Some(n) => n.min(i64::MAX as u64) as i64,
            };
            let ceiling = if depth == 0 { seeds.max(1) } else { engine_cap };
            let pages = floor.max(engine_cap.min(ceiling));
            (pages, pages)
        }
        "scrape.batch" | "extract.batch" => {
            let urls = distinct_count(core, "urls");
            let pages = urls.max(1);
            (pages, pages)
        }
        _ => {
            // Other ops (dataset.export, dataset.reprocess,
            // monitor.run, unknown): no frontier page arithmetic in
            // the spec family today; the historical 1-page/1-request
            // estimate stands, raised to the seed/url floor if a
            // future spec shape carries one.
            let floor = distinct_count(core, "seeds")
                .max(distinct_count(core, "urls"))
                .max(1);
            (floor, 1)
        }
    }
}

/// Job lifecycle + execution + scheduling over any [`StateStore`]
/// backend (default [`AnyStore`]; tests may instantiate `S = Store`).
pub struct JobService<S: StateStore + AuthStore + Clone + Send + Sync + 'static = AnyStore> {
    store: Arc<S>,
    auth: Arc<PrincipalService<S>>,
    transport: Arc<dyn webhooks::WebhookTransport>,
    dispatch_cfg: webhooks::DispatchConfig,
    /// Injected BYO LLM provider (Batch 4): `None` = unconfigured,
    /// surfaces answer/llm: honestly `configuration_required`.
    llm_provider: Option<Arc<dyn nyx_llm::LlmProvider>>,
}

impl<S: StateStore + AuthStore + Clone + Send + Sync + 'static> JobService<S> {
    /// Build a service over a shared store + auth service (production
    /// reqwest webhook transport, 1/2/4/8s backoff).
    pub fn new(store: Arc<S>, auth: Arc<PrincipalService<S>>) -> Self {
        JobService {
            store,
            auth,
            transport: Arc::new(webhooks::ReqwestTransport),
            dispatch_cfg: webhooks::DispatchConfig::default(),
            llm_provider: None,
        }
    }

    /// Inject (or clear) the BYO LLM provider built from operator
    /// config. Surfaces call this once at startup when
    /// `nyx.toml [llm]`/`NYX_LLM_*` resolve to a provider.
    pub fn set_llm_provider(&mut self, provider: Option<Arc<dyn nyx_llm::LlmProvider>>) {
        self.llm_provider = provider;
    }

    /// The injected LLM provider, when configured.
    pub fn llm_provider(&self) -> Option<Arc<dyn nyx_llm::LlmProvider>> {
        self.llm_provider.clone()
    }

    /// Build with an injected webhook transport + dispatch config
    /// (tests use a fake transport with zero backoff).
    pub fn with_webhook_transport(
        store: Arc<S>,
        auth: Arc<PrincipalService<S>>,
        transport: Arc<dyn webhooks::WebhookTransport>,
        dispatch_cfg: webhooks::DispatchConfig,
    ) -> Self {
        JobService {
            store,
            auth,
            transport,
            dispatch_cfg,
            llm_provider: None,
        }
    }

    fn emit(&self, event: &'static str, payload: serde_json::Value, now: i64) {
        webhooks::emit_event_detached(
            Arc::clone(&self.store),
            Arc::clone(&self.transport),
            self.dispatch_cfg.clone(),
            event,
            payload,
            now,
        );
    }

    /// Submit a job. Checks the `job` base scope and the principal's
    /// daily budget, atomically reserving the estimated
    /// pages/requests for capped principals (completion reconciles
    /// actuals against the hold; failure/cancel releases it), audits
    /// the submission, and inserts under the idempotency key — a
    /// replay returns the original job's status untouched (and
    /// releases this submit's hold).
    pub async fn submit(
        &self,
        op: &str,
        spec: Value,
        idempotency_key: Option<&str>,
        principal: &Principal,
        dataset: Option<&str>,
        now: i64,
    ) -> Result<JobStatus, JobsError> {
        require_scope(principal, scopes::JOB)?;
        let (pages_est, requests_est) = estimate_from_spec(op, &spec);
        self.auth
            .check_budget(principal, pages_est, requests_est, now)
            .await?;
        // Atomic reservation for capped principals: concurrent
        // submits contend on the hold instead of all passing the
        // same pre-check. Released on replay/enqueue-error below;
        // reconciled by actuals at completion.
        let reserved = nyx_auth::budget_is_capped(principal);
        if reserved {
            self.auth
                .try_reserve_budget(principal, pages_est, requests_est, now)
                .await?;
        }
        let job_id = format!("job_{}", random_hex(8));
        let spec_text =
            serde_json::to_string(&spec).map_err(|e| JobsError::InvalidSpec(e.to_string()))?;
        let enqueued = async {
            if let Some(name) = dataset {
                self.store
                    .create_dataset(&format!("ds_{name}"), name, now)
                    .await?;
            }
            self.store
                .enqueue_job_for_principal(
                    &job_id,
                    op,
                    &spec_text,
                    idempotency_key,
                    Some(&principal.id),
                    dataset,
                    now,
                )
                .await
        }
        .await;
        let id = match enqueued {
            Ok(id) => id,
            Err(e) => {
                if reserved {
                    self.record_delta(&principal.id, -pages_est, -requests_est, now)
                        .await;
                }
                return Err(e.into());
            }
        };
        let replayed = id != job_id;
        if replayed && reserved {
            self.record_delta(&principal.id, -pages_est, -requests_est, now)
                .await;
        }
        self.auth
            .audit(
                &principal.id,
                "job.submit",
                &id,
                "allow",
                &format!("{{\"op\":\"{op}\",\"replayed\":{replayed}}}"),
                now,
            )
            .await?;
        let rec = self
            .store
            .get_job(&id)
            .await?
            .ok_or_else(|| JobsError::InvalidSpec("job vanished after submit".into()))?;
        Ok(job_status_from_record(&rec))
    }

    /// Fetch one job's status.
    pub async fn get(&self, job_id: &str) -> Result<Option<JobStatus>, JobsError> {
        Ok(self
            .store
            .get_job(job_id)
            .await?
            .map(|rec| job_status_from_record(&rec)))
    }

    /// List jobs newest-first (bounded), optionally filtered by state name.
    pub async fn list(
        &self,
        limit: usize,
        state: Option<&str>,
    ) -> Result<Vec<JobStatus>, JobsError> {
        let rows = self.store.list_jobs(limit, state).await?;
        Ok(rows.iter().map(job_status_from_record).collect())
    }

    /// Cancel a queued/running job (fencing-guarded transition).
    pub async fn cancel(
        &self,
        job_id: &str,
        principal: &Principal,
        now: i64,
    ) -> Result<bool, JobsError> {
        require_scope(principal, scopes::JOB)?;
        let rec_before = self.store.get_job(job_id).await?;
        let canceled = self.store.cancel_job(job_id, now).await?;
        if canceled {
            if let Some(rec) = &rec_before {
                if let Some(pid) = rec.submitted_by.as_deref().filter(|x| !x.is_empty()) {
                    // Settle against actuals: a queued job releases
                    // its whole hold (actuals 0); a running job keeps
                    // the pages it already incurred. The worker's
                    // completion path records nothing for a stale
                    // (canceled) claim, so this is the single settle.
                    let spec_val: Value = serde_json::from_str(&rec.spec).unwrap_or(Value::Null);
                    let (est_pages, est_requests) = estimate_from_spec(&rec.op, &spec_val);
                    let (actual_pages, actual_requests) = self.frontier_actuals(&rec.id).await;
                    if self.principal_capped(pid).await {
                        self.record_delta(
                            pid,
                            actual_pages - est_pages,
                            actual_requests - est_requests,
                            now,
                        )
                        .await;
                    } else {
                        self.record_delta(pid, actual_pages, actual_requests, now)
                            .await;
                    }
                }
            }
        }
        self.auth
            .audit(
                &principal.id,
                "job.cancel",
                job_id,
                "allow",
                &format!("{{\"canceled\":{canceled}}}"),
                now,
            )
            .await?;
        if canceled {
            self.emit(
                "job.canceled",
                serde_json::json!({"job_id": job_id, "state": "canceled"}),
                now,
            );
        }
        Ok(canceled)
    }

    /// Claim and execute at most one job. `Ok(None)` when nothing is
    /// claimable right now.
    pub async fn run_worker_once(
        &self,
        owner: &str,
        cfg: &WorkerConfig,
        now: i64,
    ) -> Result<Option<ExecutedJob>, JobsError> {
        let claim = match self
            .store
            .claim_next_job(owner, cfg.lease_ttl_secs, now)
            .await?
        {
            Some(c) => c,
            None => return Ok(None),
        };
        let rec = match self.store.get_job(&claim.job_id).await? {
            Some(r) => r,
            None => {
                let _ = self.store.fail_job(&claim, owner, now).await;
                return Ok(Some(ExecutedJob {
                    job_id: claim.job_id.clone(),
                    op: String::new(),
                    outcome: JobOutcome::Failed {
                        error_kind: "internal".into(),
                    },
                }));
            }
        };
        let op = rec.op.clone();
        let spec: Value = serde_json::from_str(&rec.spec).unwrap_or(Value::Null);
        // Claim-time recheck: the submitting principal must still be
        // active and within budget. Revoked/over-budget queued jobs
        // fail here with a recorded authz error and never execute
        // (no grant derivation, no fetches); holds are released.
        if let Some(pid) = rec.submitted_by.as_deref().filter(|x| !x.is_empty()) {
            let (rejection, capped) = self.claim_recheck(pid, now).await;
            if let Some((error_kind, detail)) = rejection {
                self.auth
                    .audit_best_effort(
                        pid,
                        "job.claim_reject",
                        &claim.job_id,
                        "deny",
                        &format!(
                            "{{\"error_kind\":\"{error_kind}\",\"detail\":\"{}\"}}",
                            escape(&detail)
                        ),
                        now,
                    )
                    .await;
                // Settle against actuals (0 for a never-executed
                // queued job; frontier rows already done still
                // count): failure must not refund incurred work.
                let (actual_pages, actual_requests) = self.frontier_actuals(&claim.job_id).await;
                if capped {
                    let (est_pages, est_requests) = estimate_from_spec(&op, &spec);
                    self.record_delta(
                        pid,
                        actual_pages - est_pages,
                        actual_requests - est_requests,
                        now,
                    )
                    .await;
                } else {
                    self.record_delta(pid, actual_pages, actual_requests, now)
                        .await;
                }
                let _ = self
                    .store
                    .record_event(
                        &claim.job_id,
                        "failed",
                        &format!(
                            "{{\"error_kind\":\"{error_kind}\",\"op\":\"{}\",\"detail\":\"{}\"}}",
                            escape(&op),
                            escape(&detail)
                        ),
                        now,
                    )
                    .await;
                let _ = self.store.fail_job(&claim, owner, now).await;
                self.emit(
                    "job.failed",
                    serde_json::json!({
                        "job_id": claim.job_id,
                        "op": op,
                        "state": "failed",
                        "error_kind": error_kind,
                    }),
                    now,
                );
                return Ok(Some(ExecutedJob {
                    job_id: claim.job_id.clone(),
                    op,
                    outcome: JobOutcome::Failed {
                        error_kind: error_kind.to_string(),
                    },
                }));
            }
        }
        let executed = self.execute(&rec, &spec, cfg, owner).await;
        match executed {
            Ok((pages_done, pages_failed, dataset_items)) => {
                let completed = self.store.complete_job(&claim, owner, now).await?;
                if completed {
                    if let Some(pid) = rec.submitted_by.as_deref().filter(|p| !p.is_empty()) {
                        // Actual requests: every attempted frontier
                        // page cost a fetch; other ops count 1.
                        let actual_requests = match op.as_str() {
                            "crawl" | "scrape.batch" | "extract.batch" => {
                                (pages_done + pages_failed) as i64
                            }
                            _ => 1,
                        };
                        if self.principal_capped(pid).await {
                            // Hold was recorded at submit: record only
                            // the delta so net usage equals actuals.
                            // Only on a fencing-accepted completion —
                            // a canceled/stale claim was already
                            // settled by the cancel path.
                            let (est_pages, est_requests) = estimate_from_spec(&op, &spec);
                            self.record_delta(
                                pid,
                                pages_done as i64 - est_pages,
                                actual_requests - est_requests,
                                now,
                            )
                            .await;
                        } else {
                            self.record_delta(pid, pages_done as i64, actual_requests, now)
                                .await;
                        }
                    }
                }
                let outcome = if completed {
                    self.emit(
                        "job.completed",
                        serde_json::json!({
                            "job_id": claim.job_id,
                            "op": op,
                            "state": "completed",
                            "pages": pages_done,
                        }),
                        now,
                    );
                    JobOutcome::Completed {
                        pages_done,
                        pages_failed,
                        dataset_items,
                    }
                } else {
                    JobOutcome::StaleOrCanceled
                };
                Ok(Some(ExecutedJob {
                    job_id: claim.job_id.clone(),
                    op,
                    outcome,
                }))
            }
            Err(execution) => {
                let error_kind = execution.error_kind.clone();
                let _ = self
                    .store
                    .record_event(
                        &claim.job_id,
                        "failed",
                        &format!(
                            "{{\"error_kind\":\"{}\",\"op\":\"{}\",\"detail\":\"{}\"}}",
                            escape(&error_kind),
                            escape(&op),
                            escape(&execution.detail)
                        ),
                        now,
                    )
                    .await;
                let failed_transition = self.store.fail_job(&claim, owner, now).await?;
                if failed_transition {
                    if let Some(pid) = rec.submitted_by.as_deref().filter(|p| !p.is_empty()) {
                        // Record actual usage incurred before the
                        // failure (frontier done/failed), settling
                        // the submit-time hold to actuals instead of
                        // refunding it wholesale. Pre-execution
                        // failures read actuals (0, 0) and release.
                        let (actual_pages, actual_requests) =
                            self.frontier_actuals(&claim.job_id).await;
                        if self.principal_capped(pid).await {
                            let (est_pages, est_requests) = estimate_from_spec(&op, &spec);
                            self.record_delta(
                                pid,
                                actual_pages - est_pages,
                                actual_requests - est_requests,
                                now,
                            )
                            .await;
                        } else {
                            self.record_delta(pid, actual_pages, actual_requests, now)
                                .await;
                        }
                    }
                }
                self.emit(
                    "job.failed",
                    serde_json::json!({
                        "job_id": claim.job_id,
                        "op": op,
                        "state": "failed",
                        "error_kind": error_kind,
                    }),
                    now,
                );
                Ok(Some(ExecutedJob {
                    job_id: claim.job_id.clone(),
                    op,
                    outcome: JobOutcome::Failed { error_kind },
                }))
            }
        }
    }

    /// Record a usage delta, surfacing failures on stderr instead of
    /// swallowing them: a lost reconcile/release silently corrupts
    /// the budget ledger (security delta §3), so it must never be a
    /// bare `let _ =`.
    async fn record_delta(&self, pid: &str, pages: i64, requests: i64, now: i64) {
        if let Err(e) = self.auth.record_usage(pid, pages, requests, now).await {
            eprintln!(
                "error: nyx-jobs: usage record failed for principal {pid} \
                 ({pages} pages, {requests} requests): {e}"
            );
        }
    }

    /// Pages/requests actually incurred by a job so far, read from
    /// the durable frontier (`done` pages succeeded; `done + failed`
    /// pages were attempted, i.e. fetched). Failure/cancel paths
    /// settle against these actuals instead of releasing the whole
    /// reservation, so work done before a failure is still charged.
    /// Non-frontier ops and store errors read (0, 0).
    async fn frontier_actuals(&self, job_id: &str) -> (i64, i64) {
        match self.store.frontier_counts(job_id).await {
            Ok(counts) => {
                let done = counts.done.max(0);
                (done, (counts.done + counts.failed).max(0))
            }
            Err(_) => (0, 0),
        }
    }

    /// Whether the named principal currently carries a finite cap
    /// (missing/errored lookups read as uncapped).
    async fn principal_capped(&self, pid: &str) -> bool {
        match self.store.get_principal(pid).await {
            Ok(Some(record)) => {
                nyx_auth::budget_is_capped(&nyx_auth::principal_from_record(&record))
            }
            _ => false,
        }
    }

    /// Claim-time recheck: (None, capped) when the job may execute;
    /// (Some((error_kind, detail)), capped) when it must fail
    /// without executing. Fail-closed on store errors.
    async fn claim_recheck(&self, pid: &str, now: i64) -> (Option<(&'static str, String)>, bool) {
        match self.store.get_principal(pid).await {
            Ok(Some(record)) => {
                let principal = nyx_auth::principal_from_record(&record);
                let capped = nyx_auth::budget_is_capped(&principal);
                if principal.revoked {
                    return (
                        Some(("authz_revoked", format!("principal {pid} is revoked"))),
                        capped,
                    );
                }
                if self.auth.check_budget(&principal, 0, 0, now).await.is_err() {
                    return (
                        Some((
                            "budget_exceeded",
                            format!("principal {pid} is over budget at claim"),
                        )),
                        capped,
                    );
                }
                (None, capped)
            }
            Ok(None) => (
                Some(("authz_revoked", format!("principal {pid} not found"))),
                false,
            ),
            Err(e) => (
                Some(("internal", format!("claim recheck failed: {e}"))),
                false,
            ),
        }
    }

    /// Advance a schedule past its current instant. False when the
    /// cron is unparseable (audited; row left due, operator-visible).
    async fn advance_schedule(&self, sched: &ScheduleRecord, now: i64) -> Result<bool, JobsError> {
        match next_due_after(sched, now) {
            Some(next) => {
                self.store.update_schedule_next_due(&sched.id, next).await?;
                Ok(true)
            }
            None => {
                self.auth
                    .audit_best_effort(
                        "scheduler",
                        "schedule.invalid_cron",
                        &sched.id,
                        "deny",
                        &format!(
                            "{{\"cron\":\"{}\"}}",
                            escape(sched.cron_expr.as_deref().unwrap_or(""))
                        ),
                        now,
                    )
                    .await;
                Ok(false)
            }
        }
    }

    /// Fetch options for one execution: the worker's base options plus,
    /// when the submitting principal holds the `net:private` grant
    /// scope, per-host private grants for the job's targets (audited
    /// pre-execution, mirroring the sync scrape/map paths — without
    /// this, async jobs silently lost the submitter's grants and
    /// loopback/private targets failed SSRF at fetch time).
    async fn grant_fetch(
        &self,
        rec: &JobRecord,
        base: &FetchOptions,
        urls: &[String],
    ) -> FetchOptions {
        let mut out = base.clone();
        let Some(pid) = rec.submitted_by.as_deref().filter(|x| !x.is_empty()) else {
            return out;
        };
        let Ok(Some(record)) = self.store.get_principal(pid).await else {
            return out;
        };
        let principal = nyx_auth::principal_from_record(&record);
        if principal.revoked {
            // Never derive grants for revoked principals (the
            // claim-time recheck fails their jobs before execution;
            // defence in depth).
            return out;
        }
        if require_scope(&principal, scopes::NET_PRIVATE).is_err() {
            return out;
        }
        let mut hosts: Vec<String> = Vec::new();
        for u in urls {
            let h = crate::host_of_url(u);
            if !h.is_empty() && !hosts.contains(&h) {
                hosts.push(h);
            }
        }
        if hosts.is_empty() {
            return out;
        }
        self.auth
            .audit_best_effort(
                pid,
                "job.net_private_grant",
                &rec.id,
                "allow",
                &format!("{{\"hosts\":{hosts:?}}}"),
                now_unix(),
            )
            .await;
        out.private_grants.push(nyx_fetch::PrivateHostGrant {
            hosts,
            reason: format!("job execution for principal {pid} (net:private grant)"),
        });
        out
    }

    /// Dispatch one claimed job. Returns driver counters on success or a
    /// recorded-failure description (never a panic on bad specs/ops).
    async fn execute(
        &self,
        rec: &JobRecord,
        spec: &Value,
        cfg: &WorkerConfig,
        owner: &str,
    ) -> Result<(usize, usize, usize), ExecutionFailure> {
        let dataset = rec.dataset.clone().or_else(|| {
            spec.get("dataset")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
        match rec.op.as_str() {
            "crawl" => {
                let seeds: Vec<String> = str_array(spec, "seeds");
                let mut ccfg = CrawlConfig {
                    max_pages: spec.get("max_pages").and_then(Value::as_u64).unwrap_or(100)
                        as usize,
                    max_depth: spec.get("depth").and_then(Value::as_u64).unwrap_or(3) as usize,
                    include: str_array(spec, "include"),
                    exclude: str_array(spec, "exclude"),
                    politeness_delay_secs: cfg.politeness_delay_secs,
                    lease_ttl_secs: cfg.lease_ttl_secs,
                    workers: cfg.workers,
                    dataset: dataset.clone(),
                    fetch: self.grant_fetch(rec, &cfg.fetch, &seeds).await,
                    ..CrawlConfig::default()
                };
                if ccfg.max_pages == 0 {
                    ccfg.max_pages = usize::MAX / 4;
                }
                let stats = run_crawl(&*self.store, &rec.id, &seeds, &ccfg, owner)
                    .await
                    .map_err(ExecutionFailure::driver)?;
                Ok((stats.pages_done, stats.pages_failed, stats.dataset_items))
            }
            "scrape.batch" | "extract.batch" => {
                let urls: Vec<String> = str_array(spec, "urls");
                let mut ccfg = CrawlConfig {
                    max_pages: urls.len().max(1),
                    max_depth: 0,
                    politeness_delay_secs: cfg.politeness_delay_secs,
                    lease_ttl_secs: cfg.lease_ttl_secs,
                    workers: cfg.workers,
                    dataset: dataset.clone().or_else(|| Some(rec.id.clone())),
                    fetch: self.grant_fetch(rec, &cfg.fetch, &urls).await,
                    ..CrawlConfig::default()
                };
                if rec.op == "extract.batch" {
                    let schema = spec
                        .get("schema")
                        .cloned()
                        .ok_or_else(|| ExecutionFailure {
                            error_kind: "schema_invalid".into(),
                            detail: "extract.batch requires spec.schema".into(),
                        })?;
                    ccfg.extract_schema = Some(schema);
                    ccfg.extract_strategy = Some(
                        spec.get("strategy")
                            .and_then(Value::as_str)
                            .unwrap_or("auto")
                            .to_string(),
                    );
                }
                let stats = run_batch(&*self.store, &rec.id, &urls, &ccfg, owner)
                    .await
                    .map_err(ExecutionFailure::driver)?;
                Ok((stats.pages_done, stats.pages_failed, stats.dataset_items))
            }
            "dataset.export" => {
                let dataset_name = dataset
                    .clone()
                    .or_else(|| {
                        spec.get("dataset_name")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .ok_or_else(|| ExecutionFailure {
                        error_kind: "schema_invalid".into(),
                        detail: "dataset.export requires spec.dataset (name)".into(),
                    })?;
                let format = spec
                    .get("format")
                    .and_then(Value::as_str)
                    .unwrap_or("jsonl")
                    .to_string();
                let outcome = crate::export::execute_export(
                    &*self.store,
                    &rec.id,
                    &dataset_name,
                    &format,
                    now_unix(),
                )
                .await
                .map_err(|e| match e {
                    crate::export::ExportError::Quarantined { pattern, url } => ExecutionFailure {
                        error_kind: "export_quarantined".into(),
                        detail: format!("{pattern} pattern in item {url}"),
                    },
                    crate::export::ExportError::Job(JobError::InvalidRequest(m)) => {
                        ExecutionFailure {
                            error_kind: "schema_invalid".into(),
                            detail: m,
                        }
                    }
                    crate::export::ExportError::Job(other) => ExecutionFailure {
                        error_kind: other.code().to_string(),
                        detail: other.to_string(),
                    },
                })?;
                let _ = self
                    .store
                    .record_event(
                        &rec.id,
                        "export",
                        &serde_json::json!({
                            "artifact_snapshot_id": outcome.artifact_snapshot_id,
                            "items": outcome.items,
                            "format": outcome.format,
                        })
                        .to_string(),
                        now_unix(),
                    )
                    .await;
                Ok((outcome.items, 0, outcome.items))
            }
            "dataset.reprocess" => {
                let dataset_name = dataset
                    .clone()
                    .or_else(|| {
                        spec.get("dataset_name")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .ok_or_else(|| ExecutionFailure {
                        error_kind: "schema_invalid".into(),
                        detail: "dataset.reprocess requires spec.dataset (name)".into(),
                    })?;
                let entity_id = match self.store.get_dataset_by_name(&dataset_name).await {
                    Ok(Some(rec)) => rec.id,
                    Ok(None) => self
                        .store
                        .create_dataset(&format!("ds_{dataset_name}"), &dataset_name, now_unix())
                        .await
                        .map_err(|e| ExecutionFailure {
                            error_kind: "internal".into(),
                            detail: e.to_string(),
                        })?,
                    Err(e) => {
                        return Err(ExecutionFailure {
                            error_kind: "internal".into(),
                            detail: e.to_string(),
                        })
                    }
                };
                let schema = spec.get("schema").cloned();
                let recipe_id = spec
                    .get("recipe_id")
                    .or_else(|| spec.get("recipe"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let pipeline_version = spec
                    .get("pipeline_version")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let strategy = spec
                    .get("strategy")
                    .and_then(Value::as_str)
                    .unwrap_or("auto")
                    .to_string();
                let request = crate::reprocess::resolve_reprocess_request(
                    &*self.store,
                    &dataset_name,
                    &entity_id,
                    schema,
                    recipe_id,
                    pipeline_version,
                    strategy,
                )
                .await
                .map_err(|e| match e {
                    JobError::InvalidRequest(m) => ExecutionFailure {
                        error_kind: "schema_invalid".into(),
                        detail: m,
                    },
                    other => ExecutionFailure {
                        error_kind: other.code().to_string(),
                        detail: other.to_string(),
                    },
                })?;
                let outcome =
                    crate::reprocess::execute_reprocess(&*self.store, &rec.id, request, now_unix())
                        .await
                        .map_err(|e| match e {
                            JobError::InvalidRequest(m) => ExecutionFailure {
                                error_kind: "schema_invalid".into(),
                                detail: m,
                            },
                            other => ExecutionFailure {
                                error_kind: other.code().to_string(),
                                detail: other.to_string(),
                            },
                        })?;
                Ok((outcome.extracted, outcome.failed, outcome.extracted))
            }
            other => Err(ExecutionFailure {
                error_kind: "configuration_required".into(),
                detail: format!("op '{other}' is not executable yet (Batch 3)"),
            }),
        }
    }

    /// Fire due schedules once under the scheduler lease. Each due
    /// schedule fires **exactly one** job per tick (missed instants are
    /// skipped, a documented catch-up policy); the job carries the
    /// deterministic idempotency key `schedule:{id}:{instant}` and the
    /// next due is advanced (croner for cron rows, interval arithmetic
    /// for legacy rows). Returns fired job ids.
    pub async fn tick(
        &self,
        owner: &str,
        cfg: &WorkerConfig,
        now: i64,
    ) -> Result<Vec<String>, JobsError> {
        let _token = self
            .store
            .acquire_scheduler_lease(owner, cfg.scheduler_lease_ttl_secs, now)
            .await?
            .ok_or(JobsError::LeaseLost)?;
        let due = self.store.list_due_schedules(now).await?;
        let mut fired = Vec::new();
        for sched in &due {
            let instant = sched.next_due;
            let job_id = format!("job_{}_{instant}", sched.id);
            let key = format!("schedule:{}:{instant}", sched.id);
            // Dataset entity + job-row dataset stamp (mirrors
            // `JobService::submit`): without this, scheduled crawl
            // output lands under a bare name with no dataset entity
            // and is invisible to dataset listing/resolution. The
            // job-id fallback matches the driver's own default.
            // Fire-time creator recheck + budget reservation
            // (mirrors submit): revoked or over-budget creators do
            // not fire this occurrence — audited, schedule advances.
            // Transient store errors skip this tick without advancing.
            let creator_pid = sched.created_by.as_deref().filter(|x| !x.is_empty());
            let mut tick_reservation: Option<(String, i64, i64)> = None;
            let mut skip_reason: Option<(&'static str, String)> = None;
            if let Some(pid) = creator_pid {
                let spec_val: Value = serde_json::from_str(&sched.spec).unwrap_or(Value::Null);
                let (est_pages, est_requests) = estimate_from_spec(&sched.op, &spec_val);
                match self.store.get_principal(pid).await {
                    Ok(Some(record)) => {
                        let creator = nyx_auth::principal_from_record(&record);
                        if creator.revoked {
                            skip_reason = Some((
                                "schedule.fire_revoked",
                                format!("creator {pid} is revoked"),
                            ));
                        } else if nyx_auth::budget_is_capped(&creator) {
                            match self
                                .auth
                                .try_reserve_budget(&creator, est_pages, est_requests, now)
                                .await
                            {
                                Ok(_) => {
                                    tick_reservation =
                                        Some((pid.to_string(), est_pages, est_requests))
                                }
                                Err(_) => {
                                    skip_reason = Some((
                                        "schedule.fire_budget_exceeded",
                                        format!("creator {pid} is over budget"),
                                    ))
                                }
                            }
                        }
                    }
                    Ok(None) => {
                        skip_reason =
                            Some(("schedule.fire_revoked", format!("creator {pid} not found")));
                    }
                    Err(_) => continue,
                }
            }
            if let Some((action, detail)) = &skip_reason {
                self.auth
                    .audit_best_effort(
                        "scheduler",
                        action,
                        &sched.id,
                        "deny",
                        &format!("{{\"detail\":\"{}\"}}", escape(detail)),
                        now,
                    )
                    .await;
                let _ = self.advance_schedule(sched, now).await?;
                continue;
            }
            let dataset_name = sched.dataset.clone().or_else(|| Some(job_id.clone()));
            if let Some(ds) = &dataset_name {
                self.store
                    .create_dataset(&format!("ds_{ds}"), ds, now)
                    .await?;
            }
            let id = self
                .store
                .enqueue_job_for_principal(
                    &job_id,
                    &sched.op,
                    &sched.spec,
                    Some(&key),
                    // Creator principal (v6) so execution-time grant
                    // derivation sees the schedule creator, not a
                    // synthetic scheduler identity; legacy rows fall
                    // back to "scheduler".
                    sched
                        .created_by
                        .as_deref()
                        .filter(|x| !x.is_empty())
                        .or(Some("scheduler")),
                    dataset_name.as_deref(),
                    now,
                )
                .await?;
            if id != job_id {
                if let Some((pid, est_pages, est_requests)) = &tick_reservation {
                    self.record_delta(pid, -*est_pages, -*est_requests, now)
                        .await;
                }
            }
            if !self.advance_schedule(sched, now).await? {
                continue;
            }
            self.auth
                .audit_best_effort(
                    "scheduler",
                    "schedule.fire",
                    &sched.id,
                    "allow",
                    &format!("{{\"job_id\":\"{id}\",\"instant\":{instant}}}"),
                    now,
                )
                .await;
            fired.push(id);
        }
        Ok(fired)
    }

    /// Worker loop: claim+execute until cancelled (`cancel` notified) or
    /// `max_iterations` claims have run (`None` = unbounded; tests pass a
    /// bound). Returns iterations performed.
    pub async fn run_worker_loop(
        &self,
        owner: &str,
        cfg: &WorkerConfig,
        cancel: Arc<tokio::sync::Notify>,
        max_iterations: Option<usize>,
    ) -> Result<usize, JobsError> {
        let mut iterations = 0usize;
        loop {
            if let Some(max) = max_iterations {
                if iterations >= max {
                    break;
                }
            }
            // Non-blocking cancel check (a stored permit resolves once).
            if tokio::time::timeout(std::time::Duration::ZERO, cancel.notified())
                .await
                .is_ok()
            {
                break;
            }
            let now = now_unix();
            let executed = self.run_worker_once(owner, cfg, now).await?;
            iterations += 1;
            if executed.is_none() {
                tokio::select! {
                    _ = cancel.notified() => break,
                    _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => {}
                }
            }
        }
        Ok(iterations)
    }
}

struct ExecutionFailure {
    error_kind: String,
    detail: String,
}

impl ExecutionFailure {
    fn driver(e: nyx_crawl::driver::CrawlError) -> Self {
        ExecutionFailure {
            error_kind: "internal".into(),
            detail: e.to_string(),
        }
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn str_array(spec: &Value, key: &str) -> Vec<String> {
    spec.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Next occurrence of a five-field cron expression strictly after
/// `now` (unix seconds), or a validation error string. Shared by the
/// scheduler tick and REST/MCP schedule creation.
pub fn cron_next_after(expr: &str, now: i64) -> Result<i64, String> {
    let cron = croner::Cron::from_str(expr).map_err(|e| format!("invalid cron expression: {e}"))?;
    let start =
        chrono::DateTime::from_timestamp(now, 0).ok_or_else(|| "clock out of range".to_string())?;
    cron.find_next_occurrence(&start, false)
        .map(|dt| dt.timestamp())
        .map_err(|e| format!("cron has no next occurrence: {e}"))
}

/// Next due instant strictly after `now` for one schedule row.
fn next_due_after(sched: &ScheduleRecord, now: i64) -> Option<i64> {
    if let Some(expr) = sched.cron_expr.as_deref() {
        let cron = croner::Cron::from_str(expr).ok()?;
        let start = chrono::DateTime::from_timestamp(now, 0)?;
        let next = cron.find_next_occurrence(&start, false).ok()?;
        return next.timestamp().into();
    }
    if let Some(every) = sched.every_seconds.filter(|e| *e > 0) {
        let mut next = sched.next_due + every;
        while next <= now {
            next += every;
        }
        return Some(next);
    }
    Some(now + 3600)
}
