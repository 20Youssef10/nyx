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
    routing::{delete, get, post},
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
        datasets_list,
        dataset_get,
        dataset_items,
        dataset_export_submit,
        dataset_reprocess_submit,
        job_artifact,
        monitors_create,
        monitors_list,
        monitor_diffs,
        webhooks_create,
        webhooks_list,
        webhooks_delete,
        schedules_create,
        schedules_list,
        schedules_delete,
        principals_list,
        principals_create,
        principals_revoke,
        recall_handler,
        answer_handler,
        screenshot,
        sessions_create,
        sessions_list,
        sessions_act,
        sessions_close,
        sessions_view_ticket,
        sessions_takeover,
        sessions_release,
        sessions_snapshot_bytes,
        vault_secrets_set,
        vault_secrets_list,
        vault_secrets_delete,
        vault_rotate,
        profiles_create,
        profiles_list,
        profiles_grant,
        recipes_list,
        recipes_get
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
        ExtractResult,
        nyx_iface::Dataset,
        nyx_iface::DatasetExportRequest,
        nyx_iface::DatasetExportFormat,
        nyx_iface::ReprocessRequest,
        nyx_iface::Monitor,
        nyx_iface::CreateMonitorRequest,
        nyx_iface::DiffEvent,
        nyx_iface::WebhookRegistration,
        nyx_iface::CreateWebhookRequest,
        nyx_iface::Schedule,
        nyx_iface::CreateScheduleRequest,
        nyx_iface::Principal,
        nyx_iface::CreatedPrincipal,
        nyx_iface::Budget,
        nyx_iface::RecallHit,
        nyx_iface::AnswerRequest,
        nyx_iface::AnswerResult,
        nyx_iface::Citation,
        nyx_iface::LlmUsageSummary,
        nyx_iface::ViewTicketIssue,
        nyx_iface::InputOwnerInfo,
        VaultSecretSetRequest,
        VaultRotateRequest,
        ProfileCreateRequest,
        ProfileGrantRequest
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

use std::path::{Path as StdPath, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse as _;
use nyx_auth::{require_scope, scopes, AuthError, PrincipalService};
use nyx_fetch::{FetchOptions, PrivateHostGrant, RobotsOverride};
use nyx_iface::{
    AnswerRequest, AnswerResult, ExtractRequest, ExtractResult, MapRequest, Principal,
    Provenance as IfaceProvenance,
};
use nyx_jobs::{host_of_url, AnswerError as JobsAnswerError, JobError, JobService, WorkerConfig};
use nyx_store::{
    now_unix, AnyStore, BackendConfig, JobRecord, SqliteStore, StateStore, StoreError,
};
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
    /// State backend (SQLite default; Postgres via backend config).
    pub store: Arc<AnyStore>,
    /// Job lifecycle/executor service.
    pub jobs: Arc<JobService<AnyStore>>,
    /// Principal/budget/audit service.
    pub auth: Arc<PrincipalService<AnyStore>>,
    /// Prometheus counters.
    pub metrics: Arc<Metrics>,
    /// When true, requests without a bearer key act as the implicit
    /// owner principal. Explicit constructor choice (loopback dev /
    /// tests / CLI serve on loopback); never ambient, never settable
    /// per-request. Gated per request (F2-01): loopback bind, loopback
    /// peer address, loopback `Host` header, and no
    /// `Forwarded`/`X-Forwarded-*` headers must all hold. Never front
    /// implicit-owner mode with a reverse proxy — API keys required
    /// behind any proxy.
    pub allow_implicit_owner: bool,
    /// Monitor checking service (serve scheduler drives due checks).
    pub monitors: Arc<nyx_monitors::MonitorService<AnyStore>>,
    /// Base fetch options for sync execution (tests inject loopback
    /// grants here; production serve uses defaults + scoped grants).
    pub fetch_options: FetchOptions,
    /// Browser-session service (Phase 3 Batch 1; `None` = honest 503
    /// on session routes — hosts built without a browser factory).
    pub sessions: Option<Arc<dyn nyx_session::ErasedSessionService>>,
}

/// State construction failure.
#[derive(Debug)]
pub enum StateError {
    /// Store open/init failure.
    Store(StoreError),
    /// Operator LLM configuration invalid at startup (Batch 4).
    Config(String),
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StateError::Store(e) => write!(f, "{e}"),
            StateError::Config(m) => write!(f, "configuration: {m}"),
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
    let store = Arc::new(AnyStore::Sqlite(SqliteStore::connect(db_path).await?));
    build_state(store, allow_implicit_owner, fetch_options).await
}

/// Build state over an explicitly configured backend pair
/// (`NYX_DATABASE_URL` / `NYX_BLOB_BACKEND` via [`BackendConfig`]).
pub async fn state_for_backend(
    config: &BackendConfig,
    allow_implicit_owner: bool,
    fetch_options: FetchOptions,
) -> Result<AppState, StateError> {
    let (store, _blobs) = nyx_store::connect_backend(config).await?;
    build_state(Arc::new(store), allow_implicit_owner, fetch_options).await
}

async fn build_state(
    store: Arc<AnyStore>,
    allow_implicit_owner: bool,
    fetch_options: FetchOptions,
) -> Result<AppState, StateError> {
    store.init_schema().await?;
    let auth = Arc::new(PrincipalService::new(Arc::clone(&store)));
    let mut jobs_svc = JobService::new(Arc::clone(&store), Arc::clone(&auth));
    jobs_svc
        .configure_llm_from_operator_config()
        .map_err(|e| StateError::Config(e.to_string()))?;
    let jobs = Arc::new(jobs_svc);
    let monitors = Arc::new(nyx_monitors::MonitorService::new(Arc::clone(&store)));
    Ok(AppState {
        store,
        jobs,
        monitors,
        auth,
        metrics: Arc::new(Metrics::default()),
        allow_implicit_owner,
        fetch_options,
        sessions: None,
    })
}

impl AppState {
    /// Attach the browser-session service (serve pool owner / stdio
    /// engine-direct hosts). Returns the mutated state for chaining.
    pub fn with_sessions(mut self, sessions: Arc<dyn nyx_session::ErasedSessionService>) -> Self {
        self.sessions = Some(sessions);
        self
    }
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

/// Map a session-service failure onto the shared §8 error model.
fn session_err(op: &str, e: nyx_session::SessionError) -> ApiErrorResponse {
    match &e {
        nyx_session::SessionError::ConfigurationRequired(_)
        | nyx_session::SessionError::NotYetAvailable(_) => err(
            op,
            JobError::ConfigurationRequired(e.detail().message.clone()),
        ),
        nyx_session::SessionError::ScopeMissing(scope) => err(
            op,
            JobError::Auth(nyx_auth::AuthError::ScopeMissing {
                scope: scope.clone(),
            }),
        ),
        nyx_session::SessionError::AuditUnavailable(_) => {
            err(op, JobError::Store(nyx_store::StoreError::Busy))
        }
        nyx_session::SessionError::CapExceeded(_) => err(
            op,
            JobError::Auth(nyx_auth::AuthError::BudgetExceeded {
                budget: "sessions",
                limit: 0,
                used: 0,
            }),
        ),
        nyx_session::SessionError::NotFound => not_found(op, "session"),
        // Batch 5: input-owner conflicts keep their typed code (422
        // `conflict`, owner named in the message) instead of being
        // flattened to invalid_request.
        nyx_session::SessionError::InputOwnerConflict(m)
        | nyx_session::SessionError::InputNotOwner(m) => {
            let mut detail = nyx_iface::ErrorDetail::new("conflict", m, 422);
            detail.op = Some(op.to_string());
            ApiErrorResponse(Box::new((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ErrorBody::new(detail)),
            )))
        }
        nyx_session::SessionError::ViewTicketInvalid => {
            let mut detail = nyx_iface::ErrorDetail::new(
                "view_ticket_invalid",
                "view ticket invalid, expired or already used",
                401,
            );
            detail.op = Some(op.to_string());
            ApiErrorResponse(Box::new((
                StatusCode::UNAUTHORIZED,
                Json(ErrorBody::new(detail)),
            )))
        }
        _ => err(op, JobError::InvalidRequest(e.detail().message.clone())),
    }
}

/// REST `POST /v1/sessions`.
#[utoipa::path(
    post,
    path = "/v1/sessions",
    request_body = nyx_iface::CreateSessionRequest,
    responses(
        (status = 201, description = "Session created", body = nyx_iface::SessionInfo),
        (status = 503, description = "Sessions not configured on this host", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn sessions_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<nyx_iface::CreateSessionRequest>,
) -> ApiResult<(StatusCode, Json<nyx_iface::SessionInfo>)> {
    let principal = authorize(&state, &headers, scopes::SESSION)
        .await
        .map_err(|e| err("session.create", e))?;
    let Some(sessions) = &state.sessions else {
        return Err(err(
            "session.create",
            JobError::ConfigurationRequired(
                "browser sessions are not configured on this host (no session factory)".into(),
            ),
        ));
    };
    let info = sessions
        .create(&principal, &req)
        .await
        .map_err(|e| session_err("session.create", e))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok((StatusCode::CREATED, Json(info)))
}

/// REST `POST /v1/sessions/{id}/actions`.
#[utoipa::path(
    post,
    path = "/v1/sessions/{id}/actions",
    params(("id" = String, Path, description = "Session identifier")),
    request_body = nyx_iface::SessionActRequest,
    responses(
        (status = 200, description = "Action results", body = Value),
        (status = 404, description = "Not found", body = ErrorBody),
        (status = 503, description = "Sessions not configured on this host", body = ErrorBody)
    )
)]
async fn sessions_act(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(mut req): Json<nyx_iface::SessionActRequest>,
) -> ApiResult<Json<Value>> {
    let principal = authorize(&state, &headers, scopes::SESSION)
        .await
        .map_err(|e| err("session.act", e))?;
    let Some(sessions) = &state.sessions else {
        return Err(err(
            "session.act",
            JobError::ConfigurationRequired(
                "browser sessions are not configured on this host (no session factory)".into(),
            ),
        ));
    };
    req.session_id = Some(id);
    let results = sessions
        .act(&principal, &req)
        .await
        .map_err(|e| session_err("session.act", e))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(serde_json::json!({ "results": results })))
}

/// REST `POST /v1/sessions/{id}/close`.
#[utoipa::path(
    post,
    path = "/v1/sessions/{id}/close",
    params(("id" = String, Path, description = "Session identifier")),
    request_body = nyx_iface::CloseSessionRequest,
    responses(
        (status = 200, description = "Session summary", body = nyx_iface::SessionSummary),
        (status = 404, description = "Not found", body = ErrorBody),
        (status = 503, description = "Sessions not configured on this host", body = ErrorBody)
    )
)]
async fn sessions_close(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<nyx_iface::CloseSessionRequest>,
) -> ApiResult<Json<nyx_iface::SessionSummary>> {
    let principal = authorize(&state, &headers, scopes::SESSION)
        .await
        .map_err(|e| err("session.close", e))?;
    let Some(sessions) = &state.sessions else {
        return Err(err(
            "session.close",
            JobError::ConfigurationRequired(
                "browser sessions are not configured on this host (no session factory)".into(),
            ),
        ));
    };
    let summary = sessions
        .close(&principal, &id, &req)
        .await
        .map_err(|e| session_err("session.close", e))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(summary))
}

// ---------------------------------------------------------------------------
// Live view + HITL (Phase 3 Batch 5): ticketed WebSocket (arch §6).
// The ticket endpoint uses the normal authenticated principal; the
// WS socket itself is authorised ONLY by the single-use ticket
// (never a long-lived bearer, never a URL query). Screencast
// capability is checked inside the session service before any
// ticket is minted; sessions=None mirrors the other session routes.
// ---------------------------------------------------------------------------

/// Shared 503 for session routes on hosts without a session service.
fn sessions_unconfigured(op: &str) -> ApiErrorResponse {
    err(
        op,
        JobError::ConfigurationRequired(
            "browser sessions are not configured on this host (no session factory)".into(),
        ),
    )
}

