//! `nyx-server` — REST projection of `nyx-iface` (axum + utoipa).
//!
//! Phase 0 / Spike S2 scope: the REST leg of the five-surface proof.
//! OpenAPI 3.1 is rendered once from the `nyx-iface` types (utoipa
//! `ToSchema` via the opt-in `utoipa` feature) and committed by
//! `scripts/gen.sh`; contract tests assert the OpenAPI component
//! schemas agree with the schemars schemas per operation
//! (architecture §6.1). Handlers are deterministic *stubs* — no engine,
//! storage, or auth is wired yet (Phases 1–2). One SSE op
//! (`GET /v1/jobs/{id}/events`) and one binary artefact
//! (`GET /v1/artifacts/{snapshot_id}/screenshot`, `image/png`) are
//! included because Spike S2's exit criteria demand both shapes.

use axum::{
    extract::Path,
    http::header::CONTENT_TYPE,
    response::sse::{Event, Sse},
    routing::{get, post},
    Json, Router,
};
use nyx_iface::{
    CrawlStarted, ErrorBody, ExtractResultData, JobEvent, JobGetRequest, JobState, JobStats,
    JobStatus, LinksInfo, OutputFormat, PageMetadata, ScrapeRequest, ScrapeResult, StartCrawl,
    Usage,
};
use serde_json::{json, Value};
use utoipa::OpenApi;

/// Stub binary artefact bytes for the screenshot endpoint (Phase 0 spike
/// plumbing only: proves the binary projection leg; real screenshots land
/// with `nyx-render` in Phase 1).
pub const STUB_SCREENSHOT_BYTES: &[u8] = b"\x89PNG\r\n\x1a\nNYX-PHASE0-SPIKE-BINARY-ARTEFACT";

/// Stub snapshot identifier used by the Phase 0 handlers.
pub const STUB_SNAPSHOT_ID: &str = "sha256:phase0-stub-snapshot";

/// Fixed stub timestamp (deterministic spike output; real handlers stamp
/// RFC 3339 UTC now()).
const STUB_TIMESTAMP: &str = "2026-12-13T00:00:00Z";

/// OpenAPI document type: the single rendered source for SDK generation.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Nyx API",
        version = "0.1.0",
        description = "Nyx — The night crawler. Local-first, agent-native web data engine. \
                       Phase 0 Spike S2 surface: schemas are rendered from nyx-iface types; \
                       handlers are deterministic stubs until the engine lands (Phase 1)."
    ),
    paths(
        healthz,
        scrape_sync,
        scrape_batch_submit,
        crawl_submit,
        map_sync,
        extract_sync,
        extract_batch_submit,
        job_list,
        job_status_get,
        job_events_stream,
        job_cancel,
        metrics_handler,
        openapi_json_auth,
        screenshot
    ),
    components(schemas(
        ScrapeRequest,
        ScrapeResult,
        nyx_iface::MapRequest,
        nyx_iface::MapResult,
        StartCrawl,
        nyx_iface::CrawlSpec,
        CrawlStarted,
        JobStatus,
        JobStats,
        JobState,
        JobEvent,
        JobGetRequest,
        ErrorBody,
        nyx_iface::ErrorDetail,
        LinksInfo,
        ExtractResultData,
        nyx_iface::Provenance,
        PageMetadata,
        Usage,
        OutputFormat,
        nyx_iface::RenderMode,
        nyx_iface::CacheMode,
        nyx_iface::ExtractSpec,
        nyx_iface::PageAction,
        ExtractRequest,
        ExtractResult
    )),
    tags((name = "nyx", description = "Nyx operations (projections of nyx-iface)"))
)]
pub struct ApiDoc;

/// Render the OpenAPI 3.1 document as pretty JSON (used by
/// `scripts/gen.sh` via the `nyx-gen-openapi` binary and by the
/// contract tests).
pub fn openapi_pretty_json() -> String {
    ApiDoc::openapi()
        .to_pretty_json()
        .expect("generated OpenAPI document must serialise")
}

/// Deterministic Phase 0 stub scrape result: echoes the requested URL and
/// formats with empty content. Replaced by the real engine in Phase 1.
pub fn toy_scrape_result(req: &ScrapeRequest) -> ScrapeResult {
    let wants = |f: OutputFormat| req.formats.contains(&f);
    ScrapeResult {
        url: req.url.clone(),
        final_url: req.url.clone(),
        snapshot_id: STUB_SNAPSHOT_ID.to_string(),
        status: 200,
        markdown: wants(OutputFormat::Markdown).then(|| format!("# {}\n", req.url)),
        links: wants(OutputFormat::Links).then_some(LinksInfo::default()),
        screenshot_id: wants(OutputFormat::Screenshot)
            .then(|| "phase0-stub-screenshot".to_string()),
        extract: None,
        metadata: PageMetadata::default(),
        source_trust: nyx_iface::SOURCE_TRUST.to_string(),
        usage: Usage {
            render: req.render == nyx_iface::RenderMode::Always,
            ..Usage::default()
        },
    }
}

/// Deterministic Phase 0 stub accepted-crawl payload.
pub fn toy_crawl_started(req: &StartCrawl) -> CrawlStarted {
    CrawlStarted {
        job: JobStatus {
            id: "job_phase0_stub".to_string(),
            op: "crawl".to_string(),
            state: JobState::Queued,
            spec: serde_json::to_value(&req.spec).unwrap_or(Value::Null),
            created_at: STUB_TIMESTAMP.to_string(),
            stats: JobStats::default(),
        },
    }
}

