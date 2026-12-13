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
        scrape,
        start_crawl,
        job_get,
        job_events,
        screenshot,
        openapi_json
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
        nyx_iface::PageAction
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
) -> Sse<impl futures_core::Stream<Item = Result<Event, std::convert::Infallible>>> {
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

/// Bind `addr` (e.g. `127.0.0.1:7410`) and serve forever.
pub async fn serve(addr: &str) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router()).await
}