/// REST `GET /v1/sessions` — the caller's live sessions (Studio picker).
#[utoipa::path(
    get,
    path = "/v1/sessions",
    responses(
        (status = 200, description = "Live sessions", body = Vec<nyx_iface::SessionInfo>),
        (status = 503, description = "Sessions not configured on this host", body = ErrorBody)
    )
)]
async fn sessions_list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<nyx_iface::SessionInfo>>> {
    let principal = authorize(&state, &headers, scopes::SESSION)
        .await
        .map_err(|e| err("session.list", e))?;
    let Some(sessions) = &state.sessions else {
        return Err(sessions_unconfigured("session.list"));
    };
    let infos = sessions
        .list_sessions(&principal)
        .await
        .map_err(|e| session_err("session.list", e))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(infos))
}

/// REST `POST /v1/sessions/{id}/view-ticket` — mint a single-use
/// live-view ticket (scope + owner ACL + capability + credentialed
/// policy all enforced in the session service before minting;
/// audited `session.view.ticket_issue`, ids only).
#[utoipa::path(
    post,
    path = "/v1/sessions/{id}/view-ticket",
    params(("id" = String, Path, description = "Session identifier")),
    responses(
        (status = 201, description = "View ticket issued", body = nyx_iface::ViewTicketIssue),
        (status = 404, description = "Not found", body = ErrorBody),
        (status = 503, description = "Live view not available (screencast unsupported or sessions not configured)", body = ErrorBody)
    )
)]
async fn sessions_view_ticket(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<(StatusCode, Json<nyx_iface::ViewTicketIssue>)> {
    let principal = authorize(&state, &headers, scopes::SESSION)
        .await
        .map_err(|e| err("session.view_ticket_issue", e))?;
    let Some(sessions) = &state.sessions else {
        return Err(sessions_unconfigured("session.view_ticket_issue"));
    };
    let issued = sessions
        .issue_view_ticket(&principal, &id)
        .await
        .map_err(|e| session_err("session.view_ticket_issue", e))?;
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("127.0.0.1");
    let ws_scheme = if uri.scheme_str() == Some("https") {
        "wss"
    } else {
        "ws"
    };
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok((
        StatusCode::CREATED,
        Json(nyx_iface::ViewTicketIssue {
            ticket: issued.ticket,
            ws_url: format!("{ws_scheme}://{host}/v1/sessions/{id}/view"),
            expires_at: nyx_auth::rfc3339(issued.expires_at),
        }),
    ))
}

/// REST `POST /v1/sessions/{id}/takeover` — acquire the HITL input
/// lease (audited fail-closed in the session service).
#[utoipa::path(
    post,
    path = "/v1/sessions/{id}/takeover",
    params(("id" = String, Path, description = "Session identifier")),
    responses(
        (status = 200, description = "Input owner after takeover", body = nyx_iface::InputOwnerInfo),
        (status = 404, description = "Not found", body = ErrorBody),
        (status = 422, description = "Input owned by another human or an agent batch is running", body = ErrorBody),
        (status = 503, description = "Sessions not configured on this host", body = ErrorBody)
    )
)]
async fn sessions_takeover(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<Json<nyx_iface::InputOwnerInfo>> {
    let principal = authorize(&state, &headers, scopes::SESSION)
        .await
        .map_err(|e| err("session.hitl.takeover", e))?;
    let Some(sessions) = &state.sessions else {
        return Err(sessions_unconfigured("session.hitl.takeover"));
    };
    let info = sessions
        .takeover_acquire(&principal, &id)
        .await
        .map_err(|e| session_err("session.hitl.takeover", e))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(info))
}

/// REST `POST /v1/sessions/{id}/release` — release the HITL input
/// lease (holder only; audited fail-closed in the session service).
#[utoipa::path(
    post,
    path = "/v1/sessions/{id}/release",
    params(("id" = String, Path, description = "Session identifier")),
    responses(
        (status = 200, description = "Input owner after release", body = nyx_iface::InputOwnerInfo),
        (status = 404, description = "Not found", body = ErrorBody),
        (status = 422, description = "Input owned by another human", body = ErrorBody),
        (status = 503, description = "Sessions not configured on this host", body = ErrorBody)
    )
)]
async fn sessions_release(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<Json<nyx_iface::InputOwnerInfo>> {
    let principal = authorize(&state, &headers, scopes::SESSION)
        .await
        .map_err(|e| err("session.hitl.release", e))?;
    let Some(sessions) = &state.sessions else {
        return Err(sessions_unconfigured("session.hitl.release"));
    };
    let info = sessions
        .takeover_release(&principal, &id)
        .await
        .map_err(|e| session_err("session.hitl.release", e))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(info))
}

/// REST `GET /v1/sessions/{id}/snapshots/{snapshot_id}` — bytes of a
/// session-attributed snapshot (Studio screenshot-poll fallback;
/// foreign snapshots are indistinguishable not-found).
#[utoipa::path(
    get,
    path = "/v1/sessions/{id}/snapshots/{snapshot_id}",
    params(
        ("id" = String, Path, description = "Session identifier"),
        ("snapshot_id" = String, Path, description = "Snapshot identifier")
    ),
    responses(
        (status = 200, description = "Snapshot bytes", content_type = "image/png"),
        (status = 404, description = "Not found", body = ErrorBody),
        (status = 503, description = "Sessions not configured on this host", body = ErrorBody)
    )
)]
async fn sessions_snapshot_bytes(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((id, snapshot_id)): AxumPath<(String, String)>,
) -> ApiResult<axum::response::Response> {
    let principal = authorize(&state, &headers, scopes::SESSION)
        .await
        .map_err(|e| err("session.snapshot", e))?;
    let Some(sessions) = &state.sessions else {
        return Err(sessions_unconfigured("session.snapshot"));
    };
    let bytes = sessions
        .snapshot_bytes(&principal, &id, &snapshot_id)
        .await
        .map_err(|e| session_err("session.snapshot", e))?;
    // Sniff the image kind for Content-Type (JPEG screencast-era
    // screenshots vs PNG): magic bytes only, no parsing.
    let content_type = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        "image/jpeg"
    } else {
        "image/png"
    };
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(([(CONTENT_TYPE, content_type)], bytes).into_response())
}

/// Client→server live-view control message (JSON text). Flat shape
/// validated per `type` in `handle_view_control`.
#[derive(Debug, serde::Deserialize)]
struct ViewClientMessage {
    #[serde(rename = "type")]
    ty: String,
    #[serde(default)]
    frame_id: Option<u64>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    x: Option<f64>,
    #[serde(default)]
    y: Option<f64>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    modifiers: Option<Vec<String>>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
}

fn view_error_json(code: &str, message: &str) -> String {
    serde_json::json!({"type": "error", "code": code, "message": message}).to_string()
}

fn ws_close(code: u16, reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: Utf8Bytes::from(reason),
    }))
}

/// Outcome of one control message: optional text reply to send,
/// whether the socket then closes (protocol violations only —
/// typed service refusals reply and stay open), and which frame id
/// was acked (so the socket loop clears its outstanding marker).
struct ControlReply {
    reply: Option<String>,
    close: bool,
    acked: Option<u64>,
}

fn malformed(message: &str) -> ControlReply {
    ControlReply {
        reply: Some(view_error_json("invalid_request", message)),
        close: true,
        acked: None,
    }
}

async fn handle_view_control(
    sessions: &Arc<dyn nyx_session::ErasedSessionService>,
    principal: &Principal,
    session_id: &str,
    text: &str,
) -> ControlReply {
    let msg: ViewClientMessage = match serde_json::from_str(text) {
        Ok(m) => m,
        Err(_) => return malformed("malformed control message"),
    };
    let no_reply = |reply: String| ControlReply {
        reply: Some(reply),
        close: false,
        acked: None,
    };
    match msg.ty.as_str() {
        "ack" => {
            let Some(frame_id) = msg.frame_id else {
                return malformed("ack requires frame_id");
            };
            match sessions
                .ack_view_frame(principal, session_id, frame_id)
                .await
            {
                Ok(()) => ControlReply {
                    reply: None,
                    close: false,
                    acked: Some(frame_id),
                },
                // Session/stream gone: stop polling (cleanup runs).
                Err(_) => ControlReply {
                    reply: None,
                    close: true,
                    acked: None,
                },
            }
        }
        "input" => {
            let kind = msg.kind.clone().unwrap_or_default();
            // Build the typed action(s): click → coord click; key →
            // press_key; type → one press_key per character (capped;
            // per-char keys are redacted in the ActionLog for humans).
            let mut actions: Vec<nyx_iface::SessionAction> = Vec::new();
            match kind.as_str() {
                "click" => {
                    let (Some(x), Some(y)) = (msg.x, msg.y) else {
                        return malformed("click input requires x and y");
                    };
                    if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
                        return malformed("click coordinates must be finite and non-negative");
                    }
                    actions.push(nyx_iface::SessionAction::Click {
                        target: Some(nyx_iface::Target::Coord { x, y }),
                        selector: None,
                        mode: nyx_iface::ClickMode::Coord,
                    });
                }
                "key" => {
                    let Some(key) = msg.key.clone().filter(|k| !k.is_empty()) else {
                        return malformed("key input requires a non-empty key");
                    };
                    actions.push(nyx_iface::SessionAction::PressKey {
                        key,
                        modifiers: msg.modifiers.clone().unwrap_or_default(),
                    });
                }
                "type" => {
                    let Some(text) = msg.text.clone() else {
                        return malformed("type input requires text");
                    };
                    if text.chars().count() > 200 {
                        return no_reply(view_error_json(
                            "invalid_request",
                            "type input exceeds 200 characters",
                        ));
                    }
                    for ch in text.chars() {
                        actions.push(nyx_iface::SessionAction::PressKey {
                            key: ch.to_string(),
                            modifiers: vec![],
                        });
                    }
                }
                _ => return malformed("unknown input kind"),
            }
            for action in &actions {
                match sessions.human_action(principal, session_id, action).await {
                    Ok(result) => {
                        if result.status != "ok" {
                            return no_reply(
                                serde_json::json!({
                                    "type": "input_result",
                                    "status": result.status,
                                    "kind": kind,
                                })
                                .to_string(),
                            );
                        }
                    }
                    Err(e) => {
                        return no_reply(view_error_json(e.code(), &e.detail().message.clone()));
                    }
                }
            }
            no_reply(
                serde_json::json!({"type": "input_result", "status": "ok", "kind": kind})
                    .to_string(),
            )
        }
        "resize" => {
            if msg.width.is_none() || msg.height.is_none() {
                return malformed("resize requires width and height");
            }
            // Honest no-op refusal: the probed envelope is fixed at
            // 1280x800; no adaptive resize is claimed (Batch 5).
            no_reply(view_error_json(
                "configuration_required",
                "resize is not supported (fixed 1280x800 probe envelope)",
            ))
        }
        "release" => match sessions.takeover_release(principal, session_id).await {
            Ok(info) => {
                no_reply(serde_json::json!({"type": "released", "owner": info.owner}).to_string())
            }
            Err(e) => no_reply(view_error_json(e.code(), &e.detail().message.clone())),
        },
        _ => malformed("unknown control type"),
    }
}