/// Deterministic Phase 0 stub job snapshot.
pub fn toy_job_status(id: &str) -> JobStatus {
    JobStatus {
        id: id.to_string(),
        op: "crawl".to_string(),
        state: JobState::Running,
        spec: Value::Null,
        created_at: STUB_TIMESTAMP.to_string(),
        stats: JobStats {
            pages: 1,
            bytes: 0,
            queued: 0,
            errors: 0,
        },
    }
}

/// The two stub events every Phase 0 job stream emits (page, then the
/// terminal completion) — the SSE leg of Spike S2.
pub fn toy_job_events(id: &str) -> Vec<JobEvent> {
    vec![
        JobEvent::Page {
            url: "https://example.invalid/".to_string(),
            snapshot_id: STUB_SNAPSHOT_ID.to_string(),
            status: 200,
            ms: 0,
            depth: 0,
        },
        JobEvent::Completed {
            job_id: id.to_string(),
            state: JobState::Completed,
            pages: 1,
            duration_s: 0.0,
        },
    ]
}

/// `GET /healthz` — unauthenticated, information-free (api-spec §1).
#[utoipa::path(
    get,
    path = "/healthz",
    responses((status = 200, description = "Service healthy"))
)]
async fn healthz() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "nyx",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// `POST /v1/scrape` — sync scrape (Phase 0 stub result).
#[utoipa::path(
    post,
    path = "/v1/scrape",
    request_body = ScrapeRequest,
    responses(
        (status = 200, description = "Scrape result", body = ScrapeResult),
        (status = 400, description = "Error", body = ErrorBody)
    )
)]
async fn scrape(Json(req): Json<ScrapeRequest>) -> Json<ScrapeResult> {
    Json(toy_scrape_result(&req))
}

/// `POST /v1/crawl` — start a crawl job (202 + `JobAccepted` shape).
#[utoipa::path(
    post,
    path = "/v1/crawl",
    request_body = StartCrawl,
    responses(
        (status = 202, description = "Crawl accepted", body = CrawlStarted),
        (status = 400, description = "Error", body = ErrorBody)
    )
)]
async fn start_crawl(Json(req): Json<StartCrawl>) -> (axum::http::StatusCode, Json<CrawlStarted>) {
    (
        axum::http::StatusCode::ACCEPTED,
        Json(toy_crawl_started(&req)),
    )
}

/// `GET /v1/jobs/{id}` — job status.
#[utoipa::path(
    get,
    path = "/v1/jobs/{id}",
    params(("id" = String, Path, description = "Job identifier")),
    responses(
        (status = 200, description = "Job status", body = JobStatus),
        (status = 404, description = "Error", body = ErrorBody)
    )
)]
async fn job_get(Path(id): Path<String>) -> Json<JobStatus> {
    Json(toy_job_status(&id))
}

/// `GET /v1/jobs/{id}/events` — SSE job event stream (Spike S2 SSE leg).
#[utoipa::path(
    get,
    path = "/v1/jobs/{id}/events",
    params(("id" = String, Path, description = "Job identifier")),
    responses(
        (status = 200, description = "Job events (Server-Sent Events)", content_type = "text/event-stream", body = JobEvent),
        (status = 404, description = "Error", body = ErrorBody)
    )
)]
async fn job_events(
    Path(id): Path<String>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>>> {
    let events = toy_job_events(&id).into_iter().map(|event| {
        let name = event.sse_name();
        let data = serde_json::to_string(&event).unwrap_or_default();
        Ok::<Event, std::convert::Infallible>(Event::default().event(name).data(data))
    });
    Sse::new(tokio_stream::iter(events))
}

/// `GET /v1/artifacts/{snapshot_id}/screenshot` — binary artefact bytes
/// (Spike S2 binary leg; serves the Phase 0 stub bytes).
#[utoipa::path(
    get,
    path = "/v1/artifacts/{snapshot_id}/screenshot",
    params(("snapshot_id" = String, Path, description = "Snapshot identifier")),
    responses(
        (status = 200, description = "Screenshot PNG bytes", content_type = "image/png"),
        (status = 404, description = "Error", body = ErrorBody)
    )
)]
async fn screenshot(
    Path(_snapshot_id): Path<String>,
) -> ([(axum::http::HeaderName, &'static str); 1], &'static [u8]) {
    ([(CONTENT_TYPE, "image/png")], STUB_SCREENSHOT_BYTES)
}

/// `GET /openapi.json` — the rendered document. Auth in server mode lands
/// with principals (Phase 2); Phase 0 serves it openly for the spike.
#[utoipa::path(
    get,
    path = "/openapi.json",
    responses((status = 200, description = "OpenAPI 3.1 document", content_type = "application/json"))
)]
async fn openapi_json() -> Json<Value> {
    let value: Value = serde_json::from_str(&openapi_pretty_json()).unwrap_or(Value::Null);
    Json(value)
}

