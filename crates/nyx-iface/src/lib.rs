//! `nyx-iface` — the typed Nyx operation set.
//!
//! This crate is the single source of truth for every surface: REST routes,
//! MCP tools, CLI subcommands, and SDK methods are projections of the types
//! defined here (architecture §6, ADR-0007). It therefore depends only on
//! serde/schemars (plus serde_json for open JSON-schema values) by default;
//! the optional `utoipa` feature is enabled by `nyx-server` for OpenAPI
//! rendering and must never become a default dependency.
//!
//! Field names are `snake_case` everywhere, matching all surfaces
//! (api-spec §1). Every scrape/extract/session result carries
//! [`SOURCE_TRUST`] — page-derived content is data, never instructions.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Trust label stamped on every page-derived result (api-spec §1).
pub const SOURCE_TRUST: &str = "untrusted_web_content";

/// Default `source_trust` for result structs.
fn default_source_trust() -> String {
    SOURCE_TRUST.to_string()
}

fn default_true() -> bool {
    true
}

fn default_timeout_ms() -> u32 {
    20_000
}

fn default_strategy() -> String {
    "auto".to_string()
}

fn default_formats() -> Vec<OutputFormat> {
    vec![OutputFormat::Markdown]
}

// ---------------------------------------------------------------------------
// Shared enums
// ---------------------------------------------------------------------------

/// Whether (and how eagerly) JavaScript rendering is used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum RenderMode {
    /// HTTP only, never render.
    Never,
    /// Render only when the HTTP result looks JS-dependent.
    #[default]
    Auto,
    /// Always render in a browser.
    Always,
}

/// Snapshot cache behaviour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum CacheMode {
    /// Prefer a recent snapshot without revalidating.
    Use,
    /// Revalidate conditionally (default).
    #[default]
    Revalidate,
    /// Always fetch fresh.
    Fresh,
}

/// Output artefacts a scrape can produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    /// Clean LLM-ready Markdown.
    Markdown,
    /// Raw (post-render) HTML.
    Html,
    /// Structured extraction result set.
    Json,
    /// Outbound links found on the page.
    Links,
    /// Screenshot blob reference.
    Screenshot,
}

/// A pre-extraction page action (render mode only; api-spec §3.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PageAction {
    /// Click the element matching `selector`.
    Click {
        /// CSS selector.
        selector: String,
    },
    /// Fill the input matching `selector` with `text`.
    Fill {
        /// CSS selector.
        selector: String,
        /// Text to fill.
        text: String,
    },
    /// Scroll the page to `to` (e.g. `"bottom"` or a CSS selector).
    Scroll {
        /// Scroll target.
        to: String,
    },
    /// Wait until `selector` is present.
    WaitFor {
        /// CSS selector.
        selector: String,
    },
}

// ---------------------------------------------------------------------------
// scrape (sync)
// ---------------------------------------------------------------------------

/// Extraction request embedded in a scrape (present when `"extract"` is in
/// `formats`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ExtractSpec {
    /// JSON Schema (draft 2020-12) the extracted record must satisfy.
    pub schema: Value,
    /// `"auto" | "css" | "xpath" | "jsonld" | "semantic" | "heuristic" |
    /// "llm:<provider>" | "plugin:<id>"` (extraction-spec §3).
    #[serde(default = "default_strategy")]
    pub strategy: String,
}

/// `scrape` request: one URL → requested formats (api-spec §3.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ScrapeRequest {
    /// URL to scrape.
    pub url: String,
    /// Requested output formats. Default: `["markdown"]`.
    #[serde(default = "default_formats")]
    pub formats: Vec<OutputFormat>,
    /// Rendering mode. Default: `auto`.
    #[serde(default)]
    pub render: RenderMode,
    /// Strip boilerplate before Markdown conversion. Default: `true`.
    #[serde(default = "default_true")]
    pub only_main_content: bool,
    /// Inclusive CSS selectors for main-content detection.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include_tags: Vec<String>,
    /// Exclusive CSS selectors.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_tags: Vec<String>,
    /// Wait-for selector (render mode only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_for: Option<String>,
    /// Optional pre-extraction actions (render mode only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<PageAction>,
    /// Structured extraction, when `"extract"` is requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract: Option<ExtractSpec>,
    /// Snapshot cache behaviour. Default: `revalidate`.
    #[serde(default)]
    pub cache: CacheMode,
    /// Honour robots.txt. Default: `true`.
    #[serde(default = "default_true")]
    pub respect_robots: bool,
    /// Per-page timeout in milliseconds. Default: 20000.
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u32,
}