/// One live-view socket session: ticket already consumed by the
/// caller. Server→client: JSON frame header then binary JPEG per
/// frame (one outstanding at a time — drop-to-latest by ack gating).
/// Client→server: JSON control (ack/input/resize/release).
async fn handle_view_socket(
    mut socket: WebSocket,
    sessions: Arc<dyn nyx_session::ErasedSessionService>,
    session_id: String,
    ticket: Option<String>,
) {
    use futures_util::StreamExt as _;
    // Missing/invalid/replayed/expired ticket → generic 4401, no
    // session detail (architecture §6.1). A long-lived API bearer
    // presented as the ticket fails here by construction.
    let Some(ticket) = ticket else {
        let _ = socket.send(ws_close(4401, "unauthorized")).await;
        return;
    };
    let principal = match sessions.consume_view_ticket(&ticket, &session_id).await {
        Ok(p) => p,
        Err(_) => {
            let _ = socket.send(ws_close(4401, "unauthorized")).await;
            return;
        }
    };
    if sessions.start_view(&principal, &session_id).await.is_err() {
        let _ = socket.send(ws_close(1011, "live view unavailable")).await;
        return;
    }
    let mut outstanding: Option<u64> = None;
    let mut ticker = tokio::time::interval(std::time::Duration::from_millis(100));
    'outer: loop {
        tokio::select! {
            msg = socket.next() => {
                match msg {
                    None => break 'outer,
                    Some(Err(_)) => break 'outer,
                    Some(Ok(message)) => match message {
                        Message::Text(text) => {
                            let reply = handle_view_control(&sessions, &principal, &session_id, &text).await;
                            if let Some(fid) = reply.acked {
                                if outstanding == Some(fid) {
                                    outstanding = None;
                                }
                            }
                            if let Some(r) = reply.reply {
                                if socket.send(Message::Text(r.as_str().into())).await.is_err() {
                                    break 'outer;
                                }
                            }
                            if reply.close {
                                let _ = socket.send(ws_close(1008, "invalid control message")).await;
                                break 'outer;
                            }
                        }
                        Message::Binary(_) => {
                            let _ = socket.send(Message::Text(view_error_json("invalid_request", "binary control messages are not accepted").as_str().into())).await;
                            let _ = socket.send(ws_close(1008, "invalid control message")).await;
                            break 'outer;
                        }
                        Message::Close(_) => break 'outer,
                        Message::Ping(_) | Message::Pong(_) => {}
                    },
                }
            }
            _ = ticker.tick(), if outstanding.is_none() => {
                match sessions.next_view_frame(&principal, &session_id).await {
                    Ok(Some(frame)) => {
                        let frame_id = frame.frame_id;
                        let header = serde_json::json!({
                            "type": "frame",
                            "frame_id": frame_id,
                            "width": frame.width,
                            "height": frame.height,
                        }).to_string();
                        if socket.send(Message::Text(header.as_str().into())).await.is_err() {
                            break 'outer;
                        }
                        if socket.send(Message::Binary(frame.jpeg.into())).await.is_err() {
                            break 'outer;
                        }
                        outstanding = Some(frame_id);
                    }
                    Ok(None) => {}
                    // Session gone / driver dead: end the view.
                    Err(_) => break 'outer,
                }
            }
        }
    }
    // Socket close releases both the stream and (when held) the
    // input lease — the socket-bound principal is the holder check.
    let _ = sessions.stop_view(&principal, &session_id).await;
    let _ = sessions.takeover_release(&principal, &session_id).await;
}

/// Extract a view ticket from handshake headers: `Authorization:
/// Bearer <ticket>` preferred; `Sec-WebSocket-Protocol:
/// nyx.view.<ticket>` fallback (browsers cannot set Authorization
/// on the WebSocket constructor). Returns (ticket, offered token).
fn view_ticket_from_headers(headers: &HeaderMap) -> (Option<String>, Option<String>) {
    let bearer = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string);
    let mut subprotocol: Option<(String, String)> = None;
    for value in headers
        .get_all(axum::http::header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
    {
        let Ok(value) = value.to_str() else { continue };
        for token in value.split(',').map(str::trim) {
            if let Some(ticket) = token.strip_prefix("nyx.view.") {
                subprotocol = Some((ticket.to_string(), token.to_string()));
                break;
            }
        }
        if subprotocol.is_some() {
            break;
        }
    }
    match (bearer, subprotocol) {
        (Some(t), _) => (Some(t), None),
        (None, Some((ticket, token))) => (Some(ticket), Some(token)),
        (None, None) => (None, None),
    }
}

/// REST `WS /v1/sessions/{id}/view` — ticketed live-view socket.
/// Not in the OpenAPI document (WebSocket has no OpenAPI shape);
/// the ticket endpoint above is. The ticket is the socket authority:
/// this handler never resolves a long-lived principal, so a bearer
/// API key alone can never open a view (`implicit_owner_peer_gate`
/// still applies undecided requests in implicit-owner mode).
async fn sessions_view_ws(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    ws: WebSocketUpgrade,
) -> axum::response::Response {
    let Some(sessions) = state.sessions.clone() else {
        return sessions_unconfigured("session.view").into_response();
    };
    let (ticket, offered) = view_ticket_from_headers(&headers);
    // Client→server control messages are small; cap them well below
    // the axum default (server→client frames are unaffected).
    let mut upgrade = ws.max_message_size(1 << 20);
    if let Some(token) = offered {
        upgrade = upgrade.protocols([token]);
    }
    upgrade.on_upgrade(move |socket| handle_view_socket(socket, sessions, id, ticket))
}

// ---------------------------------------------------------------------------
// Vault + profiles (Phase 3 Batch 2): owner-only lifecycle over REST.
// Secret values travel only in the set/rotate request bodies on this
// authenticated surface — never in responses, audit rows, or logs
// (ids, origins, and sealed fingerprints only). There are no vault
// MCP tools by design: secrets never traverse MCP.
// ---------------------------------------------------------------------------

/// `POST /v1/vault/secrets` request (owner-only; value in-body only).
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct VaultSecretSetRequest {
    /// Credential alias (reference name).
    pub alias: String,
    /// Key within the record.
    pub key: String,
    /// Secret value (sealed before it touches the store; never echoed).
    pub value: String,
    /// Bound exact origins; at least one required.
    pub origins: Vec<String>,
}

/// `POST /v1/vault/rotate` request (owner-only).
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct VaultRotateRequest {
    /// New vault passphrase (re-wraps the master key; KDF params ratchet).
    pub new_passphrase: String,
}

/// `POST /v1/profiles` request (owner-only).
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct ProfileCreateRequest {
    /// Unique profile name.
    pub name: String,
    /// Credentialed profile (process isolation; never over CDP).
    #[serde(default)]
    pub credentialed: bool,
    /// Experimental IndexedDB label (off by default; unclaimed).
    #[serde(default)]
    pub experimental_indexeddb: bool,
}

/// `POST /v1/profiles/{id}/grant` request (owner-only).
#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
pub struct ProfileGrantRequest {
    /// Principal id to grant mount access.
    pub principal_id: String,
}

fn vault_err(op: &str, e: nyx_vault::VaultError) -> ApiErrorResponse {
    match e {
        nyx_vault::VaultError::Store(s) => err(op, JobError::Store(s)),
        nyx_vault::VaultError::NotFound => not_found(op, "vault secret or profile"),
        nyx_vault::VaultError::PermissionDenied(_) => err(
            op,
            JobError::Auth(nyx_auth::AuthError::ScopeMissing {
                scope: "owner".to_string(),
            }),
        ),
        other if other.code() == "configuration_required" => {
            err(op, JobError::ConfigurationRequired(other.to_string()))
        }
        other if other.code() == "invalid_request" => {
            err(op, JobError::InvalidRequest(other.to_string()))
        }
        other => err(op, JobError::Internal(other.to_string())),
    }
}

/// Per-request vault service: unlocks from `NYX_VAULT_PASSPHRASE`
/// (owner-local host processes only) when present; otherwise the
/// vault stays locked and writes deny typed (`configuration_required`).
async fn vault_for_request(
    state: &AppState,
    op: &str,
) -> Result<Arc<nyx_vault::VaultService<AnyStore>>, ApiErrorResponse> {
    let service = Arc::new(nyx_vault::VaultService::new(Arc::clone(&state.store)));
    if let Ok(passphrase) = std::env::var("NYX_VAULT_PASSPHRASE") {
        service
            .unlock(&passphrase)
            .await
            .map_err(|e| vault_err(op, e))?;
    }
    Ok(service)
}

async fn authorize_vault_owner(
    state: &AppState,
    headers: &HeaderMap,
    op: &str,
) -> ApiResult<Principal> {
    let principal = authorize(state, headers, scopes::ADMIN)
        .await
        .map_err(|e| err(op, e))?;
    if principal.kind != nyx_iface::PrincipalKind::Owner {
        return Err(err(
            op,
            JobError::Auth(nyx_auth::AuthError::ScopeMissing {
                scope: "owner".to_string(),
            }),
        ));
    }
    Ok(principal)
}

/// REST `POST /v1/vault/secrets` (owner-only).
#[utoipa::path(
    post,
    path = "/v1/vault/secrets",
    request_body = VaultSecretSetRequest,
    responses(
        (status = 201, description = "Secret sealed (describe-only response)", body = Value),
        (status = 503, description = "Vault locked or not initialised", body = ErrorBody),
        (status = 403, description = "Owner principal required", body = ErrorBody)
    )
)]
async fn vault_secrets_set(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<VaultSecretSetRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let op = "vault.secret_set";
    let principal = authorize_vault_owner(&state, &headers, op).await?;
    let service = vault_for_request(&state, op).await?;
    let describe = service
        .set_secret(
            &principal,
            &req.alias,
            &req.key,
            &req.value,
            &req.origins,
            now_unix(),
        )
        .await
        .map_err(|e| vault_err(op, e))?;
    state
        .auth
        .audit_best_effort(
            &principal.id,
            op,
            &req.alias,
            "allow",
            &serde_json::json!({
                "alias": req.alias,
                "key": req.key,
                "origins": req.origins,
                "fingerprint": describe.fingerprint,
            })
            .to_string(),
            now_unix(),
        )
        .await;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(&describe).unwrap_or(serde_json::Value::Null)),
    ))
}

/// REST `GET /v1/vault/secrets` (owner-only, describe-only).
#[utoipa::path(
    get,
    path = "/v1/vault/secrets",
    responses(
        (status = 200, description = "Secret references (no values)", body = Value),
        (status = 403, description = "Owner principal required", body = ErrorBody)
    )
)]
async fn vault_secrets_list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let op = "vault.secret_list";
    let principal = authorize_vault_owner(&state, &headers, op).await?;
    let service = vault_for_request(&state, op).await?;
    let secrets = service
        .list_secrets(&principal)
        .await
        .map_err(|e| vault_err(op, e))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(serde_json::json!({ "secrets": secrets })))
}

/// REST `DELETE /v1/vault/secrets/{alias}/{key}` (owner-only).
#[utoipa::path(
    delete,
    path = "/v1/vault/secrets/{alias}/{key}",
    params(
        ("alias" = String, Path, description = "Credential alias"),
        ("key" = String, Path, description = "Key within the record")
    ),
    responses(
        (status = 200, description = "Deletion result", body = Value),
        (status = 403, description = "Owner principal required", body = ErrorBody),
        (status = 503, description = "Vault locked", body = ErrorBody)
    )
)]
async fn vault_secrets_delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((alias, key)): AxumPath<(String, String)>,
) -> ApiResult<Json<Value>> {
    let op = "vault.secret_delete";
    let principal = authorize_vault_owner(&state, &headers, op).await?;
    let service = vault_for_request(&state, op).await?;
    let deleted = service
        .delete_secret(&principal, &alias, &key)
        .await
        .map_err(|e| vault_err(op, e))?;
    state
        .auth
        .audit_best_effort(
            &principal.id,
            op,
            &alias,
            "allow",
            &serde_json::json!({ "alias": alias, "key": key, "deleted": deleted }).to_string(),
            now_unix(),
        )
        .await;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(serde_json::json!({ "deleted": deleted })))
}

/// REST `POST /v1/vault/rotate` (owner-only).
#[utoipa::path(
    post,
    path = "/v1/vault/rotate",
    request_body = VaultRotateRequest,
    responses(
        (status = 200, description = "Passphrase rotated", body = Value),
        (status = 503, description = "Vault locked or not initialised", body = ErrorBody),
        (status = 403, description = "Owner principal required", body = ErrorBody)
    )
)]
async fn vault_rotate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<VaultRotateRequest>,
) -> ApiResult<Json<Value>> {
    let op = "vault.rotate";
    let principal = authorize_vault_owner(&state, &headers, op).await?;
    let service = vault_for_request(&state, op).await?;
    service
        .rotate_passphrase(
            &principal,
            &req.new_passphrase,
            nyx_vault::KdfParams::default(),
            now_unix(),
        )
        .await
        .map_err(|e| vault_err(op, e))?;
    state
        .auth
        .audit_best_effort(
            &principal.id,
            op,
            "vault",
            "allow",
            &serde_json::json!({ "rotated": true }).to_string(),
            now_unix(),
        )
        .await;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(serde_json::json!({ "rotated": true })))
}