/// Build the Phase 0 router (REST + SSE + OpenAPI). MCP over HTTP is
/// hosted by `nyx serve` at `/mcp` from Phase 2 — not in this spike.
pub fn router() -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/scrape", post(scrape))
        .route("/v1/crawl", post(start_crawl))
        .route("/v1/jobs/{id}", get(job_get))
        .route("/v1/jobs/{id}/events", get(job_events))
        .route("/v1/artifacts/{snapshot_id}/screenshot", get(screenshot))
        .route("/openapi.json", get(openapi_json))
}

// ---------------------------------------------------------------------------
// Real REST surface (Batch 2): AppState + auth + core handlers + serve.
// The Phase 0 stub router above (`router()`) is retained verbatim for the
// Spike S2 contract tests; production serving goes through
// `router_with_state` / `serve`.
// ---------------------------------------------------------------------------

use std::path::Path as StdPath;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use nyx_auth::{require_scope, scopes, AuthError, PrincipalService};
use nyx_fetch::{FetchOptions, PrivateHostGrant, RobotsOverride};
use nyx_iface::{
    ExtractRequest, ExtractResult, MapRequest, Principal, Provenance as IfaceProvenance,
};
use nyx_jobs::{host_of_url, JobError, JobService, WorkerConfig};
use nyx_store::{now_unix, JobRecord, SqliteStore, StoreError};
use serde::Deserialize;

/// In-memory Prometheus counters (updated by handlers + serve loops).
#[derive(Debug, Default)]
pub struct Metrics {
    /// Job submissions accepted (incl. idempotent replays).
    pub submitted: AtomicU64,
    /// Jobs completed by serve worker loops.
    pub completed: AtomicU64,
    /// Jobs failed by serve worker loops.
    pub failed: AtomicU64,
    /// Pages fetched (sync ops + job completions).
    pub pages: AtomicU64,
    /// Authenticated requests served.
    pub requests: AtomicU64,
}

impl Metrics {
    /// Render Prometheus text exposition (HELP/TYPE + samples).
    pub fn render(&self) -> String {
        let mut out = String::new();
        let mut gauge = |name: &str, help: &str, value: &AtomicU64| {
            out.push_str(&format!(
                "# HELP {name} {help}\n# TYPE {name} counter\n{name} {}\n",
                value.load(Ordering::Relaxed)
            ));
        };
        gauge(
            "nyx_jobs_submitted_total",
            "Jobs submitted via API surfaces",
            &self.submitted,
        );
        gauge(
            "nyx_jobs_completed_total",
            "Jobs completed by serve workers",
            &self.completed,
        );
        gauge(
            "nyx_jobs_failed_total",
            "Jobs failed by serve workers",
            &self.failed,
        );
        gauge(
            "nyx_pages_fetched_total",
            "Pages fetched (sync + jobs)",
            &self.pages,
        );
        gauge(
            "nyx_requests_total",
            "Authenticated API requests served",
            &self.requests,
        );
        out
    }
}

/// Shared application state for the real router.
#[derive(Clone)]
pub struct AppState {
    /// SQLite store (alias `Store`).
    pub store: Arc<SqliteStore>,
    /// Job lifecycle/executor service.
    pub jobs: Arc<JobService>,
    /// Principal/budget/audit service.
    pub auth: Arc<PrincipalService<SqliteStore>>,
    /// Prometheus counters.
    pub metrics: Arc<Metrics>,
    /// When true, requests without a bearer key act as the implicit
    /// owner principal. Explicit constructor choice (loopback dev /
    /// tests / CLI serve on loopback); never ambient, never settable
    /// per-request.
    pub allow_implicit_owner: bool,
    /// Base fetch options for sync execution (tests inject loopback
    /// grants here; production serve uses defaults + scoped grants).
    pub fetch_options: FetchOptions,
}