/// Link summary returned with a scrape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct LinksInfo {
    /// Total links found.
    pub count: u64,
    /// Same-origin links.
    pub internal: u64,
    /// Cross-origin links.
    pub external: u64,
    /// The link URLs (may be truncated by policy).
    #[serde(default)]
    pub items: Vec<String>,
}

/// Per-field extraction provenance (extraction-spec §3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Provenance {
    /// Strategy that produced the record (e.g. `"jsonld"`).
    pub strategy: String,
    /// Selector or locator that matched, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    /// Confidence in `[0, 1]`.
    pub confidence: f64,
}

/// One extracted record plus its provenance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ExtractResultData {
    /// The extracted record (validated against the requested schema).
    pub data: Value,
    /// How it was produced.
    pub provenance: Provenance,
    /// `"ok"` or a validation diagnostic.
    pub validation: String,
}

/// Page metadata.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct PageMetadata {
    /// Document title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Meta description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// OpenGraph properties.
    #[serde(default)]
    pub og: BTreeMap<String, String>,
    /// Publication timestamp (RFC 3339), when discoverable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    /// Language tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// MIME type of the fetched resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
}

/// Usage accounting carried by every response (api-spec §10, cost honesty).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Usage {
    /// Whether the browser renderer was used.
    pub render: bool,
    /// Why rendering happened (e.g. `"auto:js_required"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_reason: Option<String>,
    /// Network requests made.
    pub requests: u64,
    /// Retries performed.
    pub retries: u64,
    /// Bytes received.
    pub bytes_in: u64,
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
    /// Markdown length in characters, when produced.
    pub markdown_chars: u64,
    /// Estimated tokens in the Markdown, when produced.
    pub token_estimate: u64,
}

/// `scrape` result (api-spec §3.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ScrapeResult {
    /// Requested URL.
    pub url: String,
    /// URL after redirects.
    pub final_url: String,
    /// Content-addressed snapshot reference (`sha256:…`).
    pub snapshot_id: String,
    /// HTTP status of the (final) response.
    pub status: u16,
    /// Markdown, when requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markdown: Option<String>,
    /// Link summary, when requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<LinksInfo>,
    /// Screenshot blob reference, when requested (binary artefact leg of
    /// Spike S2: bytes are served from `GET /v1/artifacts/{id}/screenshot`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_id: Option<String>,
    /// Structured extraction, when requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract: Option<ExtractResultData>,
    /// Page metadata.
    pub metadata: PageMetadata,
    /// Always `"untrusted_web_content"` (api-spec §1).
    #[serde(default = "default_source_trust")]
    pub source_trust: String,
    /// Usage accounting.
    pub usage: Usage,
}

// ---------------------------------------------------------------------------
// map (sync)
// ---------------------------------------------------------------------------

/// `map` request: URL → link graph without bodies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct MapRequest {
    /// Seed URL.
    pub url: String,
    /// Optional glob filters applied to discovered links.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
    /// Honour robots.txt. Default: `true`.
    #[serde(default = "default_true")]
    pub respect_robots: bool,
}

/// `map` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct MapResult {
    /// Seed URL.
    pub url: String,
    /// Discovered links, in discovery order.
    pub links: Vec<String>,
    /// Number of links.
    pub count: u64,
}

// ---------------------------------------------------------------------------
// extract (sync; batch is a job op)
// ---------------------------------------------------------------------------

/// `extract` request: a URL or inline HTML plus a JSON Schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ExtractRequest {
    /// URL to fetch and extract from (mutually exclusive with `html`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Inline HTML to extract from (mutually exclusive with `url`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    /// JSON Schema (draft 2020-12) for the record.
    pub schema: Value,
    /// Extraction strategy. Default: `auto`.
    #[serde(default = "default_strategy")]
    pub strategy: String,
}