/// REST `POST /v1/profiles` (owner-only).
#[utoipa::path(
    post,
    path = "/v1/profiles",
    request_body = ProfileCreateRequest,
    responses(
        (status = 201, description = "Profile created (describe-only)", body = Value),
        (status = 403, description = "Owner principal required", body = ErrorBody)
    )
)]
async fn profiles_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ProfileCreateRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let op = "profile.create";
    let principal = authorize_vault_owner(&state, &headers, op).await?;
    let service = vault_for_request(&state, op).await?;
    let meta = service
        .create_profile(
            &principal,
            &req.name,
            req.credentialed,
            req.experimental_indexeddb,
            now_unix(),
        )
        .await
        .map_err(|e| vault_err(op, e))?;
    state
        .auth
        .audit_best_effort(
            &principal.id,
            op,
            &meta.id,
            "allow",
            &serde_json::json!({
                "profile_id": meta.id,
                "name": req.name,
                "credentialed": req.credentialed,
            })
            .to_string(),
            now_unix(),
        )
        .await;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(&meta).unwrap_or(serde_json::Value::Null)),
    ))
}

/// REST `GET /v1/profiles` (owner-only, describe-only).
#[utoipa::path(
    get,
    path = "/v1/profiles",
    responses(
        (status = 200, description = "Profile metadata list", body = Value),
        (status = 403, description = "Owner principal required", body = ErrorBody)
    )
)]
async fn profiles_list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let op = "profile.list";
    let principal = authorize_vault_owner(&state, &headers, op).await?;
    let service = vault_for_request(&state, op).await?;
    let profiles = service
        .list_profiles(&principal)
        .await
        .map_err(|e| vault_err(op, e))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(serde_json::json!({ "profiles": profiles })))
}

/// REST `POST /v1/profiles/{id}/grant` (owner-only).
#[utoipa::path(
    post,
    path = "/v1/profiles/{id}/grant",
    params(("id" = String, Path, description = "Profile id")),
    request_body = ProfileGrantRequest,
    responses(
        (status = 200, description = "Grant recorded", body = Value),
        (status = 403, description = "Owner principal required", body = ErrorBody),
        (status = 404, description = "Profile not found", body = ErrorBody)
    )
)]
async fn profiles_grant(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ProfileGrantRequest>,
) -> ApiResult<Json<Value>> {
    let op = "profile.grant";
    let principal = authorize_vault_owner(&state, &headers, op).await?;
    let service = vault_for_request(&state, op).await?;
    service
        .grant_profile(&principal, &id, &req.principal_id)
        .await
        .map_err(|e| vault_err(op, e))?;
    state
        .auth
        .audit_best_effort(
            &principal.id,
            op,
            &id,
            "allow",
            &serde_json::json!({ "profile_id": id, "principal_id": req.principal_id }).to_string(),
            now_unix(),
        )
        .await;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(
        serde_json::json!({ "granted": true, "profile_id": id }),
    ))
}

/// REST `GET /v1/recipes` (scope `extract`): stored recipe
/// versions, describe-only (id/version/hash — no artefact bodies
/// in the list). Recipes are data, never code; there is no
/// import route in v1 (F-1 gate).
#[utoipa::path(
    get,
    path = "/v1/recipes",
    responses(
        (status = 200, description = "Stored recipe versions", body = Value),
        (status = 403, description = "Missing extract scope", body = ErrorBody)
    )
)]
async fn recipes_list(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let op = "recipe.list";
    let _principal = authorize(&state, &headers, scopes::EXTRACT)
        .await
        .map_err(|e| err(op, e))?;
    let rows = state
        .store
        .list_recipe_versions()
        .await
        .map_err(|e| err(op, JobError::Store(e)))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(serde_json::json!({
        "recipes": rows.iter().map(|r| serde_json::json!({
            "id": r.id,
            "version": r.version,
            "recipe_hash": r.recipe_hash,
            "created_at": r.created_at,
        })).collect::<Vec<_>>(),
    })))
}

/// REST `GET /v1/recipes/{id}` (scope `extract`): the latest
/// stored artefact for a recipe, fully re-validated on read
/// (allowlist + hash pin) — a tampered/off-allowlist row is a
/// typed rejection, never recipe output.
#[utoipa::path(
    get,
    path = "/v1/recipes/{id}",
    params(("id" = String, Path, description = "Recipe id")),
    responses(
        (status = 200, description = "Validated recipe artefact", body = Value),
        (status = 403, description = "Missing extract scope", body = ErrorBody),
        (status = 404, description = "Recipe not found", body = ErrorBody),
        (status = 400, description = "Stored recipe failed validation", body = ErrorBody)
    )
)]
async fn recipes_get(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<Json<Value>> {
    let op = "recipe.get";
    let _principal = authorize(&state, &headers, scopes::EXTRACT)
        .await
        .map_err(|e| err(op, e))?;
    let row = state
        .store
        .latest_recipe_version(&id)
        .await
        .map_err(|e| err(op, JobError::Store(e)))?;
    let Some(row) = row else {
        return Err(not_found(op, "recipe"));
    };
    let recipe = nyx_extract::parse_recipe_json(&row.artefact_json)
        .map_err(|m| err(op, JobError::InvalidRequest(m)))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(serde_json::json!({
        "recipe": serde_json::to_value(&recipe).unwrap_or_default(),
    })))
}

fn not_found(op: &str, what: &str) -> ApiErrorResponse {
    let mut detail = nyx_iface::ErrorDetail::new("not_found", &format!("{what} not found"), 404);
    detail.op = Some(op.to_string());
    ApiErrorResponse(Box::new((
        StatusCode::NOT_FOUND,
        Json(ErrorBody::new(detail)),
    )))
}

/// True when any `Forwarded` / `X-Forwarded-*` header is present:
/// the request arrived via a proxy, so peer/Host evidence is not
/// trustworthy for implicit-owner authentication (F2-01).
fn forwarded_present(headers: &HeaderMap) -> bool {
    headers.keys().any(|k| {
        let n = k.as_str();
        n.eq_ignore_ascii_case("forwarded") || n.to_ascii_lowercase().starts_with("x-forwarded-")
    })
}

/// Loopback host check for `Host` headers and bind addresses:
/// `127.0.0.0/8`, `[::1]`, or `localhost`, any port.
fn is_loopback_host(host: &str) -> bool {
    let h = host.trim();
    let bare = if let Some(rest) = h.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else if let Some((name, port)) = h.rsplit_once(':') {
        if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            name
        } else {
            h
        }
    } else {
        h
    };
    if bare.eq_ignore_ascii_case("localhost") {
        return true;
    }
    bare.parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

fn host_header_loopback(headers: &HeaderMap) -> bool {
    headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(is_loopback_host)
        .unwrap_or(false)
}

async fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
    target: &str,
) -> Result<Principal, JobError> {
    // A present-but-non-UTF8 Authorization header is an explicit,
    // invalid credential attempt: reject it here rather than
    // falling through to implicit owner (delta residual, Low).
    if let Some(raw_header) = headers.get(axum::http::header::AUTHORIZATION) {
        let Some(value) = raw_header.to_str().ok() else {
            return Err(JobError::Auth(AuthError::InvalidCredentials));
        };
        let principal = state
            .auth
            .authenticate(value, now_unix())
            .await
            .map_err(JobError::from)?;
        state
            .auth
            .audit_best_effort(
                &principal.id,
                "authn.success",
                target,
                "allow",
                "{\"via\":\"bearer\"}",
                now_unix(),
            )
            .await;
        return Ok(principal);
    }
    // Implicit owner (loopback dev mode) only for genuinely local,
    // unproxied requests: no Forwarded/X-Forwarded-* headers and a
    // loopback Host header (F2-01; the peer-address half of the gate
    // is `implicit_owner_peer_gate`). Bearer-auth mode is unaffected:
    // presenting a key behind a proxy is the documented pattern.
    if state.allow_implicit_owner && !forwarded_present(headers) && host_header_loopback(headers) {
        let principal = state
            .auth
            .bootstrap_owner(now_unix())
            .await
            .map_err(JobError::from)?;
        state
            .auth
            .audit_best_effort(
                &principal.id,
                "authn.success",
                target,
                "allow",
                "{\"via\":\"implicit_owner\"}",
                now_unix(),
            )
            .await;
        return Ok(principal);
    }
    Err(JobError::Auth(AuthError::InvalidCredentials))
}