/// State construction failure.
#[derive(Debug)]
pub enum StateError {
    /// Store open/init failure.
    Store(StoreError),
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StateError::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StateError {}

impl From<StoreError> for StateError {
    fn from(e: StoreError) -> Self {
        StateError::Store(e)
    }
}

/// Open the store at `db_path`, initialise schema, and build state.
/// Spawns no loops — `serve` owns background workers/scheduler.
pub async fn state_for(
    db_path: &StdPath,
    allow_implicit_owner: bool,
) -> Result<AppState, StateError> {
    state_for_with_options(db_path, allow_implicit_owner, FetchOptions::default()).await
}

/// Like [`state_for`] with explicit base fetch options (test fixtures
/// inject loopback `PrivateHostGrant`s here — test-only by construction).
pub async fn state_for_with_options(
    db_path: &StdPath,
    allow_implicit_owner: bool,
    fetch_options: FetchOptions,
) -> Result<AppState, StateError> {
    let store = Arc::new(SqliteStore::connect(db_path).await?);
    store.init_schema().await?;
    let auth = Arc::new(PrincipalService::new(Arc::clone(&store)));
    let jobs = Arc::new(JobService::new(Arc::clone(&store), Arc::clone(&auth)));
    Ok(AppState {
        store,
        jobs,
        auth,
        metrics: Arc::new(Metrics::default()),
        allow_implicit_owner,
        fetch_options,
    })
}

/// Boxed §8 error response (keeps `ApiResult`'s Err variant small for
/// clippy while implementing `IntoResponse` directly).
pub struct ApiErrorResponse(Box<(StatusCode, Json<ErrorBody>)>);

impl axum::response::IntoResponse for ApiErrorResponse {
    fn into_response(self) -> axum::response::Response {
        (*self.0).into_response()
    }
}

type ApiResult<T> = Result<T, ApiErrorResponse>;

fn err(op: &str, e: JobError) -> ApiErrorResponse {
    let status = StatusCode::from_u16(e.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    ApiErrorResponse(Box::new((status, Json(e.into_error_body(op)))))
}

fn not_found(op: &str, what: &str) -> ApiErrorResponse {
    let mut detail = nyx_iface::ErrorDetail::new("not_found", &format!("{what} not found"), 404);
    detail.op = Some(op.to_string());
    ApiErrorResponse(Box::new((
        StatusCode::NOT_FOUND,
        Json(ErrorBody::new(detail)),
    )))
}

async fn authenticate(state: &AppState, headers: &HeaderMap) -> Result<Principal, JobError> {
    if let Some(value) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        return state
            .auth
            .authenticate(value, now_unix())
            .await
            .map_err(JobError::from);
    }
    if state.allow_implicit_owner {
        return state
            .auth
            .bootstrap_owner(now_unix())
            .await
            .map_err(JobError::from);
    }
    Err(JobError::Auth(AuthError::InvalidCredentials))
}

async fn authorize(
    state: &AppState,
    headers: &HeaderMap,
    scope: &str,
) -> Result<Principal, JobError> {
    let principal = authenticate(state, headers).await?;
    require_scope(&principal, scope).map_err(JobError::from)?;
    Ok(principal)
}

fn jobs_err(e: nyx_jobs::JobsError) -> JobError {
    match e {
        nyx_jobs::JobsError::Auth(a) => JobError::Auth(a),
        nyx_jobs::JobsError::Store(s) => JobError::Store(s),
        nyx_jobs::JobsError::Crawl(e) => JobError::Internal(e.to_string()),
        nyx_jobs::JobsError::InvalidSpec(m) => JobError::InvalidRequest(m),
        nyx_jobs::JobsError::LeaseLost => JobError::Internal("scheduler lease lost".into()),
    }
}

/// Per-request fetch options: principal grant scopes widen the base
/// options for this target only (audited pre-execution, §10).
/// `net:private` adds a host grant for the target host;
/// `robots:override` (required when `respect_robots` is false)
/// records reason+attestation stamped with the principal id.
async fn build_fetch_options(
    state: &AppState,
    principal: &Principal,
    target_url: &str,
    respect_robots: bool,
    timeout_ms: Option<u32>,
) -> Result<FetchOptions, JobError> {
    let mut opts = state.fetch_options.clone();
    if let Some(ms) = timeout_ms {
        opts.timeout = std::time::Duration::from_millis(u64::from(ms.clamp(1, 120_000)));
    }
    if require_scope(principal, scopes::NET_PRIVATE).is_ok() {
        let host = host_of_url(target_url);
        if !host.is_empty() {
            opts.private_grants.push(PrivateHostGrant {
                hosts: vec![host],
                reason: format!("rest net:private principal {}", principal.id),
            });
            state
                .auth
                .audit(
                    &principal.id,
                    "scrape.net_private",
                    target_url,
                    "allow",
                    "{}",
                    now_unix(),
                )
                .await?;
        }
    }
    if !respect_robots {
        require_scope(principal, scopes::ROBOTS_OVERRIDE).map_err(JobError::from)?;
        let stamp = format!("rest principal {}", principal.id);
        opts.robots_override = Some(RobotsOverride {
            reason: stamp.clone(),
            attestation: stamp,
        });
        state
            .auth
            .audit(
                &principal.id,
                "scrape.robots_override",
                target_url,
                "allow",
                "{}",
                now_unix(),
            )
            .await?;
    }
    Ok(opts)
}

/// Encode an opaque jobs-list cursor from the last row of a page.
pub fn encode_job_cursor(created_at: i64, id: &str) -> String {
    format!("{created_at}:{id}")
}

/// Decode a jobs-list cursor; `None` when malformed.
pub fn decode_job_cursor(cursor: &str) -> Option<(i64, String)> {
    let (at, id) = cursor.split_once(':')?;
    if id.is_empty() {
        return None;
    }
    Some((at.parse().ok()?, id.to_string()))
}

fn job_json(rec: &JobRecord) -> Value {
    serde_json::to_value(nyx_jobs::job_status_from_record(rec)).unwrap_or(Value::Null)
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct JobListQuery {
    status: Option<String>,
    op: Option<String>,
    limit: Option<usize>,
    cursor: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EventsQuery {
    after_seq: Option<i64>,
}

/// `POST /v1/scrape` (real handler; scope `scrape`).
#[utoipa::path(
    post,
    path = "/v1/scrape",
    request_body = ScrapeRequest,
    responses(
        (status = 200, description = "Scrape result", body = ScrapeResult),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 429, description = "Error", body = ErrorBody),
        (status = 503, description = "Error", body = ErrorBody)
    )
)]
async fn scrape_sync(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ScrapeRequest>,
) -> ApiResult<Json<ScrapeResult>> {
    let principal = authorize(&state, &headers, scopes::SCRAPE)
        .await
        .map_err(|e| err("scrape", e))?;
    if req.render == nyx_iface::RenderMode::Always {
        return Err(err(
            "scrape",
            JobError::ConfigurationRequired(
                "render=always via REST is not wired yet (Batch 2); use render=never|auto or the CLI render path"
                    .into(),
            ),
        ));
    }
    let fetch = build_fetch_options(
        &state,
        &principal,
        &req.url,
        req.respect_robots,
        Some(req.timeout_ms),
    )
    .await
    .map_err(|e| err("scrape", e))?;
    state
        .auth
        .check_budget(&principal, 1, 1, now_unix())
        .await
        .map_err(|e| err("scrape", JobError::from(e)))?;
    let wants_json_format = req.formats.contains(&nyx_iface::OutputFormat::Json);
    let exec_opts = nyx_jobs::ScrapeExecutionOptions {
        fetch,
        only_main_content: req.only_main_content,
        extract: if wants_json_format {
            req.extract.clone()
        } else {
            None
        },
        render_reason: (req.render == nyx_iface::RenderMode::Auto)
            .then(|| "auto: http path via REST (render uplift is CLI-only in Batch 2)".to_string()),
    };
    let mut result = nyx_jobs::execute_scrape(&state.store, &req.url, &exec_opts)
        .await
        .map_err(|e| err("scrape", e))?;
    if !req.formats.contains(&nyx_iface::OutputFormat::Markdown) {
        result.markdown = None;
    }
    if !req.formats.contains(&nyx_iface::OutputFormat::Links) {
        result.links = None;
    }
    let _ = state
        .auth
        .record_usage(&principal.id, 1, 1, now_unix())
        .await;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    state.metrics.pages.fetch_add(1, Ordering::Relaxed);
    Ok(Json(result))
}