/// `extract` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ExtractResult {
    /// Extracted records (one per matched item).
    pub records: Vec<ExtractResultData>,
    /// Always `"untrusted_web_content"`.
    #[serde(default = "default_source_trust")]
    pub source_trust: String,
    /// Usage accounting.
    pub usage: Usage,
}

// ---------------------------------------------------------------------------
// crawl (job) + job management
// ---------------------------------------------------------------------------

/// Crawl specification (also the `spec` payload of crawl jobs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CrawlSpec {
    /// Seed URLs.
    pub seeds: Vec<String>,
    /// Include globs (path patterns).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
    /// Exclude globs (path patterns).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// Maximum pages to fetch, when bounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_pages: Option<u32>,
    /// Maximum link depth from seeds, when bounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    /// Dataset to write items into (created if absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dataset: Option<String>,
    /// Follow sitemap.xml routes. Default: `false`.
    #[serde(default)]
    pub follow_sitemap: bool,
    /// Rendering mode. Default: `auto`.
    #[serde(default)]
    pub render: RenderMode,
    /// Requested output formats. Default: `["markdown"]`.
    #[serde(default = "default_formats")]
    pub formats: Vec<OutputFormat>,
    /// Snapshot cache behaviour. Default: `revalidate`.
    #[serde(default)]
    pub cache: CacheMode,
    /// Honour robots.txt. Default: `true`.
    #[serde(default = "default_true")]
    pub respect_robots: bool,
}

/// `crawl.start` request (architecture §6 illustrative op).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct StartCrawl {
    /// The crawl specification.
    pub spec: CrawlSpec,
    /// Optional cron expression; only `nyx serve` fires schedules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
}

/// Lifecycle state of a job (api-spec §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Accepted, waiting for a worker claim.
    Queued,
    /// Actively running.
    Running,
    /// Paused by operator or policy.
    Paused,
    /// Finished successfully.
    Completed,
    /// Finished with failure.
    Failed,
    /// Canceled by request.
    Canceled,
}

/// Aggregate job counters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct JobStats {
    /// Pages completed.
    pub pages: u64,
    /// Bytes fetched.
    pub bytes: u64,
    /// URLs still queued.
    pub queued: u64,
    /// Pages that failed.
    #[serde(default)]
    pub errors: u64,
}

/// A job as returned by every surface (api-spec §3.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct JobStatus {
    /// Job identifier (`job_…`).
    pub id: String,
    /// Operation id (`crawl`, `scrape.batch`, …).
    pub op: String,
    /// Lifecycle state.
    pub state: JobState,
    /// The submitted spec payload.
    pub spec: Value,
    /// Creation timestamp (RFC 3339 UTC).
    pub created_at: String,
    /// Aggregate counters.
    pub stats: JobStats,
}

/// `crawl.start` acceptance payload (HTTP 202). `stream` hints how to watch
/// progress (SSE on REST, polling/subscriptions on MCP).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CrawlStarted {
    /// The accepted job.
    pub job: JobStatus,
}

/// `job.get` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct JobGetRequest {
    /// Job identifier (`job_…`).
    pub id: String,
}

/// One event on the job event stream (api-spec §3.3, §7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum JobEvent {
    /// A page completed.
    Page {
        /// Page URL.
        url: String,
        /// Snapshot reference.
        snapshot_id: String,
        /// HTTP status.
        status: u16,
        /// Duration in milliseconds.
        ms: u64,
        /// Link depth.
        depth: u32,
    },
    /// Periodic progress snapshot.
    Progress {
        /// Pages completed so far.
        pages: u64,
        /// URLs still queued.
        queued: u64,
        /// Bytes fetched so far.
        bytes: u64,
        /// Failures so far.
        errors: u64,
    },
    /// Terminal success event.
    Completed {
        /// Job identifier.
        job_id: String,
        /// Terminal state.
        state: JobState,
        /// Pages completed.
        pages: u64,
        /// Duration in seconds.
        duration_s: f64,
    },
    /// Terminal failure event.
    Failed {
        /// Job identifier.
        job_id: String,
        /// Error code (api-spec §8).
        error: String,
    },
}