async fn authorize(
    state: &AppState,
    headers: &HeaderMap,
    scope: &str,
) -> Result<Principal, JobError> {
    let principal = authenticate(state, headers, scope).await?;
    if let Err(e) = require_scope(&principal, scope) {
        // Scope denies are audited (F2-04): principal + required scope.
        state
            .auth
            .audit_best_effort(
                &principal.id,
                "authz.scope_deny",
                scope,
                "deny",
                &serde_json::json!({"scope": scope}).to_string(),
                now_unix(),
            )
            .await;
        return Err(JobError::from(e));
    }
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
    // Atomic reservation (R2): the hold lands before execution, so
    // concurrent sync requests contend on it instead of all passing
    // a check-then-record pre-check. Reconciled to actuals below.
    let sync_reserved = nyx_auth::budget_is_capped(&principal);
    state
        .auth
        .try_reserve_budget(&principal, 1, 1, now_unix())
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
        creator_principal_id: Some(principal.id.clone()),
    };
    let mut result = match nyx_jobs::execute_scrape(&*state.store, &req.url, &exec_opts).await {
        Ok(result) => result,
        Err(e) => {
            // Failure path: the attempt incurred its 1 page/1 request;
            // a capped hold simply stands (already counted), an
            // uncapped principal records the actuals directly.
            if !sync_reserved {
                if let Err(record_err) = state
                    .auth
                    .record_usage(&principal.id, 1, 1, now_unix())
                    .await
                {
                    eprintln!(
                        "error: nyx-server: scrape failure usage record failed for {}: {record_err}",
                        principal.id
                    );
                }
            }
            return Err(err("scrape", e));
        }
    };
    if !req.formats.contains(&nyx_iface::OutputFormat::Markdown) {
        result.markdown = None;
    }
    if !req.formats.contains(&nyx_iface::OutputFormat::Links) {
        result.links = None;
    }
    // Reconcile the reservation to actuals (1 page; requests as
    // reported by the fetch layer, redirects included).
    let (delta_pages, delta_requests) = if sync_reserved {
        (0, result.usage.requests as i64 - 1)
    } else {
        (1, result.usage.requests as i64)
    };
    if let Err(record_err) = state
        .auth
        .record_usage(&principal.id, delta_pages, delta_requests, now_unix())
        .await
    {
        eprintln!(
            "error: nyx-server: scrape usage record failed for {}: {record_err}",
            principal.id
        );
    }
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
    // Atomic reservation (R2), as on the scrape path.
    let sync_reserved = nyx_auth::budget_is_capped(&principal);
    state
        .auth
        .try_reserve_budget(&principal, 1, 1, now_unix())
        .await
        .map_err(|e| err("map", JobError::from(e)))?;
    let opts = nyx_jobs::MapExecutionOptions {
        fetch,
        ..nyx_jobs::MapExecutionOptions::default()
    };
    // Irreducible remainder: MapResult carries no fetch-usage
    // counters, so redirect/robots requests beyond the first stay
    // uncounted on this path (pages are exact: one seed page).
    let result = match nyx_jobs::execute_map(&req.url, &req, &opts).await {
        Ok(result) => result,
        Err(e) => {
            if !sync_reserved {
                if let Err(record_err) = state
                    .auth
                    .record_usage(&principal.id, 1, 1, now_unix())
                    .await
                {
                    eprintln!(
                        "error: nyx-server: map failure usage record failed for {}: {record_err}",
                        principal.id
                    );
                }
            }
            return Err(err("map", e));
        }
    };
    let (delta_pages, delta_requests) = if sync_reserved { (0, 0) } else { (1, 1) };
    if let Err(record_err) = state
        .auth
        .record_usage(&principal.id, delta_pages, delta_requests, now_unix())
        .await
    {
        eprintln!(
            "error: nyx-server: map usage record failed for {}: {record_err}",
            principal.id
        );
    }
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
    // Atomic reservation (R2), as on the scrape path. The reserved
    // unit is 1 page/1 request (the historical sync accounting);
    // html-only extracts reconcile to the same recorded unit below,
    // so the reservation needs no fetch to be exact.
    let sync_reserved = nyx_auth::budget_is_capped(&principal);
    state
        .auth
        .try_reserve_budget(&principal, 1, 1, now_unix())
        .await
        .map_err(|e| err("extract", JobError::from(e)))?;
    let started = std::time::Instant::now();
    let (html, final_url, fetched) = if let Some(html) = &req.html {
        (html.clone(), String::new(), false)
    } else if let Some(url) = &req.url {
        let fetch = match build_fetch_options(&state, &principal, url, true, None).await {
            Ok(fetch) => fetch,
            Err(e) => {
                // Pre-execution failure (grant audit): release.
                if sync_reserved {
                    if let Err(record_err) = state
                        .auth
                        .record_usage(&principal.id, -1, -1, now_unix())
                        .await
                    {
                        eprintln!(
                            "error: nyx-server: extract reservation release failed for {}: {record_err}",
                            principal.id
                        );
                    }
                }
                return Err(err("extract", e));
            }
        };
        let cache = nyx_fetch::RobotsCache::new();
        let outcome = match nyx_fetch::fetch_url_with_cache(url, &fetch, &cache).await {
            Ok(outcome) => outcome,
            Err(e) => {
                // The fetch was attempted: a capped hold stands as
                // the counted actual; uncapped records it directly.
                if !sync_reserved {
                    if let Err(record_err) = state
                        .auth
                        .record_usage(&principal.id, 1, 1, now_unix())
                        .await
                    {
                        eprintln!(
                            "error: nyx-server: extract failure usage record failed for {}: {record_err}",
                            principal.id
                        );
                    }
                }
                return Err(err("extract", JobError::from(e)));
            }
        };
        (
            String::from_utf8_lossy(&outcome.body).into_owned(),
            outcome.final_url.clone(),
            true,
        )
    } else {
        // Malformed request: nothing executed, release the hold.
        if sync_reserved {
            if let Err(record_err) = state
                .auth
                .record_usage(&principal.id, -1, -1, now_unix())
                .await
            {
                eprintln!(
                    "error: nyx-server: extract reservation release failed for {}: {record_err}",
                    principal.id
                );
            }
        }
        return Err(err(
            "extract",
            JobError::InvalidRequest("extract requires either url or html".into()),
        ));
    };
    // `llm:` rung (Batch 4): opt-in per request, gated + billed
    // in the jobs service; deterministic strategies stay sync.
    let outcome = if req.strategy.starts_with("llm:") {
        match state
            .jobs
            .extract_record_llm(&principal, &html, &req.schema, now_unix())
            .await
        {
            Ok(done) => done.outcome,
            Err(e) => {
                return Err(match e {
                    JobsAnswerError::NotFound(message) => ApiErrorResponse(Box::new((
                        StatusCode::NOT_FOUND,
                        Json(nyx_iface::ErrorBody {
                            error: nyx_iface::ErrorDetail {
                                code: "not_found".to_string(),
                                message,
                                hint: None,
                                op: Some("extract".to_string()),
                                request_id: None,
                                retryable: false,
                                status: 404,
                            },
                        }),
                    ))),
                    other => err("extract", other.to_job_error()),
                })
            }
        }
    } else {
        nyx_extract::extract_record(&html, Some(&final_url), &req.schema, &req.strategy)
    };
    let records = outcome
        .records
        .into_iter()
        .map(|rec| ExtractResultData {
            data: rec.data,
            provenance: IfaceProvenance {
                strategy: rec.provenance.strategy,
                selector: rec.provenance.selector,
                confidence: rec.provenance.confidence,
                recipe_hash: rec.provenance.recipe_hash,
                model: rec.provenance.model,
            },
            validation: rec.validation,
        })
        .collect();
    let (delta_pages, delta_requests) = if sync_reserved { (0, 0) } else { (1, 1) };
    if let Err(record_err) = state
        .auth
        .record_usage(&principal.id, delta_pages, delta_requests, now_unix())
        .await
    {
        eprintln!(
            "error: nyx-server: extract usage record failed for {}: {record_err}",
            principal.id
        );
    }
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
        store: Arc<AnyStore>,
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
    authenticate(&state, &headers, "/metrics")
        .await
        .map_err(|e| err("metrics", e))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok((
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        format!(
            "{}# HELP nyx_audit_dropped_total DB audit appends that failed in this process (R4)\n# TYPE nyx_audit_dropped_total counter\nnyx_audit_dropped_total {}\n",
            state.metrics.render(),
            state.auth.audit_failure_count()
        ),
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
    authenticate(&state, &headers, "/openapi.json")
        .await
        .map_err(|e| err("openapi", e))?;
    let value: Value = serde_json::from_str(&openapi_pretty_json()).unwrap_or(Value::Null);
    Ok(Json(value))
}

// ---------------------------------------------------------------------------
// Batch 3 platform endpoints: datasets, export/artifact, monitors,
// webhooks, reprocess (FR-28..33, FR-46; api-spec §3.5).
// ---------------------------------------------------------------------------

fn rand_hex_id(prefix: &str) -> String {
    let mut buf = [0u8; 8];
    rand::fill(&mut buf);
    let mut out = format!("{prefix}_");
    for b in buf.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn dataset_iface(rec: &nyx_store::DatasetRecord) -> nyx_iface::Dataset {
    nyx_iface::Dataset {
        id: rec.id.clone(),
        name: rec.name.clone(),
        item_count: rec.item_count.max(0) as u64,
        created_at: nyx_auth::rfc3339(rec.created_at),
        updated_at: nyx_auth::rfc3339(rec.updated_at),
    }
}

async fn resolve_dataset(
    state: &AppState,
    id_or_name: &str,
    op: &str,
) -> ApiResult<nyx_store::DatasetRecord> {
    if let Some(rec) = state
        .store
        .get_dataset_by_name(id_or_name)
        .await
        .map_err(|e| err(op, JobError::from(e)))?
    {
        return Ok(rec);
    }
    if let Some(rec) = state
        .store
        .get_dataset_by_id(id_or_name)
        .await
        .map_err(|e| err(op, JobError::from(e)))?
    {
        return Ok(rec);
    }
    Err(not_found(op, "dataset"))
}

/// `GET /v1/datasets` (scope `dataset`).
#[utoipa::path(
    get,
    path = "/v1/datasets",
    responses(
        (status = 200, description = "Dataset list"),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn datasets_list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    authorize(&state, &headers, scopes::DATASET)
        .await
        .map_err(|e| err("dataset.list", e))?;
    let rows = state
        .store
        .list_datasets()
        .await
        .map_err(|e| err("dataset.list", JobError::from(e)))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(json!(rows
        .iter()
        .map(dataset_iface)
        .collect::<Vec<_>>())))
}

/// `GET /v1/datasets/{id}` (scope `dataset`; id or name resolves).
#[utoipa::path(
    get,
    path = "/v1/datasets/{id}",
    params(("id" = String, Path, description = "Dataset id or name")),
    responses(
        (status = 200, description = "Dataset", body = nyx_iface::Dataset),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 404, description = "Error", body = ErrorBody)
    )
)]
async fn dataset_get(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<Json<nyx_iface::Dataset>> {
    authorize(&state, &headers, scopes::DATASET)
        .await
        .map_err(|e| err("dataset.get", e))?;
    let rec = resolve_dataset(&state, &id, "dataset.get").await?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(dataset_iface(&rec)))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ItemsQuery {
    cursor: Option<String>,
    limit: Option<usize>,
}

fn encode_items_cursor(created_at: i64, seq: i64, url_key: &str) -> String {
    format!("{created_at}:{seq}:{url_key}")
}

fn decode_items_cursor(s: &str) -> Option<(i64, i64, String)> {
    let mut parts = s.splitn(3, ':');
    let created: i64 = parts.next()?.parse().ok()?;
    let seq: i64 = parts.next()?.parse().ok()?;
    let url = parts.next()?.to_string();
    if url.is_empty() {
        return None;
    }
    Some((created, seq, url))
}

/// `GET /v1/datasets/{id}/items` (scope `dataset`): NDJSON page, one
/// item per line `{url, snapshot_id, payload?, seq}`; `X-Next-Cursor`
/// header carries the opaque cursor when more remain.
#[utoipa::path(
    get,
    path = "/v1/datasets/{id}/items",
    params(
        ("id" = String, Path, description = "Dataset id or name"),
        ("cursor" = Option<String>, Query, description = "Opaque cursor (X-Next-Cursor)"),
        ("limit" = Option<usize>, Query, description = "Page size (default 100, max 500)")
    ),
    responses(
        (status = 200, description = "NDJSON item page", content_type = "application/x-ndjson"),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 404, description = "Error", body = ErrorBody)
    )
)]
async fn dataset_items(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<ItemsQuery>,
) -> ApiResult<axum::response::Response> {
    let principal = authorize(&state, &headers, scopes::DATASET)
        .await
        .map_err(|e| err("dataset.items", e))?;
    let rec = resolve_dataset(&state, &id, "dataset.items").await?;
    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    let after = match &q.cursor {
        Some(c) => Some(decode_items_cursor(c).ok_or_else(|| {
            err(
                "dataset.items",
                JobError::InvalidRequest("malformed cursor".into()),
            )
        })?),
        None => None,
    };
    let scope = nyx_jobs::recall_scope(&principal);
    let mut rows = state
        .store
        .list_dataset_items_page_scoped(scope.as_deref(), &rec.name, after, limit + 1)
        .await
        .map_err(|e| err("dataset.items", JobError::from(e)))?;
    let next_cursor = if rows.len() > limit {
        rows.truncate(limit);
        rows.last()
            .map(|r| encode_items_cursor(r.created_at, r.seq, &r.url_key))
    } else {
        None
    };
    let mut body = String::new();
    for item in &rows {
        let payload_value: Value = item
            .payload
            .as_deref()
            .and_then(|p| serde_json::from_str(p).ok())
            .unwrap_or(Value::Null);
        body.push_str(
            &json!({
                "url": item.url_key,
                "snapshot_id": item.snapshot_id,
                "payload": payload_value,
                "seq": item.seq,
            })
            .to_string(),
        );
        body.push('\n');
    }
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    let mut response = axum::response::Response::new(axum::body::Body::from(body));
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/x-ndjson"),
    );
    if let Some(cursor) = next_cursor {
        if let Ok(value) = axum::http::HeaderValue::from_str(&cursor) {
            response.headers_mut().insert("x-next-cursor", value);
        }
    }
    Ok(response)
}

async fn submit_job_scoped(
    state: &AppState,
    headers: &HeaderMap,
    op_name: &str,
    op: &str,
    spec: Value,
    scope: &str,
) -> Result<JobStatus, JobError> {
    let principal = authorize(state, headers, scope).await?;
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

/// `POST /v1/datasets/{id}/export` (scope `dataset:export`; job submit
/// additionally requires the `job` base scope, enforced by JobService).
#[utoipa::path(
    post,
    path = "/v1/datasets/{id}/export",
    params(("id" = String, Path, description = "Dataset id or name")),
    request_body = nyx_iface::DatasetExportRequest,
    responses(
        (status = 202, description = "Export accepted", body = CrawlStarted),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 404, description = "Error", body = ErrorBody),
        (status = 429, description = "Error", body = ErrorBody)
    )
)]
async fn dataset_export_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<nyx_iface::DatasetExportRequest>,
) -> ApiResult<(StatusCode, Json<CrawlStarted>)> {
    // Authorise before resolving (existence-oracle avoidance, as in
    // dataset_reprocess_submit).
    authorize(&state, &headers, scopes::DATASET_EXPORT)
        .await
        .map_err(|e| err("dataset.export", e))?;
    let rec = resolve_dataset(&state, &id, "dataset.export").await?;
    let format = match req.format {
        nyx_iface::DatasetExportFormat::Jsonl => "jsonl",
        nyx_iface::DatasetExportFormat::Csv => "csv",
        nyx_iface::DatasetExportFormat::Parquet => "parquet",
    };
    let spec = json!({"dataset": rec.name, "format": format});
    let job = submit_job_scoped(
        &state,
        &headers,
        "dataset.export",
        "dataset.export",
        spec,
        scopes::DATASET_EXPORT,
    )
    .await
    .map_err(|e| err("dataset.export", e))?;
    Ok((StatusCode::ACCEPTED, Json(CrawlStarted { job })))
}