/// `POST /v1/map` (scope `scrape`).
#[utoipa::path(
    post,
    path = "/v1/map",
    request_body = MapRequest,
    responses(
        (status = 200, description = "Map result", body = nyx_iface::MapResult),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 429, description = "Error", body = ErrorBody)
    )
)]
async fn map_sync(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<MapRequest>,
) -> ApiResult<Json<nyx_iface::MapResult>> {
    let principal = authorize(&state, &headers, scopes::SCRAPE)
        .await
        .map_err(|e| err("map", e))?;
    let fetch = build_fetch_options(&state, &principal, &req.url, req.respect_robots, None)
        .await
        .map_err(|e| err("map", e))?;
    state
        .auth
        .check_budget(&principal, 1, 1, now_unix())
        .await
        .map_err(|e| err("map", JobError::from(e)))?;
    let opts = nyx_jobs::MapExecutionOptions {
        fetch,
        ..nyx_jobs::MapExecutionOptions::default()
    };
    let result = nyx_jobs::execute_map(&req.url, &req, &opts)
        .await
        .map_err(|e| err("map", e))?;
    let _ = state
        .auth
        .record_usage(&principal.id, 1, 1, now_unix())
        .await;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    state.metrics.pages.fetch_add(1, Ordering::Relaxed);
    Ok(Json(result))
}

/// `POST /v1/extract` (scope `extract`).
#[utoipa::path(
    post,
    path = "/v1/extract",
    request_body = ExtractRequest,
    responses(
        (status = 200, description = "Extract result", body = ExtractResult),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 429, description = "Error", body = ErrorBody)
    )
)]
async fn extract_sync(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ExtractRequest>,
) -> ApiResult<Json<ExtractResult>> {
    let principal = authorize(&state, &headers, scopes::EXTRACT)
        .await
        .map_err(|e| err("extract", e))?;
    state
        .auth
        .check_budget(&principal, 1, 1, now_unix())
        .await
        .map_err(|e| err("extract", JobError::from(e)))?;
    let started = std::time::Instant::now();
    let (html, final_url, fetched) = if let Some(html) = &req.html {
        (html.clone(), String::new(), false)
    } else if let Some(url) = &req.url {
        let fetch = build_fetch_options(&state, &principal, url, true, None)
            .await
            .map_err(|e| err("extract", e))?;
        let cache = nyx_fetch::RobotsCache::new();
        let outcome = nyx_fetch::fetch_url_with_cache(url, &fetch, &cache)
            .await
            .map_err(|e| err("extract", JobError::from(e)))?;
        (
            String::from_utf8_lossy(&outcome.body).into_owned(),
            outcome.final_url.clone(),
            true,
        )
    } else {
        return Err(err(
            "extract",
            JobError::InvalidRequest("extract requires either url or html".into()),
        ));
    };
    let outcome = nyx_extract::extract_record(&html, Some(&final_url), &req.schema, &req.strategy);
    let records = outcome
        .records
        .into_iter()
        .map(|rec| ExtractResultData {
            data: rec.data,
            provenance: IfaceProvenance {
                strategy: rec.provenance.strategy,
                selector: rec.provenance.selector,
                confidence: rec.provenance.confidence,
            },
            validation: rec.validation,
        })
        .collect();
    let _ = state
        .auth
        .record_usage(&principal.id, 1, 1, now_unix())
        .await;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    if fetched {
        state.metrics.pages.fetch_add(1, Ordering::Relaxed);
    }
    Ok(Json(ExtractResult {
        records,
        source_trust: nyx_iface::SOURCE_TRUST.to_string(),
        usage: nyx_iface::Usage {
            requests: u64::from(fetched),
            duration_ms: started.elapsed().as_millis() as u64,
            ..nyx_iface::Usage::default()
        },
    }))
}