impl JobEvent {
    /// SSE event name for this variant (api-spec §3.3).
    pub fn sse_name(&self) -> &'static str {
        match self {
            JobEvent::Page { .. } => "page",
            JobEvent::Progress { .. } => "job.progress",
            JobEvent::Completed { .. } => "job.completed",
            JobEvent::Failed { .. } => "job.failed",
        }
    }
}

/// Cursor-paginated list page (api-spec §1: no offset pagination anywhere).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Page<T> {
    /// Items in this page.
    pub data: Vec<T>,
    /// Cursor for the next page, when more remain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

// ---------------------------------------------------------------------------
// sessions (sync lifecycle; full action language in browser-sessions-spec)
// ---------------------------------------------------------------------------

/// `session.create` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CreateSessionRequest {
    /// Named persistent profile, when resuming or creating one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Page budget for this session, when bounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_pages: Option<u32>,
}

/// A live browser session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SessionInfo {
    /// Session identifier.
    pub id: String,
    /// Browser engine kind in use (e.g. `"chromium-cdp"`).
    pub browser_kind: String,
    /// Creation timestamp (RFC 3339 UTC).
    pub created_at: String,
}

/// One interactive session action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionAction {
    /// Navigate to `url`.
    Navigate {
        /// Target URL.
        url: String,
    },
    /// Click `selector`.
    Click {
        /// CSS selector.
        selector: String,
    },
    /// Fill `selector` with `text`.
    Fill {
        /// CSS selector.
        selector: String,
        /// Text to fill.
        text: String,
    },
    /// Wait for `selector`.
    WaitFor {
        /// CSS selector.
        selector: String,
    },
    /// Extract the current page (Markdown/extraction per session options).
    Extract {},
    /// Capture a screenshot blob.
    Screenshot {},
    /// Evaluate JavaScript (requires the `session:evaluate` grant scope).
    Evaluate {
        /// Script source.
        script: String,
    },
}

/// `session.act` request: ordered actions, executed in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SessionActRequest {
    /// Actions to run in order.
    pub actions: Vec<SessionAction>,
}

/// Result of one session action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ActionResult {
    /// Action kind that ran (e.g. `"navigate"`).
    pub action: String,
    /// `"ok"` or an error code (api-spec §8).
    pub status: String,
    /// Screenshot blob reference, for screenshot actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_id: Option<String>,
    /// DOM element refs for inspector/agent follow-up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<String>,
}

/// `session.close` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CloseSessionRequest {
    /// Persist profile mutations before closing. Default: `false`.
    #[serde(default)]
    pub save_profile: bool,
}

/// Summary returned when a session closes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SessionSummary {
    /// Session identifier.
    pub id: String,
    /// Actions executed during the session.
    pub actions_run: u32,
    /// Whether the profile was saved.
    pub save_profile: bool,
}

// ---------------------------------------------------------------------------
// artefacts (binary leg of Spike S2)
// ---------------------------------------------------------------------------

/// Reference to a stored binary artefact (screenshot, PDF, HAR…).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ArtifactRef {
    /// Owning snapshot identifier.
    pub snapshot_id: String,
    /// Artefact kind (e.g. `"screenshot"`).
    pub kind: String,
    /// MIME type of the artefact bytes.
    pub content_type: String,
    /// URL the bytes are served from.
    pub url: String,
}

// ---------------------------------------------------------------------------
// platform tier (Phase 2 Batch 1: principals, schedules, datasets,
// monitors, webhooks, recall — FR-28..33, FR-46..48; api-spec §2/§3.5/§4)
// ---------------------------------------------------------------------------

/// Principal identity kind (security-and-compliance §10: the three kinds
/// never merge — there is no implicit escalation between them).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum PrincipalKind {
    /// Interactive local owner (CLI / loopback).
    Owner,
    /// Provisioned agent principal (`nyx mcp --agent <name>`).
    #[default]
    Agent,
    /// Server API-key principal.
    Server,
}

/// Daily budget caps for a principal (`None` = unlimited for that kind;
/// the owner principal is unlimited by default).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Budget {
    /// Maximum pages per day, when bounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_pages_per_day: Option<u64>,
    /// Maximum requests (job submissions + sync ops) per day, when bounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_requests_per_day: Option<u64>,
}