/// `POST /v1/datasets/{id}/reprocess` (scope `dataset:reprocess`).
#[utoipa::path(
    post,
    path = "/v1/datasets/{id}/reprocess",
    params(("id" = String, Path, description = "Dataset id or name")),
    request_body = nyx_iface::ReprocessRequest,
    responses(
        (status = 202, description = "Reprocess accepted", body = CrawlStarted),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 404, description = "Error", body = ErrorBody),
        (status = 429, description = "Error", body = ErrorBody)
    )
)]
async fn dataset_reprocess_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<nyx_iface::ReprocessRequest>,
) -> ApiResult<(StatusCode, Json<CrawlStarted>)> {
    // Authorise before resolving the dataset: resolving first would
    // leak existence (404 vs 401) to unauthenticated callers.
    authorize(&state, &headers, scopes::DATASET_REPROCESS)
        .await
        .map_err(|e| err("dataset.reprocess", e))?;
    let rec = resolve_dataset(&state, &id, "dataset.reprocess").await?;
    let mut spec = json!({
        "dataset": rec.name,
        "strategy": req.strategy,
    });
    if let Some(schema) = &req.schema {
        spec["schema"] = schema.clone();
    }
    if let Some(recipe_id) = &req.recipe_id {
        spec["recipe_id"] = json!(recipe_id);
    }
    if let Some(pipeline_version) = &req.pipeline_version {
        spec["pipeline_version"] = json!(pipeline_version);
    }
    let job = submit_job_scoped(
        &state,
        &headers,
        "dataset.reprocess",
        "dataset.reprocess",
        spec,
        scopes::DATASET_REPROCESS,
    )
    .await
    .map_err(|e| err("dataset.reprocess", e))?;
    Ok((StatusCode::ACCEPTED, Json(CrawlStarted { job })))
}

/// `GET /v1/jobs/{id}/artifact` (scope `dataset:export`): download the
/// artefact of a **completed export job** (route added Batch 3,
/// documented in api-spec §3.5). Non-export jobs → 404; export jobs not
/// yet completed → 409 `conflict`.
#[utoipa::path(
    get,
    path = "/v1/jobs/{id}/artifact",
    params(("id" = String, Path, description = "Export job identifier")),
    responses(
        (status = 200, description = "Export artefact bytes", content_type = "application/octet-stream"),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 404, description = "Error", body = ErrorBody),
        (status = 409, description = "Error", body = ErrorBody)
    )
)]
async fn job_artifact(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<axum::response::Response> {
    let principal = authorize(&state, &headers, scopes::DATASET_EXPORT)
        .await
        .map_err(|e| err("job.artifact", e))?;
    let rec = state
        .store
        .get_job(&id)
        .await
        .map_err(|e| err("job.artifact", JobError::from(e)))?
        .ok_or_else(|| not_found("job.artifact", "job"))?;
    if rec.op != "dataset.export" {
        return Err(not_found("job.artifact", "export artefact"));
    }
    // Corpus rule: only the submitting principal (or owner) may
    // download the artefact; others get the same 404 as a missing
    // artefact (no existence leak — §5 closeout).
    if principal.kind != nyx_iface::PrincipalKind::Owner
        && rec.submitted_by.as_deref() != Some(principal.id.as_str())
    {
        return Err(not_found("job.artifact", "export artefact"));
    }
    if rec.state != "completed" {
        let mut detail = nyx_iface::ErrorDetail::new(
            "conflict",
            &format!("job {id} is {}, not completed", rec.state),
            409,
        );
        detail.op = Some("job.artifact".to_string());
        return Err(ApiErrorResponse(Box::new((
            StatusCode::CONFLICT,
            Json(ErrorBody::new(detail)),
        ))));
    }
    let events = state
        .store
        .list_job_events(&id, 0, 100)
        .await
        .map_err(|e| err("job.artifact", JobError::from(e)))?;
    let export_event = events
        .iter()
        .rev()
        .find(|e| e.kind == "export")
        .ok_or_else(|| not_found("job.artifact", "export artefact"))?;
    let payload: Value = serde_json::from_str(&export_event.payload).unwrap_or(Value::Null);
    let snapshot_id = payload["artifact_snapshot_id"]
        .as_str()
        .ok_or_else(|| not_found("job.artifact", "export artefact"))?
        .to_string();
    let format = payload["format"].as_str().unwrap_or("jsonl").to_string();
    let bytes = state
        .store
        .get_snapshot_body(&snapshot_id)
        .await
        .map_err(|e| err("job.artifact", JobError::from(e)))?
        .ok_or_else(|| not_found("job.artifact", "export artefact"))?;
    let content_type = state
        .store
        .get_snapshot(&snapshot_id)
        .await
        .ok()
        .flatten()
        .and_then(|s| s.content_type)
        .unwrap_or_else(|| "application/octet-stream".to_string());
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    let mut response = axum::response::Response::new(axum::body::Body::from(bytes));
    let headers_mut = response.headers_mut();
    headers_mut.insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_str(&content_type)
            .unwrap_or_else(|_| axum::http::HeaderValue::from_static("application/octet-stream")),
    );
    let disposition = format!("attachment; filename=\"nyx-export-{id}.{format}\"");
    if let Ok(value) = axum::http::HeaderValue::from_str(&disposition) {
        headers_mut.insert(axum::http::header::CONTENT_DISPOSITION, value);
    }
    Ok(response)
}

fn schedule_iface(rec: &nyx_store::ScheduleRecord) -> nyx_iface::Schedule {
    nyx_iface::Schedule {
        id: rec.id.clone(),
        op: rec.op.clone(),
        spec: serde_json::from_str(&rec.spec).unwrap_or(Value::Null),
        cron: rec.cron_expr.clone().unwrap_or_default(),
        dataset: rec.dataset.clone(),
        enabled: rec.enabled,
        next_due: Some(nyx_auth::rfc3339(rec.next_due)),
        created_at: nyx_auth::rfc3339(rec.created_at),
    }
}

fn monitor_iface(rec: &nyx_store::MonitorRecord) -> nyx_iface::Monitor {
    nyx_iface::Monitor {
        id: rec.id.clone(),
        targets: rec.targets.clone(),
        threshold: rec.threshold,
        webhook_id: rec.webhook_id.clone(),
        enabled: rec.enabled,
        created_at: nyx_auth::rfc3339(rec.created_at),
    }
}

fn diff_iface(rec: &nyx_store::DiffRecord) -> nyx_iface::DiffEvent {
    nyx_iface::DiffEvent {
        id: rec.id.clone(),
        monitor_id: rec.monitor_id.clone(),
        url: rec.url.clone(),
        snapshot_before: rec.snapshot_before.clone(),
        snapshot_after: rec.snapshot_after.clone(),
        simhash_distance: rec.simhash_distance,
        created_at: nyx_auth::rfc3339(rec.created_at),
    }
}

/// `POST /v1/monitors` (scope `monitor`).
#[utoipa::path(
    post,
    path = "/v1/monitors",
    request_body = nyx_iface::CreateMonitorRequest,
    responses(
        (status = 201, description = "Monitor created", body = nyx_iface::Monitor),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn monitors_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<nyx_iface::CreateMonitorRequest>,
) -> ApiResult<(StatusCode, Json<nyx_iface::Monitor>)> {
    let principal = authorize(&state, &headers, scopes::MONITOR)
        .await
        .map_err(|e| err("monitor.create", e))?;
    if req.targets.is_empty() {
        return Err(err(
            "monitor.create",
            JobError::InvalidRequest("monitor requires at least one target".into()),
        ));
    }
    if let Some(wh) = &req.webhook_id {
        let exists = state
            .store
            .list_webhooks()
            .await
            .map_err(|e| err("monitor.create", JobError::from(e)))?
            .iter()
            .any(|w| &w.id == wh);
        if !exists {
            return Err(err(
                "monitor.create",
                JobError::InvalidRequest(format!("webhook {wh} not found")),
            ));
        }
    }
    let rec = nyx_store::MonitorRecord {
        id: rand_hex_id("mon"),
        targets: req.targets.clone(),
        threshold: req.threshold,
        webhook_id: req.webhook_id.clone(),
        enabled: true,
        created_at: now_unix(),
        check_interval_secs: 3600,
        last_checked_at: None,
        last_error: None,
    };
    state
        .store
        .create_monitor(&rec)
        .await
        .map_err(|e| err("monitor.create", JobError::from(e)))?;
    state
        .auth
        .audit(
            &principal.id,
            "monitor.create",
            &rec.id,
            "allow",
            "{}",
            now_unix(),
        )
        .await
        .map_err(|e| err("monitor.create", JobError::from(e)))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok((StatusCode::CREATED, Json(monitor_iface(&rec))))
}

/// `GET /v1/monitors` (scope `monitor`).
#[utoipa::path(
    get,
    path = "/v1/monitors",
    responses(
        (status = 200, description = "Monitor list"),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn monitors_list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    authorize(&state, &headers, scopes::MONITOR)
        .await
        .map_err(|e| err("monitor.list", e))?;
    let rows = state
        .store
        .list_monitors()
        .await
        .map_err(|e| err("monitor.list", JobError::from(e)))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(json!(rows
        .iter()
        .map(monitor_iface)
        .collect::<Vec<_>>())))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct DiffsQuery {
    cursor: Option<String>,
    limit: Option<usize>,
}

/// `GET /v1/monitors/{id}/diffs` (scope `monitor`; keyset cursor).
#[utoipa::path(
    get,
    path = "/v1/monitors/{id}/diffs",
    params(
        ("id" = String, Path, description = "Monitor identifier"),
        ("cursor" = Option<String>, Query, description = "Opaque cursor"),
        ("limit" = Option<usize>, Query, description = "Page size (default 50, max 200)")
    ),
    responses(
        (status = 200, description = "Diff page {data, next_cursor}"),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 404, description = "Error", body = ErrorBody)
    )
)]
async fn monitor_diffs(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<DiffsQuery>,
) -> ApiResult<Json<Value>> {
    authorize(&state, &headers, scopes::MONITOR)
        .await
        .map_err(|e| err("monitor.diffs", e))?;
    if state
        .store
        .get_monitor(&id)
        .await
        .map_err(|e| err("monitor.diffs", JobError::from(e)))?
        .is_none()
    {
        return Err(not_found("monitor.diffs", "monitor"));
    }
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let after = match &q.cursor {
        Some(c) => {
            let (at, did) = c.split_once(':').ok_or_else(|| {
                err(
                    "monitor.diffs",
                    JobError::InvalidRequest("malformed cursor".into()),
                )
            })?;
            let at: i64 = at.parse().map_err(|_| {
                err(
                    "monitor.diffs",
                    JobError::InvalidRequest("malformed cursor".into()),
                )
            })?;
            Some((at, did.to_string()))
        }
        None => None,
    };
    let mut rows = state
        .store
        .list_diffs_page(&id, after, limit + 1)
        .await
        .map_err(|e| err("monitor.diffs", JobError::from(e)))?;
    let next_cursor = if rows.len() > limit {
        rows.truncate(limit);
        rows.last().map(|r| format!("{}:{}", r.created_at, r.id))
    } else {
        None
    };
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(json!({
        "data": rows.iter().map(diff_iface).collect::<Vec<_>>(),
        "next_cursor": next_cursor,
    })))
}

fn webhook_iface(rec: &nyx_store::WebhookRecord) -> nyx_iface::WebhookRegistration {
    nyx_iface::WebhookRegistration {
        id: rec.id.clone(),
        url: rec.url.clone(),
        events: rec.events.clone(),
        created_at: nyx_auth::rfc3339(rec.created_at),
        enabled: rec.enabled,
    }
}