async fn submit_job(
    state: &AppState,
    headers: &HeaderMap,
    op_name: &str,
    op: &str,
    spec: Value,
) -> Result<JobStatus, JobError> {
    let principal = authorize(state, headers, scopes::JOB).await?;
    let dataset = spec
        .get("dataset")
        .and_then(Value::as_str)
        .map(str::to_string);
    let idem = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let status = state
        .jobs
        .submit(
            op,
            spec,
            idem.as_deref(),
            &principal,
            dataset.as_deref(),
            now_unix(),
        )
        .await
        .map_err(jobs_err)?;
    state.metrics.submitted.fetch_add(1, Ordering::Relaxed);
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    let _ = op_name;
    Ok(status)
}

/// `POST /v1/scrape/batch` (scope `job`; 202).
#[utoipa::path(
    post,
    path = "/v1/scrape/batch",
    request_body = Value,
    responses(
        (status = 202, description = "Batch accepted", body = CrawlStarted),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 429, description = "Error", body = ErrorBody)
    )
)]
async fn scrape_batch_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(spec): Json<Value>,
) -> ApiResult<(StatusCode, Json<CrawlStarted>)> {
    if spec.get("urls").and_then(Value::as_array).is_none() {
        return Err(err(
            "scrape.batch",
            JobError::InvalidRequest("scrape.batch requires spec.urls: [...]".into()),
        ));
    }
    let job = submit_job(&state, &headers, "scrape.batch", "scrape.batch", spec)
        .await
        .map_err(|e| err("scrape.batch", e))?;
    Ok((StatusCode::ACCEPTED, Json(CrawlStarted { job })))
}

/// `POST /v1/extract/batch` (scope `job`; 202).
#[utoipa::path(
    post,
    path = "/v1/extract/batch",
    request_body = Value,
    responses(
        (status = 202, description = "Batch accepted", body = CrawlStarted),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 429, description = "Error", body = ErrorBody)
    )
)]
async fn extract_batch_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(spec): Json<Value>,
) -> ApiResult<(StatusCode, Json<CrawlStarted>)> {
    if spec.get("urls").and_then(Value::as_array).is_none() || spec.get("schema").is_none() {
        return Err(err(
            "extract.batch",
            JobError::InvalidRequest("extract.batch requires spec.urls and spec.schema".into()),
        ));
    }
    let job = submit_job(&state, &headers, "extract.batch", "extract.batch", spec)
        .await
        .map_err(|e| err("extract.batch", e))?;
    Ok((StatusCode::ACCEPTED, Json(CrawlStarted { job })))
}

/// `POST /v1/crawl` (real handler; scope `job`; 202 `{job:{…}}`).
#[utoipa::path(
    post,
    path = "/v1/crawl",
    request_body = nyx_iface::StartCrawl,
    responses(
        (status = 202, description = "Crawl accepted", body = CrawlStarted),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 429, description = "Error", body = ErrorBody),
        (status = 503, description = "Error", body = ErrorBody)
    )
)]
async fn crawl_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<nyx_iface::StartCrawl>,
) -> ApiResult<(StatusCode, Json<CrawlStarted>)> {
    if req.schedule.is_some() {
        return Err(err(
            "crawl",
            JobError::ConfigurationRequired(
                "scheduled crawls via REST land with the schedule endpoints (Batch 3)".into(),
            ),
        ));
    }
    let spec = serde_json::to_value(&req.spec)
        .map_err(|e| err("crawl", JobError::InvalidRequest(e.to_string())))?;
    let job = submit_job(&state, &headers, "crawl", "crawl", spec)
        .await
        .map_err(|e| err("crawl", e))?;
    Ok((StatusCode::ACCEPTED, Json(CrawlStarted { job })))
}

/// `GET /v1/jobs` (scope `job`; keyset cursor pagination).
#[utoipa::path(
    get,
    path = "/v1/jobs",
    params(
        ("status" = Option<String>, Query, description = "Filter by state"),
        ("op" = Option<String>, Query, description = "Filter by op"),
        ("limit" = Option<usize>, Query, description = "Page size (default 50, max 200)"),
        ("cursor" = Option<String>, Query, description = "Opaque cursor from a previous page")
    ),
    responses(
        (status = 200, description = "Job page {data, next_cursor}"),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn job_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<JobListQuery>,
) -> ApiResult<Json<Value>> {
    authorize(&state, &headers, scopes::JOB)
        .await
        .map_err(|e| err("job.list", e))?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let after = match &q.cursor {
        Some(c) => Some(decode_job_cursor(c).ok_or_else(|| {
            err(
                "job.list",
                JobError::InvalidRequest("malformed cursor".into()),
            )
        })?),
        None => None,
    };
    let mut rows = state
        .store
        .list_jobs_keyset(limit + 1, q.status.as_deref(), q.op.as_deref(), after)
        .await
        .map_err(|e| err("job.list", JobError::from(e)))?;
    let next_cursor = if rows.len() > limit {
        rows.truncate(limit);
        rows.last().map(|r| encode_job_cursor(r.created_at, &r.id))
    } else {
        None
    };
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(json!({
        "data": rows.iter().map(job_json).collect::<Vec<_>>(),
        "next_cursor": next_cursor,
    })))
}