/// A principal (human or agent identity, or the local owner).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Principal {
    /// Principal identifier (`prn_…`).
    pub id: String,
    /// Human-readable unique name.
    pub name: String,
    /// Identity kind.
    pub kind: PrincipalKind,
    /// Granted scopes: base (`scrape`, `crawl`, `extract`, `session`,
    /// `job`, `dataset`, `monitor`) plus grant scopes from
    /// security-and-compliance §10 (`net:private`, `dataset:export`,
    /// `webhook:register`, `admin`, …).
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Daily budget caps.
    #[serde(default)]
    pub budget: Budget,
    /// Creation timestamp (RFC 3339 UTC).
    pub created_at: String,
    /// Whether the principal has been revoked.
    #[serde(default)]
    pub revoked: bool,
}

/// `principal.create` request (admin scope required; owner is implicit
/// and cannot be created through this op).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CreatePrincipalRequest {
    /// Human-readable unique name.
    pub name: String,
    /// Identity kind (`agent` or `server`).
    #[serde(default = "default_principal_kind")]
    pub kind: PrincipalKind,
    /// Requested scopes (grants are never self-authorised by base scopes).
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Requested budget caps.
    #[serde(default)]
    pub budget: Budget,
}

fn default_principal_kind() -> PrincipalKind {
    PrincipalKind::Agent
}

/// Result of principal creation. `api_key` is the plaintext
/// `nyx_<token>` credential, returned **once** at creation: only its
/// argon2id hash is stored, so it cannot be recovered afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CreatedPrincipal {
    /// The created principal.
    pub principal: Principal,
    /// Plaintext API key (`nyx_…`), shown once.
    pub api_key: String,
}

/// A schedule: a cron (or interval, see `nyx-jobs` dual-read) trigger
/// that submits an operation (api-spec §3.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Schedule {
    /// Schedule identifier.
    pub id: String,
    /// Operation id the schedule submits.
    pub op: String,
    /// Operation spec payload.
    pub spec: Value,
    /// Five-field cron expression (empty for legacy interval-only rows).
    #[serde(default)]
    pub cron: String,
    /// Dataset the submitted jobs write to, when bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dataset: Option<String>,
    /// Whether the schedule fires when due.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Next due instant (RFC 3339 UTC), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_due: Option<String>,
    /// Creation timestamp (RFC 3339 UTC).
    pub created_at: String,
}

/// `schedule.create` request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CreateScheduleRequest {
    /// Operation id to submit when due.
    pub op: String,
    /// Operation spec payload.
    #[serde(default)]
    pub spec: Value,
    /// Five-field cron expression.
    pub cron: String,
    /// Dataset the submitted jobs write to, when bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dataset: Option<String>,
}

/// A first-class dataset entity (named append-log, ACL-enforced).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Dataset {
    /// Dataset identifier.
    pub id: String,
    /// Dataset name (unique).
    pub name: String,
    /// Number of items currently in the dataset.
    pub item_count: u64,
    /// Creation timestamp (RFC 3339 UTC).
    pub created_at: String,
    /// Last-update timestamp (RFC 3339 UTC).
    pub updated_at: String,
}

/// Dataset export format (api-spec §3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum DatasetExportFormat {
    /// JSON Lines.
    Jsonl,
    /// Comma-separated values.
    Csv,
    /// Apache Parquet.
    Parquet,
}

/// `dataset.export` request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct DatasetExportRequest {
    /// Target format.
    #[serde(default)]
    pub format: DatasetExportFormat,
}

impl Default for DatasetExportFormat {
    fn default() -> Self {
        DatasetExportFormat::Jsonl
    }
}

/// `dataset.reprocess` request (FR-46, api-spec §3.5):
/// `{schema?, recipe?, pipeline_version?, strategy?}` — offline re-run
/// over the dataset's existing snapshots into a new dataset version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ReprocessRequest {
    /// JSON Schema (draft 2020-12) for the new extraction, when changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
    /// Recipe identifier to re-apply, when not supplying a schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe_id: Option<String>,
    /// Pipeline version to re-run under (defaults to current).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline_version: Option<String>,
    /// Extraction strategy. Default: `auto`.
    #[serde(default = "default_strategy")]
    pub strategy: String,
}

fn default_monitor_threshold() -> u32 {
    3
}