/// `POST /v1/webhooks` (scope `webhook:register`; HTTPS-only, secret
/// ≥16 chars, never returned).
#[utoipa::path(
    post,
    path = "/v1/webhooks",
    request_body = nyx_iface::CreateWebhookRequest,
    responses(
        (status = 201, description = "Webhook registered", body = nyx_iface::WebhookRegistration),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn webhooks_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<nyx_iface::CreateWebhookRequest>,
) -> ApiResult<(StatusCode, Json<nyx_iface::WebhookRegistration>)> {
    let principal = authorize(&state, &headers, scopes::WEBHOOK_REGISTER)
        .await
        .map_err(|e| err("webhook.register", e))?;
    if req.secret.chars().count() < 16 {
        return Err(err(
            "webhook.register",
            JobError::InvalidRequest("webhook secret must be at least 16 characters".into()),
        ));
    }
    let allow_private = require_scope(&principal, scopes::NET_PRIVATE).is_ok();
    nyx_jobs::webhooks::validate_webhook_target(&req.url, allow_private)
        .await
        .map_err(|e| err("webhook.register", JobError::InvalidRequest(e)))?;
    let fingerprint = {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(req.secret.as_bytes());
        let mut out = String::with_capacity(64);
        for b in digest.iter() {
            out.push_str(&format!("{b:02x}"));
        }
        out
    };
    let rec = nyx_store::WebhookRecord {
        id: rand_hex_id("wh"),
        url: req.url.clone(),
        events: req.events.clone(),
        secret_hash: fingerprint,
        secret: req.secret.clone(),
        allow_private,
        enabled: true,
        created_at: now_unix(),
    };
    state
        .store
        .create_webhook(&rec)
        .await
        .map_err(|e| err("webhook.register", JobError::from(e)))?;
    state
        .auth
        .audit(
            &principal.id,
            "webhook.register",
            &rec.id,
            "allow",
            &json!({"events": rec.events}).to_string(),
            now_unix(),
        )
        .await
        .map_err(|e| err("webhook.register", JobError::from(e)))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok((StatusCode::CREATED, Json(webhook_iface(&rec))))
}

/// `GET /v1/webhooks` (scope `webhook:register`; enabled only, no secrets).
#[utoipa::path(
    get,
    path = "/v1/webhooks",
    responses(
        (status = 200, description = "Webhook list"),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn webhooks_list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    authorize(&state, &headers, scopes::WEBHOOK_REGISTER)
        .await
        .map_err(|e| err("webhook.list", e))?;
    let rows = state
        .store
        .list_webhooks()
        .await
        .map_err(|e| err("webhook.list", JobError::from(e)))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(json!(rows
        .iter()
        .filter(|r| r.enabled)
        .map(webhook_iface)
        .collect::<Vec<_>>())))
}

/// `DELETE /v1/webhooks/{id}` (scope `webhook:register`; revoke:
/// hard-delete or disable when delivery history exists).
#[utoipa::path(
    delete,
    path = "/v1/webhooks/{id}",
    params(("id" = String, Path, description = "Webhook identifier")),
    responses(
        (status = 200, description = "Webhook revoked"),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 404, description = "Error", body = ErrorBody)
    )
)]
async fn webhooks_delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<Json<Value>> {
    let principal = authorize(&state, &headers, scopes::WEBHOOK_REGISTER)
        .await
        .map_err(|e| err("webhook.revoke", e))?;
    let exists = state
        .store
        .list_webhooks()
        .await
        .map_err(|e| err("webhook.revoke", JobError::from(e)))?
        .iter()
        .any(|w| w.id == id);
    if !exists {
        return Err(not_found("webhook.revoke", "webhook"));
    }
    state
        .store
        .delete_webhook(&id)
        .await
        .map_err(|e| err("webhook.revoke", JobError::from(e)))?;
    state
        .auth
        .audit(
            &principal.id,
            "webhook.revoke",
            &id,
            "allow",
            "{}",
            now_unix(),
        )
        .await
        .map_err(|e| err("webhook.revoke", JobError::from(e)))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(json!({"id": id, "revoked": true})))
}

// ---------------------------------------------------------------------------
// Batch 7: schedules / principals / recall (api-spec §3.5; MCP parity).
// ---------------------------------------------------------------------------

/// `POST /v1/schedules` (scope `job`; creator stamped for execution-time
/// grant derivation — see `nyx-jobs` tick/grant_fetch).
#[utoipa::path(
    post,
    path = "/v1/schedules",
    request_body = nyx_iface::CreateScheduleRequest,
    responses(
        (status = 201, description = "Schedule", body = nyx_iface::Schedule),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn schedules_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<nyx_iface::CreateScheduleRequest>,
) -> ApiResult<(StatusCode, Json<nyx_iface::Schedule>)> {
    let principal = authorize(&state, &headers, scopes::JOB)
        .await
        .map_err(|e| err("schedule.create", e))?;
    if req.op.trim().is_empty() {
        return Err(err(
            "schedule.create",
            JobError::InvalidRequest("schedule op must not be empty".into()),
        ));
    }
    let now = now_unix();
    let next_due = nyx_jobs::cron_next_after(&req.cron, now)
        .map_err(|m| err("schedule.create", JobError::InvalidRequest(m)))?;
    let rec = nyx_store::ScheduleRecord {
        id: rand_hex_id("sch"),
        op: req.op.clone(),
        spec: serde_json::to_string(&req.spec).unwrap_or_else(|_| "{}".into()),
        cron_expr: Some(req.cron.clone()),
        every_seconds: None,
        dataset: req.dataset.clone(),
        enabled: true,
        next_due,
        created_at: now,
        created_by: Some(principal.id.clone()),
    };
    state
        .store
        .create_schedule_full(&rec)
        .await
        .map_err(|e| err("schedule.create", JobError::from(e)))?;
    state
        .auth
        .audit_best_effort(
            &principal.id,
            "schedule.create",
            &rec.id,
            "allow",
            &json!({"op": rec.op}).to_string(),
            now,
        )
        .await;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok((StatusCode::CREATED, Json(schedule_iface(&rec))))
}

/// `GET /v1/schedules` (scope `job`).
#[utoipa::path(
    get,
    path = "/v1/schedules",
    responses((status = 200, description = "Schedule list"))
)]
async fn schedules_list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    authorize(&state, &headers, scopes::JOB)
        .await
        .map_err(|e| err("schedule.list", e))?;
    let rows = state
        .store
        .list_schedules()
        .await
        .map_err(|e| err("schedule.list", JobError::from(e)))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(json!(rows
        .iter()
        .map(schedule_iface)
        .collect::<Vec<_>>())))
}

/// `DELETE /v1/schedules/{id}` (scope `job`).
#[utoipa::path(
    delete,
    path = "/v1/schedules/{id}",
    params(("id" = String, Path, description = "Schedule identifier")),
    responses(
        (status = 200, description = "Deleted"),
        (status = 404, description = "Error", body = ErrorBody)
    )
)]
async fn schedules_delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<Json<Value>> {
    let principal = authorize(&state, &headers, scopes::JOB)
        .await
        .map_err(|e| err("schedule.delete", e))?;
    let deleted = state
        .store
        .delete_schedule(&id)
        .await
        .map_err(|e| err("schedule.delete", JobError::from(e)))?;
    if !deleted {
        return Err(not_found("schedule.delete", "schedule"));
    }
    state
        .auth
        .audit_best_effort(
            &principal.id,
            "schedule.delete",
            &id,
            "allow",
            "{}",
            now_unix(),
        )
        .await;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(json!({"id": id, "deleted": true})))
}

/// `GET /v1/principals` (scope `admin`; non-revoked, secret-free).
#[utoipa::path(
    get,
    path = "/v1/principals",
    responses(
        (status = 200, description = "Principal list"),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn principals_list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let principal = authorize(&state, &headers, scopes::ADMIN)
        .await
        .map_err(|e| err("principal.list", e))?;
    let rows = state
        .auth
        .list_principals(&principal)
        .await
        .map_err(|e| err("principal.list", JobError::from(e)))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(json!(rows)))
}

/// `POST /v1/principals` (scope `admin`; plaintext key returned once).
#[utoipa::path(
    post,
    path = "/v1/principals",
    request_body = nyx_iface::CreatePrincipalRequest,
    responses(
        (status = 201, description = "Created principal (api_key shown once)", body = nyx_iface::CreatedPrincipal),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn principals_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<nyx_iface::CreatePrincipalRequest>,
) -> ApiResult<(StatusCode, Json<nyx_iface::CreatedPrincipal>)> {
    let principal = authorize(&state, &headers, scopes::ADMIN)
        .await
        .map_err(|e| err("principal.create", e))?;
    let created = state
        .auth
        .create_principal(&req, &principal, now_unix())
        .await
        .map_err(|e| err("principal.create", JobError::from(e)))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok((StatusCode::CREATED, Json(created)))
}

/// `DELETE /v1/principals/{id}` (scope `admin`; revoke).
#[utoipa::path(
    delete,
    path = "/v1/principals/{id}",
    params(("id" = String, Path, description = "Principal identifier")),
    responses(
        (status = 200, description = "Revoked"),
        (status = 404, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn principals_revoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> ApiResult<Json<Value>> {
    let principal = authorize(&state, &headers, scopes::ADMIN)
        .await
        .map_err(|e| err("principal.revoke", e))?;
    let revoked = state
        .auth
        .revoke_principal(&principal, &id, now_unix())
        .await
        .map_err(|e| err("principal.revoke", JobError::from(e)))?;
    if !revoked {
        return Err(not_found("principal.revoke", "principal"));
    }
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(json!({"id": id, "revoked": true})))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RecallQuery {
    query: Option<String>,
    limit: Option<u32>,
    cursor: Option<String>,
}

/// `GET /v1/recall` (scope `dataset`; own-corpus lexical hits, §3.5).
#[utoipa::path(
    get,
    path = "/v1/recall",
    params(
        ("query" = String, Query, description = "Search text"),
        ("limit" = Option<u32>, Query, description = "Page size (default 20, max 100)"),
        ("cursor" = Option<String>, Query, description = "Opaque cursor from a previous page")
    ),
    responses(
        (status = 200, description = "Recall page {data, next_cursor}"),
        (status = 400, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody)
    )
)]
async fn recall_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<RecallQuery>,
) -> ApiResult<Json<Value>> {
    let principal = authorize(&state, &headers, scopes::DATASET)
        .await
        .map_err(|e| err("recall", e))?;
    let query = q.query.filter(|x| !x.trim().is_empty()).ok_or_else(|| {
        err(
            "recall",
            JobError::InvalidRequest("query is required".into()),
        )
    })?;
    let req = nyx_iface::RecallRequest {
        query,
        limit: q.limit.unwrap_or(20),
        cursor: q.cursor,
    };
    let scope = nyx_jobs::recall_scope(&principal);
    let result = nyx_jobs::recall_text(&*state.store, &req, None, scope.as_deref())
        .await
        .map_err(|e| err("recall", e))?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(json!({
        "data": result.hits,
        "next_cursor": result.next_cursor,
    })))
}

/// `POST /v1/answer` (scope `llm:egress`, FR-19 Batch 4): cited
/// answer over the caller's own snapshots. The jobs service
/// re-gates `llm:egress` fail-closed with audit before any
/// network call; foreign snapshot refs are 404 not-found.
#[utoipa::path(
    post,
    path = "/v1/answer",
    request_body = AnswerRequest,
    responses(
        (status = 200, description = "Cited answer (or refusal data result)", body = AnswerResult),
        (status = 401, description = "Error", body = ErrorBody),
        (status = 403, description = "Error", body = ErrorBody),
        (status = 404, description = "Error", body = ErrorBody),
        (status = 429, description = "Error", body = ErrorBody),
        (status = 503, description = "Error", body = ErrorBody)
    )
)]
async fn answer_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<AnswerRequest>,
) -> ApiResult<Json<AnswerResult>> {
    let principal = authorize(&state, &headers, scopes::LLM_EGRESS)
        .await
        .map_err(|e| err("answer", e))?;
    let result = state
        .jobs
        .answer(&principal, &req, now_unix())
        .await
        .map_err(|e| match e {
            JobsAnswerError::NotFound(message) => ApiErrorResponse(Box::new((
                StatusCode::NOT_FOUND,
                Json(nyx_iface::ErrorBody {
                    error: nyx_iface::ErrorDetail {
                        code: "not_found".to_string(),
                        message,
                        hint: None,
                        op: Some("answer".to_string()),
                        request_id: None,
                        retryable: false,
                        status: 404,
                    },
                }),
            ))),
            other => err("answer", other.to_job_error()),
        })?;
    state.metrics.requests.fetch_add(1, Ordering::Relaxed);
    Ok(Json(result))
}