/// `GET /v1/jobs/{id}` (real handler; scope `job`).
#[utoipa::path(
    get,
    path = "/v1/jobs/{id}",
    params(("id" = String, Path, description = "Job identifier")),
    responses(
        (status = 200, description = "Job status", body = JobStatus),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 404, description = "Error", body = ErrorBody)
    )
)]
async fn job_status_get(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<Json<JobStatus>> {
    authorize(&state, &headers, scopes::JOB)
        .await
        .map_err(|e| err("job.get", e))?;
    match state
        .jobs
        .get(&id)
        .await
        .map_err(|e| err("job.get", jobs_err(e)))?
    {
        Some(status) => {
            state.metrics.requests.fetch_add(1, Ordering::Relaxed);
            Ok(Json(status))
        }
        None => Err(not_found("job.get", "job")),
    }
}

/// `POST /v1/jobs/{id}/cancel` (scope `job`).
#[utoipa::path(
    post,
    path = "/v1/jobs/{id}/cancel",
    params(("id" = String, Path, description = "Job identifier")),
    responses(
        (status = 200, description = "Job status after cancel request", body = JobStatus),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 404, description = "Error", body = ErrorBody)
    )
)]
async fn job_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<Json<JobStatus>> {
    let principal = authorize(&state, &headers, scopes::JOB)
        .await
        .map_err(|e| err("job.cancel", e))?;
    // Already-terminal jobs: cancel is a no-op transition; return the
    // current status (200) rather than an error — cancel is idempotent
    // from the caller's point of view.
    state
        .jobs
        .cancel(&id, &principal, now_unix())
        .await
        .map_err(|e| err("job.cancel", jobs_err(e)))?;
    match state
        .jobs
        .get(&id)
        .await
        .map_err(|e| err("job.cancel", jobs_err(e)))?
    {
        Some(status) => {
            state.metrics.requests.fetch_add(1, Ordering::Relaxed);
            Ok(Json(status))
        }
        None => Err(not_found("job.cancel", "job")),
    }
}

fn stored_event_to_sse(rec: &nyx_store::JobEventRecord) -> Event {
    let name = match rec.kind.as_str() {
        "page" | "page_failed" => "page",
        "failed" => "job.failed",
        other => other,
    };
    Event::default().event(name).data(rec.payload.clone())
}