/// A monitor: change watching over targets (FR-32).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Monitor {
    /// Monitor identifier.
    pub id: String,
    /// Watched URLs (or a dataset reference, resolved by the service).
    pub targets: Vec<String>,
    /// SimHash distance threshold; a change fires when distance >
    /// threshold (default 3).
    #[serde(default = "default_monitor_threshold")]
    pub threshold: u32,
    /// Webhook registration notified on change, when configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_id: Option<String>,
    /// Whether the monitor is enabled.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Creation timestamp (RFC 3339 UTC).
    pub created_at: String,
}

/// `monitor.create` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CreateMonitorRequest {
    /// Watched URLs.
    pub targets: Vec<String>,
    /// SimHash threshold. Default: 3.
    #[serde(default = "default_monitor_threshold")]
    pub threshold: u32,
    /// Webhook registration notified on change, when configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_id: Option<String>,
}

/// One detected change (structured diff event, FR-32).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct DiffEvent {
    /// Diff identifier.
    pub id: String,
    /// Owning monitor.
    pub monitor_id: String,
    /// Changed URL.
    pub url: String,
    /// Snapshot before the change.
    pub snapshot_before: String,
    /// Snapshot after the change.
    pub snapshot_after: String,
    /// SimHash hamming distance between the two snapshots.
    pub simhash_distance: u32,
    /// Detection timestamp (RFC 3339 UTC).
    pub created_at: String,
}

/// A registered HTTPS webhook (api-spec §3.5). The registration secret is
/// write-only: it is accepted at creation and never returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct WebhookRegistration {
    /// Webhook identifier.
    pub id: String,
    /// HTTPS delivery URL.
    pub url: String,
    /// Subscribed event names (api-spec §7 catalog).
    pub events: Vec<String>,
    /// Creation timestamp (RFC 3339 UTC).
    pub created_at: String,
    /// Whether delivery is enabled (false once dead-lettered/exhausted).
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// `webhook.register` request (`webhook:register` scope required).
/// `secret` is write-only: used as the HMAC signing key, never echoed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CreateWebhookRequest {
    /// HTTPS delivery URL.
    pub url: String,
    /// Subscribed event names.
    #[serde(default)]
    pub events: Vec<String>,
    /// Shared HMAC secret (write-only; hashed at rest in Batch 1 schema,
    /// delivery signing reconciled in Batch 3 — see nyx-store).
    pub secret: String,
}

fn default_recall_limit() -> u32 {
    20
}

/// `recall` request (FR-47, api-spec §3.5): synchronous search over the
/// caller's **own** snapshot/dataset corpus — never a web search.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct RecallRequest {
    /// Free-text query.
    pub query: String,
    /// Maximum hits to return. Default: 20.
    #[serde(default = "default_recall_limit")]
    pub limit: u32,
    /// Cursor from a previous `RecallResult`, when paging.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// One recall hit: a cited chunk from the caller's own corpus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct RecallHit {
    /// Content-addressed snapshot the chunk came from.
    pub snapshot_id: String,
    /// URL the snapshot was fetched from.
    pub url: String,
    /// Ranking score (BM25/FTS-class; higher is more relevant).
    pub score: f64,
    /// Matching text snippet (page-derived:
    /// `source_trust: untrusted_web_content` applies).
    pub snippet: String,
}

/// `recall` result page (api-spec §3.5 cursor page shape).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RecallResult {
    /// Ranked hits.
    #[serde(default)]
    pub hits: Vec<RecallHit>,
    /// Cursor for the next page, when more remain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

// ---------------------------------------------------------------------------
// errors (api-spec §8: one shape everywhere)
// ---------------------------------------------------------------------------

/// The single error envelope for REST, MCP tool errors, and CLI rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ErrorBody {
    /// Error detail.
    pub error: ErrorDetail,
}

/// Error detail fields (api-spec §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ErrorDetail {
    /// Canonical error code (e.g. `"configuration_required"`).
    pub code: String,
    /// Human-readable message.
    pub message: String,
    /// Actionable hint, when one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Operation that produced the error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    /// Request identifier for log correlation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Whether retrying may succeed.
    pub retryable: bool,
    /// HTTP status this error maps to on REST (503 for
    /// `configuration_required`, 422 for session failures, …).
    pub status: u16,
}