/// Peer-address half of the implicit-owner gate (F2-01): in
/// implicit-owner mode, a headerless request to a non-public route
/// whose connection peer is not loopback is refused before any
/// handler runs. Bearer-bearing requests pass (the peer check only
/// guards the implicit path). Production serving always populates
/// `ConnectInfo` (see `serve_state`); absent ConnectInfo means
/// in-process embedding (oneshot tests), which is trusted-local by
/// construction and not gated here.
async fn implicit_owner_peer_gate(
    State(state): State<AppState>,
    request: axum::http::Request<axum::body::Body>,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    if state.allow_implicit_owner
        && !request
            .headers()
            .contains_key(axum::http::header::AUTHORIZATION)
    {
        let path = request.uri().path().to_string();
        let public = path == "/healthz" || path == "/ui" || path.starts_with("/ui/");
        if !public {
            if let Some(ci) = request
                .extensions()
                .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            {
                if !ci.0.ip().is_loopback() {
                    return err(
                        "auth",
                        JobError::Auth(nyx_auth::AuthError::InvalidCredentials),
                    )
                    .into_response();
                }
            }
        }
    }
    next.run(request).await
}

/// Auth middleware for the `/mcp` mount: authenticate the bearer
/// key (or implicit owner in loopback mode) and insert the resolved
/// principal as an axum Extension, which rmcp surfaces to tool
/// handlers via `Parts.extensions` (per-request principal).
async fn mcp_auth_middleware(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut request: axum::http::Request<axum::body::Body>,
    next: axum::middleware::Next,
) -> Result<axum::response::Response, ApiErrorResponse> {
    let principal = authenticate(&state, &headers, "/mcp")
        .await
        .map_err(|e| err("mcp", e))?;
    request
        .extensions_mut()
        .insert(nyx_mcp::McpPrincipal(principal));
    Ok(next.run(request).await)
}

/// Stateless streamable-HTTP MCP service (2026-07-28: sessions are
/// gone; `NeverSessionManager` + legacy mode off), principal per
/// request via [`mcp_auth_middleware`].
pub fn mcp_router(state: AppState) -> Router {
    use rmcp::transport::streamable_http_server::{
        session::never::NeverSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    };
    let services = nyx_mcp::McpServices::from_parts_with_sessions(
        Arc::clone(&state.store),
        Arc::clone(&state.jobs),
        Arc::clone(&state.auth),
        Arc::clone(&state.monitors),
        state.fetch_options.clone(),
        state.sessions.clone(),
    );
    let http_service = StreamableHttpService::new(
        move || Ok(nyx_mcp::NyxMcp::for_http(Arc::clone(&services))),
        Arc::new(NeverSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_allowed_hosts(["localhost", "127.0.0.1", "::1"]),
    );
    Router::new()
        .route_service("/mcp", http_service)
        .layer(axum::middleware::from_fn_with_state(
            state,
            mcp_auth_middleware,
        ))
}

/// Build the production router over explicit [`AppState`].
pub fn router_with_state(state: AppState) -> Router {
    let rest = Router::new()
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
        .route("/v1/datasets", get(datasets_list))
        .route("/v1/datasets/{id}", get(dataset_get))
        .route("/v1/datasets/{id}/items", get(dataset_items))
        .route("/v1/datasets/{id}/export", post(dataset_export_submit))
        .route(
            "/v1/datasets/{id}/reprocess",
            post(dataset_reprocess_submit),
        )
        .route("/v1/jobs/{id}/artifact", get(job_artifact))
        .route("/v1/monitors", post(monitors_create))
        .route("/v1/monitors", get(monitors_list))
        .route("/v1/monitors/{id}/diffs", get(monitor_diffs))
        .route("/v1/webhooks", post(webhooks_create))
        .route("/v1/webhooks", get(webhooks_list))
        .route("/v1/webhooks/{id}", delete(webhooks_delete))
        .route("/v1/schedules", post(schedules_create))
        .route("/v1/schedules", get(schedules_list))
        .route("/v1/schedules/{id}", delete(schedules_delete))
        .route("/v1/principals", get(principals_list))
        .route("/v1/principals", post(principals_create))
        .route("/v1/principals/{id}", delete(principals_revoke))
        .route("/v1/recall", get(recall_handler))
        .route("/v1/answer", post(answer_handler))
        .route("/v1/sessions", get(sessions_list).post(sessions_create))
        .route("/v1/sessions/{id}/actions", post(sessions_act))
        .route("/v1/sessions/{id}/close", post(sessions_close))
        .route("/v1/sessions/{id}/view-ticket", post(sessions_view_ticket))
        .route("/v1/sessions/{id}/view", get(sessions_view_ws))
        .route("/v1/sessions/{id}/takeover", post(sessions_takeover))
        .route("/v1/sessions/{id}/release", post(sessions_release))
        .route(
            "/v1/sessions/{id}/snapshots/{snapshot_id}",
            get(sessions_snapshot_bytes),
        )
        .route("/v1/vault/secrets", post(vault_secrets_set))
        .route("/v1/vault/secrets", get(vault_secrets_list))
        .route(
            "/v1/vault/secrets/{alias}/{key}",
            delete(vault_secrets_delete),
        )
        .route("/v1/vault/rotate", post(vault_rotate))
        .route("/v1/profiles", post(profiles_create))
        .route("/v1/profiles", get(profiles_list))
        .route("/v1/profiles/{id}/grant", post(profiles_grant))
        .route("/v1/recipes", get(recipes_list))
        .route("/v1/recipes/{id}", get(recipes_get))
        .route("/ui", get(studio_index))
        .route("/ui/", get(studio_index))
        .route("/ui/{*path}", get(studio_asset))
        .route("/metrics", get(metrics_handler))
        .route("/openapi.json", get(openapi_json_auth))
        .with_state(state.clone());
    rest.merge(mcp_router(state.clone()))
        .layer(axum::middleware::from_fn_with_state(
            state,
            implicit_owner_peer_gate,
        ))
}

// ---------------------------------------------------------------------------
// Studio assets (Batch 7 Step 2): rust-embed of ui/dist, served manually
// for cache/content-type control (axum-ex responder not used).
// ---------------------------------------------------------------------------

#[derive(rust_embed::Embed)]
#[folder = "../../ui/dist"]
struct StudioAssets;

fn studio_content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "json" | "map" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn studio_response(relpath: &str, data: rust_embed::EmbeddedFile) -> axum::response::Response {
    use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
    let mut headers = axum::http::HeaderMap::new();
    if let Ok(v) = axum::http::HeaderValue::from_str(studio_content_type(relpath)) {
        headers.insert(CONTENT_TYPE, v);
    }
    // Hashed build assets are immutable; the index shell never caches
    // (a new deploy must be picked up immediately).
    let cache = if relpath.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    if let Ok(v) = axum::http::HeaderValue::from_str(cache) {
        headers.insert(CACHE_CONTROL, v);
    }
    // Security headers (defence in depth against future injection):
    // nosniff everywhere; CSP pins scripts/styles to self. The inline
    // theme-bootstrap script in index.html forces 'unsafe-inline' for
    // script/style until it is extracted to a hashed external asset
    // (recorded residual); object/base/frame surface stays locked.
    if let Ok(v) = axum::http::HeaderValue::from_str("nosniff") {
        headers.insert("x-content-type-options", v);
    }
    if let Ok(v) = axum::http::HeaderValue::from_str(
        "default-src 'self'; script-src 'self' 'unsafe-inline'; \
         style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
         font-src 'self' data:; connect-src 'self'; object-src 'none'; \
         base-uri 'self'; frame-ancestors 'self'",
    ) {
        headers.insert("content-security-policy", v);
    }
    (headers, axum::body::Body::from(data.data.into_owned())).into_response()
}

async fn studio_index() -> axum::response::Response {
    match StudioAssets::get("index.html") {
        Some(file) => studio_response("index.html", file),
        None => (
            axum::http::StatusCode::NOT_FOUND,
            "studio assets are not embedded in this build",
        )
            .into_response(),
    }
}

async fn studio_asset(
    axum::extract::Path(path): axum::extract::Path<String>,
) -> axum::response::Response {
    let rel = path.trim_start_matches('/');
    if let Some(file) = StudioAssets::get(rel) {
        return studio_response(rel, file);
    }
    // SPA fallback: extensionless paths that are not assets get the
    // index shell (Studio v0 is single-page; deep links land here).
    let last_segment = rel.rsplit('/').next().unwrap_or("");
    if !last_segment.contains('.') {
        return studio_index().await;
    }
    (axum::http::StatusCode::NOT_FOUND, "not found").into_response()
}

fn is_loopback_bind(addr: &str) -> bool {
    // Exact loopback host (127.0.0.0/8, [::1], localhost; any port) —
    // no prefix matching, so `localhost.evil.example` never qualifies.
    is_loopback_host(addr)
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
    serve_state(addr, attach_default_sessions(state).await).await
}

/// Attach the production session service to `state` when a Chromium
/// binary is discoverable (serve is the primary session pool owner,
/// architecture §1.6); otherwise leave sessions unconfigured so the
/// routes stay honest 503s. Discovery mirrors the CLI render path
/// (`$NYX_CHROMIUM_PATH` → PATH → managed runtimes).
pub async fn attach_default_sessions(mut state: AppState) -> AppState {
    let executable = std::env::var_os("NYX_CHROMIUM_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            for name in ["chromium", "google-chrome", "chromium-browser", "chrome"] {
                if let Ok(path) = std::env::var("PATH") {
                    for dir in path.split(':') {
                        let candidate = StdPath::new(dir).join(name);
                        if candidate.exists() {
                            return Some(candidate);
                        }
                    }
                }
            }
            None
        });
    let Some(executable) = executable else {
        return state;
    };
    let mut factory = nyx_session::ChromiumDriverFactory::new(
        Some(executable),
        std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1"),
    );
    if let Ok(hosts) = std::env::var("NYX_SESSION_ALLOW_LOOPBACK") {
        for host in hosts.split(',').map(str::trim).filter(|h| !h.is_empty()) {
            for scheme in ["http", "https"] {
                factory.private_grants.push(nyx_session::loopback_grant(
                    scheme,
                    host,
                    "serve-host",
                ));
            }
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
    let audit_sink = std::sync::Arc::new(nyx_session::PrincipalAuditSink::new(Arc::clone(
        &state.auth,
    )));
    // Batch 2: attach vault lease/profile surfaces. Owner unlock
    // from NYX_VAULT_PASSPHRASE (owner-local host processes only);
    // failure leaves the vault locked and credential/profile
    // actions deny typed, audited.
    let vault = Arc::new(nyx_vault::VaultService::new(Arc::clone(&state.store)));
    if let Ok(passphrase) = std::env::var("NYX_VAULT_PASSPHRASE") {
        if let Err(e) = vault.unlock(&passphrase).await {
            eprintln!("warning: nyx serve: vault remains locked: {e}");
        }
    }
    let credentials: Arc<dyn nyx_vault::CredentialProvider> = vault.clone();
    let profiles: Arc<dyn nyx_vault::ProfileProvider> = vault;
    let service: Arc<nyx_session::SessionService<AnyStore>> = Arc::new(
        nyx_session::SessionService::new(
            Arc::clone(&state.store),
            Arc::clone(&state.auth),
            audit_sink,
            Arc::new(factory),
            config,
        )
        .with_vault_providers(credentials, profiles),
    );
    state.sessions = Some(service);
    state
}

/// Bind `addr` and serve over an explicitly configured backend pair
/// (Postgres/S3 via [`BackendConfig::from_env`]).
pub async fn serve_with_backend(addr: &str, config: &BackendConfig) -> std::io::Result<()> {
    let implicit_owner = is_loopback_bind(addr);
    let state = state_for_backend(config, implicit_owner, FetchOptions::default())
        .await
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    serve_state(addr, attach_default_sessions(state).await).await
}

async fn serve_state(addr: &str, state: AppState) -> std::io::Result<()> {
    let shutdown = Arc::new(tokio::sync::Notify::new());
    let cfg = Arc::new(WorkerConfig::default());
    let mut handles = Vec::new();
    {
        let jobs = Arc::clone(&state.jobs);
        let monitors = Arc::clone(&state.monitors);
        let store = Arc::clone(&state.store);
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
                let tick_now = now_unix();
                let _ = jobs.tick("serve-scheduler", &cfg, tick_now).await;
                // Batch 3: due monitor checks inline in the scheduler
                // tick (due-gated by each monitor's interval) +
                // dead-letter retention sweep once a minute.
                let _ = monitors.check_all_due(tick_now).await;
                if tick_now % 60 == 0 {
                    let _ = nyx_jobs::webhooks::cleanup_old_deliveries(&*store, tick_now).await;
                }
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
    let served = axum::serve(
        listener,
        router_with_state(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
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