/// `GET /v1/jobs/{id}/events` (real SSE tail; scope `job`).
/// Resume: `?after_seq=N` continues after seq N. Stored kinds map as:
/// `page`/`page_failed` → `page`, `failed` → `job.failed`; a synthetic
/// terminal event (`job.completed`/`job.failed`/`job.canceled`) follows
/// once the job is terminal and the log is drained, then the stream ends.
#[utoipa::path(
    get,
    path = "/v1/jobs/{id}/events",
    params(
        ("id" = String, Path, description = "Job identifier"),
        ("after_seq" = Option<i64>, Query, description = "Resume after this job_events seq")
    ),
    responses(
        (status = 200, description = "Job events (Server-Sent Events)", content_type = "text/event-stream", body = JobEvent),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 404, description = "Error", body = ErrorBody)
    )
)]
async fn job_events_stream(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<EventsQuery>,
) -> ApiResult<Sse<impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>>>> {
    authorize(&state, &headers, scopes::JOB)
        .await
        .map_err(|e| err("job.events", e))?;
    if state
        .jobs
        .get(&id)
        .await
        .map_err(|e| err("job.events", jobs_err(e)))?
        .is_none()
    {
        return Err(not_found("job.events", "job"));
    }
    struct Tail {
        store: Arc<SqliteStore>,
        job_id: String,
        after: i64,
        done: bool,
    }
    let stream = futures_util::stream::unfold(
        Tail {
            store: Arc::clone(&state.store),
            job_id: id,
            after: q.after_seq.unwrap_or(0),
            done: false,
        },
        |mut tail| async move {
            if tail.done {
                return None;
            }
            loop {
                match tail
                    .store
                    .list_job_events(&tail.job_id, tail.after, 100)
                    .await
                {
                    Ok(events) => {
                        if let Some(first) = events.first() {
                            tail.after = first.seq;
                            let event = stored_event_to_sse(first);
                            return Some((Ok::<Event, std::convert::Infallible>(event), tail));
                        }
                    }
                    Err(e) => {
                        tail.done = true;
                        let event = Event::default().event("job.failed").data(
                            json!({"job_id": tail.job_id, "state": "failed", "error_kind": "internal", "detail": e.to_string()})
                                .to_string(),
                        );
                        return Some((Ok(event), tail));
                    }
                }
                match tail.store.get_job(&tail.job_id).await {
                    Ok(Some(rec)) => {
                        let terminal =
                            matches!(rec.state.as_str(), "completed" | "failed" | "canceled");
                        if terminal {
                            tail.done = true;
                            let (name, payload) = match rec.state.as_str() {
                                "completed" => (
                                    "job.completed",
                                    json!({"job_id": rec.id, "state": "completed", "pages": rec.pages, "duration_s": 0.0}),
                                ),
                                "failed" => (
                                    "job.failed",
                                    json!({"job_id": rec.id, "state": "failed", "error_kind": "failed", "pages": rec.pages}),
                                ),
                                _ => (
                                    "job.canceled",
                                    json!({"job_id": rec.id, "state": "canceled", "pages": rec.pages}),
                                ),
                            };
                            let event = Event::default().event(name).data(payload.to_string());
                            return Some((Ok(event), tail));
                        }
                    }
                    Ok(None) => {
                        return None;
                    }
                    Err(_) => {
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        },
    );
    Ok(Sse::new(stream))
}

/// `GET /metrics` (any authenticated principal).
#[utoipa::path(
    get,
    path = "/metrics",
    responses(
        (status = 200, description = "Prometheus metrics text", content_type = "text/plain"),
        (status = 401, description = "Error", body = ErrorBody)
    )
)]
async fn metrics_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<([(axum::http::HeaderName, &'static str); 1], String)> {
    authenticate(&state, &headers)
        .await
        .map_err(|e| err("metrics", e))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok((
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        state.metrics.render(),
    ))
}

/// `GET /openapi.json` (real router; any authenticated principal).
#[utoipa::path(
    get,
    path = "/openapi.json",
    responses(
        (status = 200, description = "OpenAPI 3.1 document", content_type = "application/json"),
        (status = 401, description = "Error", body = ErrorBody)
    )
)]
async fn openapi_json_auth(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    authenticate(&state, &headers)
        .await
        .map_err(|e| err("openapi", e))?;
    let value: Value = serde_json::from_str(&openapi_pretty_json()).unwrap_or(Value::Null);
    Ok(Json(value))
}

/// Build the production router over explicit [`AppState`].
pub fn router_with_state(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/scrape", post(scrape_sync))
        .route("/v1/scrape/batch", post(scrape_batch_submit))
        .route("/v1/crawl", post(crawl_submit))
        .route("/v1/map", post(map_sync))
        .route("/v1/extract", post(extract_sync))
        .route("/v1/extract/batch", post(extract_batch_submit))
        .route("/v1/jobs", get(job_list))
        .route("/v1/jobs/{id}", get(job_status_get))
        .route("/v1/jobs/{id}/events", get(job_events_stream))
        .route("/v1/jobs/{id}/cancel", post(job_cancel))
        .route("/metrics", get(metrics_handler))
        .route("/openapi.json", get(openapi_json_auth))
        .with_state(state)
}

fn is_loopback_bind(addr: &str) -> bool {
    addr.starts_with("127.0.0.1") || addr.starts_with("localhost") || addr.starts_with("[::1]")
}

/// Number of executor worker loops `serve` spawns.
pub const SERVE_WORKERS: usize = 4;

/// Bind `addr`, serve the real router over the store at `db_path`, run
/// the scheduler lease loop (1s ticks) + executor workers, and shut down
/// gracefully on Ctrl-C (workers/scheduler observe the shutdown notify;
/// in-flight jobs finish their current page before loops exit).
///
/// Implicit-owner mode is enabled only for loopback binds (FR-42:
/// unauthenticated Studio/owner exists only in loopback owner mode) —
/// a non-loopback bind always requires API keys.
pub async fn serve_with_db(addr: &str, db_path: &StdPath) -> std::io::Result<()> {
    let implicit_owner = is_loopback_bind(addr);
    let state = state_for(db_path, implicit_owner)
        .await
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let shutdown = Arc::new(tokio::sync::Notify::new());
    let cfg = Arc::new(WorkerConfig::default());
    let mut handles = Vec::new();
    {
        let jobs = Arc::clone(&state.jobs);
        let cfg = Arc::clone(&cfg);
        let shutdown = Arc::clone(&shutdown);
        let metrics = Arc::clone(&state.metrics);
        handles.push(tokio::spawn(async move {
            loop {
                if tokio::time::timeout(std::time::Duration::ZERO, shutdown.notified())
                    .await
                    .is_ok()
                {
                    break;
                }
                let _ = jobs.tick("serve-scheduler", &cfg, now_unix()).await;
                tokio::select! {
                    _ = shutdown.notified() => break,
                    _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
                }
            }
            let _ = metrics;
        }));
    }
    for i in 0..SERVE_WORKERS {
        let jobs = Arc::clone(&state.jobs);
        let cfg = Arc::clone(&cfg);
        let shutdown = Arc::clone(&shutdown);
        let metrics = Arc::clone(&state.metrics);
        handles.push(tokio::spawn(async move {
            let owner = format!("serve-worker-{i}");
            loop {
                match jobs.run_worker_once(&owner, &cfg, now_unix()).await {
                    Ok(Some(executed)) => match &executed.outcome {
                        nyx_jobs::JobOutcome::Completed { pages_done, .. } => {
                            metrics.completed.fetch_add(1, Ordering::Relaxed);
                            metrics
                                .pages
                                .fetch_add(*pages_done as u64, Ordering::Relaxed);
                        }
                        nyx_jobs::JobOutcome::Failed { .. } => {
                            metrics.failed.fetch_add(1, Ordering::Relaxed);
                        }
                        nyx_jobs::JobOutcome::StaleOrCanceled => {}
                    },
                    Ok(None) => {
                        tokio::select! {
                            _ = shutdown.notified() => break,
                            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
                        }
                    }
                    Err(_) => {
                        tokio::select! {
                            _ = shutdown.notified() => break,
                            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
                        }
                    }
                }
                if tokio::time::timeout(std::time::Duration::ZERO, shutdown.notified())
                    .await
                    .is_ok()
                {
                    break;
                }
            }
        }));
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let served = axum::serve(listener, router_with_state(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await;
    shutdown.notify_waiters();
    for handle in handles {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(10), handle).await;
    }
    served
}