impl ErrorDetail {
    /// Build a detail with the given code, message, and HTTP status.
    pub fn new(code: &str, message: &str, status: u16) -> Self {
        ErrorDetail {
            code: code.to_string(),
            message: message.to_string(),
            hint: None,
            op: None,
            request_id: None,
            retryable: false,
            status,
        }
    }

    /// The `configuration_required` error (HTTP 503) returned by optional
    /// ops (`answer`, `search`) until configured — always advertised,
    /// never hidden (api-spec §2).
    pub fn configuration_required(op: &str, what: &str) -> Self {
        let mut detail = ErrorDetail::new(
            "configuration_required",
            &format!("Operation '{op}' requires configuration: {what}."),
            503,
        );
        detail.op = Some(op.to_string());
        detail.hint = Some(format!(
            "Configure {what} in nyx.toml or via `nyx config set`."
        ));
        detail
    }
}

impl ErrorBody {
    /// Wrap a detail in the envelope.
    pub fn new(detail: ErrorDetail) -> Self {
        ErrorBody { error: detail }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrape_request_defaults() {
        let req: ScrapeRequest = serde_json::from_str(r#"{"url":"https://example.com"}"#).unwrap();
        assert_eq!(req.formats, vec![OutputFormat::Markdown]);
        assert_eq!(req.render, RenderMode::Auto);
        assert!(req.only_main_content);
        assert_eq!(req.cache, CacheMode::Revalidate);
        assert!(req.respect_robots);
        assert_eq!(req.timeout_ms, 20_000);
    }

    #[test]
    fn error_envelope_shape() {
        let body = ErrorBody::new(ErrorDetail::configuration_required(
            "answer",
            "an LLM provider",
        ));
        let json = serde_json::to_value(&body).unwrap();
        assert_eq!(json["error"]["code"], "configuration_required");
        assert_eq!(json["error"]["status"], 503);
    }

    #[test]
    fn platform_types_serde_shapes() {
        let p: Principal = serde_json::from_str(
            r#"{"id":"prn_1","name":"agent-a","kind":"agent","scopes":["job"],"budget":{"max_pages_per_day":100},"created_at":"2026-12-15T00:00:00Z"}"#,
        )
        .unwrap();
        assert_eq!(p.kind, PrincipalKind::Agent);
        assert_eq!(p.budget.max_pages_per_day, Some(100));
        assert_eq!(p.budget.max_requests_per_day, None);
        assert!(!p.revoked);

        let s: Schedule = serde_json::from_str(
            r#"{"id":"sch_1","op":"crawl","spec":{},"cron":"0 9 * * *","created_at":"2026-12-15T00:00:00Z"}"#,
        )
        .unwrap();
        assert!(s.enabled);
        assert_eq!(s.next_due, None);

        let w: CreateWebhookRequest =
            serde_json::from_str(r#"{"url":"https://example.com/hook","secret":"s3cr3t"}"#)
                .unwrap();
        assert_eq!(w.secret, "s3cr3t");
        // The registration type has no secret field: serialisation can
        // never echo one back.
        let reg = WebhookRegistration {
            id: "wh_1".into(),
            url: w.url.clone(),
            events: w.events.clone(),
            created_at: "2026-12-15T00:00:00Z".into(),
            enabled: true,
        };
        let json = serde_json::to_value(&reg).unwrap();
        assert!(json.get("secret").is_none());

        let r: RecallRequest = serde_json::from_str(r#"{"query":"pricing"}"#).unwrap();
        assert_eq!(r.limit, 20);
        assert_eq!(r.cursor, None);

        let rp: ReprocessRequest = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(rp.strategy, "auto");
        assert_eq!(rp.recipe_id, None);

        let m: CreateMonitorRequest =
            serde_json::from_str(r#"{"targets":["https://example.com"]}"#).unwrap();
        assert_eq!(m.threshold, 3);

        let e: DatasetExportRequest = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(e.format, DatasetExportFormat::Jsonl);
    }

    #[test]
    fn job_event_sse_names() {
        assert_eq!(
            JobEvent::Completed {
                job_id: "job_1".into(),
                state: JobState::Completed,
                pages: 3,
                duration_s: 1.5,
            }
            .sse_name(),
            "job.completed"
        );
    }
}
