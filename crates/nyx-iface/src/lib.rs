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
    /// Pinned recipe hash (`sha256:…`) when the `heuristic` rung
    /// applied a recipe (Batch 3). Additive: absent for every
    /// non-recipe strategy; enters the determinism inputs
    /// (same snapshot + options incl. `recipe_hash` ⇒ same bytes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe_hash: Option<String>,
    /// LLM model that produced the record (Batch 4 `llm:` rung;
    /// absent for deterministic strategies). Such records are
    /// excluded from determinism claims.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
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

/// Typed navigate request for the session runtime (architecture §1.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct NavigateRequest {
    /// Target URL.
    pub url: String,
    /// Per-navigation timeout override in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u32>,
}

/// Outcome of a typed navigation (final URL after redirects + epoch).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct NavigateOutcome {
    /// Committed URL after redirects.
    pub final_url: String,
    /// Navigation epoch after this navigation (ref invalidation key).
    pub navigation_epoch: u64,
}

/// Per-session budget caps (data-model §2.1). `None` fields are clamped
/// by the owning principal's ceilings at create-time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SessionBudget {
    /// Maximum navigations (pages) in this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<u32>,
    /// Maximum active minutes in this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
}

/// Session lifecycle state (architecture §1.6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// Browser attached; actions execute.
    #[default]
    Active,
    /// Idle beyond the idle TTL; the next act auto-resumes it.
    Paused,
    /// Browser died; recovery is attempted by the host.
    Crashed,
    /// Unrecoverable failure; artefacts preserved.
    Failed,
    /// Closing in progress.
    Closing,
    /// Terminal.
    Closed,
}

impl SessionState {
    /// Stable wire/storage string.
    pub fn as_str(&self) -> &'static str {
        match self {
            SessionState::Active => "active",
            SessionState::Paused => "paused",
            SessionState::Crashed => "crashed",
            SessionState::Failed => "failed",
            SessionState::Closing => "closing",
            SessionState::Closed => "closed",
        }
    }

    /// Parse a stored state string (unknown strings read as `Failed` so a
    /// corrupt row can never resurrect as actionable).
    /// Stored-string parser (named `from_stored` to avoid confusion
    /// with the standard `FromStr` trait method — clippy agrees).
    pub fn from_stored(s: &str) -> Self {
        match s {
            "active" => SessionState::Active,
            "paused" => SessionState::Paused,
            "crashed" => SessionState::Crashed,
            "closing" => SessionState::Closing,
            "closed" => SessionState::Closed,
            _ => SessionState::Failed,
        }
    }
}

/// `session.create` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CreateSessionRequest {
    /// Named persistent profile, when resuming or creating one.
    /// Mounting one requires the `profile:mount` grant (Batch 2 class;
    /// denied fail-closed until the vault lands).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Page budget for this session, when bounded (legacy alias of
    /// `budget.pages`; kept for additive wire compatibility).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_pages: Option<u32>,
    /// Per-session budget caps (Phase 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<SessionBudget>,
    /// Adapter/engine name; default `"chromium"`. Unknown engines are
    /// refused `configuration_required` (503), never silently mapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// External CDP endpoint to attach to instead of launching
    /// (owner allow-list + `session:cdp`, authenticated `wss://`
    /// off-loopback; FR-21, architecture §1.7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdp_endpoint: Option<String>,
    /// Idle TTL override in seconds (clamped to principal ceilings).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_ttl_s: Option<u64>,
    /// Hard TTL override in seconds (clamped to principal ceilings).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hard_ttl_s: Option<u64>,
    /// Persist profile mutations on close. Default: `false`.
    #[serde(default)]
    pub save_profile_on_close: bool,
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
    /// Lifecycle state (Phase 3; defaults `active` for older payloads).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<SessionState>,
    /// Owning principal id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_id: Option<String>,
    /// Mounted profile id, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    /// Adapter/engine name in use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// Idle-expiry timestamp (RFC 3339 UTC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// Page-derived content trust label (always `untrusted_web_content`
    /// for session payloads carrying page data).
    #[serde(default = "default_source_trust")]
    pub source_trust: String,
}

/// How an element target is specified (resolution priority in
/// architecture §1.3: ref → css/xpath → text → aria → coord).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// CSS selector.
    Css {
        /// CSS selector string.
        selector: String,
    },
    /// XPath expression.
    Xpath {
        /// XPath expression.
        expr: String,
    },
    /// Indexed element ref from the last dump for this session
    /// (e.g. `"n12"`); fingerprint-checked before use, never a
    /// browser handle (§1.4).
    Ref {
        /// Dump-local ref id.
        ref_id: String,
    },
    /// Visible-text match (exact when `exact`, else substring).
    Text {
        /// Text to match.
        text: String,
        /// Exact-match flag.
        #[serde(default)]
        exact: bool,
    },
    /// ARIA role + accessible name (subset match, first in dump order).
    Aria {
        /// ARIA role (e.g. `"button"`).
        role: String,
        /// Accessible name substring.
        name: String,
    },
    /// Viewport coordinates in CSS pixels (coord-mode clicks only).
    Coord {
        /// Viewport x.
        x: f64,
        /// Viewport y.
        y: f64,
    },
}

/// Click dispatch mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ClickMode {
    /// Trusted-input click on the resolved element (default).
    #[default]
    Dom,
    /// Trusted-input click at viewport coordinates.
    Coord,
}

/// Value source for a `fill` action. Secrets never travel in results,
/// logs, or the ActionLog (redacted before hashing/storing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FillValue {
    /// Literal text (non-secret fills; audit-redacted in logs).
    Text {
        /// Literal text.
        text: String,
    },
    /// `${VAR}` environment substitution resolved by the session host
    /// at runtime; arbitrary names require the `env:use` grant.
    Env {
        /// Environment variable name.
        var: String,
    },
    /// Vault credential reference (`alias`/`key` only — never a value).
    /// Batch 2 class: denied fail-closed until the vault lands.
    Credential {
        /// Credential alias.
        alias: String,
        /// Key within the alias record.
        key: String,
    },
}

/// Choice for a `select` action on a `<select>` element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SelectChoice {
    /// Match by option `value`.
    Value {
        /// Option value.
        value: String,
    },
    /// Match by visible label.
    Label {
        /// Option label.
        label: String,
    },
    /// Match by (0-based) option index.
    Index {
        /// Option index.
        index: usize,
    },
}

/// Scroll destination.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScrollSpec {
    /// Scroll to the top of the page.
    Top,
    /// Scroll to the bottom of the page.
    Bottom,
    /// Scroll the target into view.
    Target {
        /// Target element.
        target: Target,
    },
    /// Scroll by a pixel amount (`dy` vertical, `dx` horizontal).
    Amount {
        /// CSS pixels.
        dx: f64,
        /// CSS pixels.
        dy: f64,
    },
}

/// What `wait_for` waits for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WaitSpec {
    /// Element matches the target.
    Selector {
        /// Target element.
        target: Target,
    },
    /// Page text contains the needle.
    Text {
        /// Text to wait for.
        text: String,
    },
    /// URL contains the needle.
    Url {
        /// URL substring.
        contains: String,
    },
    /// Fixed delay in milliseconds.
    Sleep {
        /// Delay.
        ms: u64,
    },
}

/// Condition for an `assert` action (failure hard-stops a script batch;
/// the session itself stays resumable).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssertCondition {
    /// Target is visible.
    SelectorVisible {
        /// Target element.
        target: Target,
    },
    /// Page text contains the needle.
    TextPresent {
        /// Text that must be present.
        text: String,
    },
    /// Committed URL contains the needle.
    UrlContains {
        /// URL substring.
        contains: String,
    },
}

/// One interactive-element dump entry (`ElementDump`, architecture
/// §1.4). Refs are session-scoped logical ids (`n<index>` in this
/// dump), never browser handles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ElementRef {
    /// Dump-local ref id (`"n12"`).
    pub ref_id: String,
    /// Tag name (lowercase).
    pub tag: String,
    /// ARIA role, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Accessible name / label (≤200 chars).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Visible text snippet (≤200 chars, whitespace-collapsed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// `<input type=…>` when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_type: Option<String>,
    /// Whether the element is enabled.
    pub enabled: bool,
    /// Whether the element is visible.
    pub visible: bool,
    /// sha256 fingerprint over (tag, role, name, ordinal path) that a
    /// later `ref:` action must match before acting.
    pub fingerprint: String,
}

/// Deterministic interactive-element dump for the current page.
/// Labelled page-derived data (`source_trust` applies to the envelope).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ElementDump {
    /// Filter-definition version; bumps when the interactive filter changes.
    pub dump_version: u32,
    /// Per-session monotonic navigation epoch this dump belongs to.
    pub navigation_epoch: u64,
    /// URL the dump was taken at.
    pub url: String,
    /// Interactive elements in document order (capped at 500).
    pub elements: Vec<ElementRef>,
    /// True when the interactive set exceeded the cap and was truncated.
    #[serde(default)]
    pub dump_truncated: bool,
}

/// One cookie in a profile storage-state snapshot (Batch 2). Cookie
/// values can carry session tokens: values live only inside sealed
/// profile state at rest and are never logged by the session layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CookieRecord {
    /// Cookie name.
    pub name: String,
    /// Cookie value.
    pub value: String,
    /// Cookie domain.
    pub domain: String,
    /// Cookie path.
    pub path: String,
    /// Expiry (unix seconds), when persistent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<f64>,
    /// HttpOnly flag.
    #[serde(default)]
    pub http_only: bool,
    /// Secure flag.
    #[serde(default)]
    pub secure: bool,
    /// SameSite attribute (`"Lax"` | `"Strict"` | `"None"`), when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_site: Option<String>,
}

/// One localStorage entry in a profile storage-state snapshot,
/// scoped to its exact origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct LocalStorageEntry {
    /// Exact origin (`scheme://host[:port]`) the entry belongs to.
    pub origin: String,
    /// Storage key.
    pub key: String,
    /// Storage value.
    pub value: String,
}

/// Sealed profile snapshot payload (Batch 2 claim boundary:
/// cookie plus localStorage restore only; IndexedDB is
/// experimental-only and is **not** part of this shape). Export
/// captures all cookies plus the localStorage of the current origin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct StorageState {
    /// Snapshot format version (1).
    pub version: u32,
    /// Cookies across all domains in the browser context.
    #[serde(default)]
    pub cookies: Vec<CookieRecord>,
    /// localStorage entries (current origin at export time).
    #[serde(default)]
    pub local_storage: Vec<LocalStorageEntry>,
}

/// One interactive session action.
///
/// Legacy wire shapes stay valid: `Click{selector}` / `Fill{selector,
/// text}` / `WaitFor{selector}` / `Extract{}` / `Screenshot{}` are
/// reinterpreted as the typed forms with `Target::Css` targets
/// (documented migration; the new fields are all defaulted/optional).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionAction {
    /// Navigate to `url`.
    Navigate {
        /// Target URL.
        url: String,
        /// Per-action timeout override in milliseconds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u32>,
    },
    /// Click a target element.
    Click {
        /// Target element (absent in legacy payloads → CSS target).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<Target>,
        /// Legacy CSS selector (pre-Phase-3 payloads).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        /// Dispatch mode.
        #[serde(default)]
        mode: ClickMode,
    },
    /// Fill a target element.
    Fill {
        /// Target element (absent in legacy payloads → CSS target).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<Target>,
        /// Legacy CSS selector (pre-Phase-3 payloads).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        /// Value to fill (legacy `text` maps to `FillValue::Text`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<FillValue>,
        /// Legacy literal text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// Type text into a target with an optional human-rate interval
    /// (compatibility option; no stealth claim is made anywhere).
    Type {
        /// Target element.
        target: Target,
        /// Text to type.
        text: String,
        /// Inter-key delay in milliseconds.
        #[serde(default)]
        interval_ms: u32,
    },
    /// Choose an option in a `<select>`.
    Select {
        /// Target element.
        target: Target,
        /// Option to choose.
        choice: SelectChoice,
    },
    /// Hover a target element.
    Hover {
        /// Target element.
        target: Target,
    },
    /// Scroll the page.
    Scroll {
        /// Scroll destination.
        to: ScrollSpec,
        /// Target element in legacy `{to: "<selector>"}` payloads is not
        /// produced by current surfaces; kept off the typed path.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        _unused: Option<String>,
    },
    /// Press a named key (e.g. `"Enter"`, `"Escape"`).
    PressKey {
        /// Key name.
        key: String,
        /// Modifier names (`"alt"`, `"ctrl"`, `"meta"`, `"shift"`).
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Wait for a condition.
    WaitFor {
        /// Target element in legacy payloads (CSS selector).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        /// Typed wait spec (Phase 3).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spec: Option<WaitSpec>,
        /// Timeout override in milliseconds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u32>,
    },
    /// Extract the current page.
    Extract {
        /// Optional JSON Schema for structured extraction.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schema: Option<Value>,
        /// Ladder strategy (default `"auto"`).
        #[serde(default = "default_strategy")]
        strategy: String,
        /// Dataset to append the snapshot item into, when requested.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into_dataset: Option<String>,
    },
    /// Capture a screenshot.
    Screenshot {
        /// Full-page capture when true.
        #[serde(default)]
        full: bool,
        /// Image format (`"png"` | `"jpeg"`).
        #[serde(default = "default_screenshot_format")]
        format: String,
        /// Optional clip target.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<Target>,
    },
    /// Evaluate JavaScript (requires the `session:evaluate` grant
    /// scope; consequential class — see architecture §2).
    Evaluate {
        /// Script source (hashed for audit/ActionLog, never stored).
        script: String,
    },
    /// Fill from a vault credential lease (Batch 2 class; denied
    /// fail-closed until the vault lands).
    FillCredential {
        /// Target element.
        target: Target,
        /// Credential alias.
        alias: String,
        /// Key within the record.
        key: String,
    },
    /// Assert a condition (hard stop on failure).
    Assert {
        /// Condition that must hold.
        condition: AssertCondition,
    },
    /// Recording checkpoint marker (replay boundary).
    Checkpoint {},
    /// Return the current interactive dump without acting.
    List {
        /// Interactive-only filter (default true).
        #[serde(default = "default_true")]
        interactive_only: bool,
    },
}

fn default_screenshot_format() -> String {
    "png".to_string()
}

impl SessionAction {
    /// Stable action-kind name used in audit rows, the ActionLog, and
    /// `ActionResult::action`.
    pub fn kind(&self) -> &'static str {
        match self {
            SessionAction::Navigate { .. } => "navigate",
            SessionAction::Click { .. } => "click",
            SessionAction::Fill { .. } => "fill",
            SessionAction::Type { .. } => "type",
            SessionAction::Select { .. } => "select",
            SessionAction::Hover { .. } => "hover",
            SessionAction::Scroll { .. } => "scroll",
            SessionAction::PressKey { .. } => "press_key",
            SessionAction::WaitFor { .. } => "wait_for",
            SessionAction::Extract { .. } => "extract",
            SessionAction::Screenshot { .. } => "screenshot",
            SessionAction::Evaluate { .. } => "evaluate",
            SessionAction::FillCredential { .. } => "fill_credential",
            SessionAction::Assert { .. } => "assert",
            SessionAction::Checkpoint { .. } => "checkpoint",
            SessionAction::List { .. } => "list",
        }
    }

    /// The `session:evaluate` consequential class, by kind.
    pub fn is_consequential_evaluate(&self) -> bool {
        matches!(self, SessionAction::Evaluate { .. })
    }

    /// Page-consuming actions for the per-session `budget.pages` cap
    /// (Phase 3 Batch 2 entry condition E1): actions that load a page
    /// or capture/run against a page snapshot — `navigate`, `extract`,
    /// `screenshot`, `evaluate`. A successful page-consuming action
    /// consumes one page of budget; denied or failed attempts consume
    /// none. All other actions (list/click/fill/type/select/hover/
    /// scroll/press_key/wait_for/assert/checkpoint/fill_credential)
    /// operate on the already-loaded page and do not consume pages.
    pub fn is_page_consuming(&self) -> bool {
        matches!(
            self,
            SessionAction::Navigate { .. }
                | SessionAction::Extract { .. }
                | SessionAction::Screenshot { .. }
                | SessionAction::Evaluate { .. }
        )
    }

    /// The Batch-2 credential consequential class (`credential:use`).
    pub fn is_credential_class(&self) -> bool {
        matches!(self, SessionAction::FillCredential { .. })
            || matches!(
                self,
                SessionAction::Fill {
                    value: Some(FillValue::Credential { .. }),
                    ..
                }
            )
    }
}

/// `session.act` request: ordered actions, executed in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct SessionActRequest {
    /// Session identifier (REST carries it in the path; MCP/CLI here).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Actions to run in order.
    pub actions: Vec<SessionAction>,
    /// Batch failure policy (`"stop"` default | `"continue"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_failure: Option<String>,
}

/// Result of one session action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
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
    /// Wall-clock action duration in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    /// Committed URL after the action, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_url: Option<String>,
    /// Content-addressed snapshot id created by this action (R9
    /// attribution: every session-created snapshot is bound to its
    /// session + principal in the store).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    /// Interactive dump (list actions and failure hints).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dump: Option<ElementDump>,
    /// Action payload (evaluate result / extraction records).
    /// Page-derived data: labelled `untrusted_web_content` by the
    /// envelope; never an instruction channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// Typed error detail for failures (never bare strings).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorDetail>,
    /// Page-derived content trust label.
    #[serde(default = "default_source_trust")]
    pub source_trust: String,
}

impl ActionResult {
    /// Successful result for `kind`.
    pub fn ok(kind: &str) -> Self {
        ActionResult {
            action: kind.to_string(),
            status: "ok".to_string(),
            screenshot_id: None,
            refs: Vec::new(),
            elapsed_ms: None,
            final_url: None,
            snapshot_id: None,
            dump: None,
            value: None,
            error: None,
            source_trust: SOURCE_TRUST.to_string(),
        }
    }

    /// Failed result carrying a typed error detail; `status` mirrors
    /// the error code.
    pub fn failed(kind: &str, error: ErrorDetail) -> Self {
        let mut result = ActionResult::ok(kind);
        result.status = error.code.clone();
        result.error = Some(error);
        result
    }
}

/// `session.close` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct CloseSessionRequest {
    /// Persist profile mutations before closing. Default: `false`.
    #[serde(default)]
    pub save_profile: bool,
}

/// Response of `POST /v1/sessions/{id}/view-ticket` (Batch 5,
/// architecture §6.1): a short-lived single-use ticket authorising
/// one WebSocket live-view connection. The ticket travels only over
/// the authenticated ticket-issue response and the WS handshake
/// (`Authorization: Bearer` preferred, `Sec-WebSocket-Protocol`
/// fallback) — never in a URL, never logged, never persisted (the
/// server stores only its sha256, in host memory, 60 s TTL).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ViewTicketIssue {
    /// Single-use view ticket (32 random bytes, hex-encoded).
    pub ticket: String,
    /// WebSocket URL template for the view socket (same-origin,
    /// path-only — the ticket is never placed in it).
    pub ws_url: String,
    /// Ticket expiry (RFC 3339 UTC).
    pub expires_at: String,
}

/// Current input-owner lease for a session (Batch 5, architecture
/// §6.2): exactly one owner at a time — `agent` (default) or the
/// `human` principal holding the HITL takeover lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct InputOwnerInfo {
    /// `"agent"` or `"human"`.
    pub owner: String,
    /// Holding principal id when `owner == "human"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_id: Option<String>,
    /// Lease acquisition instant (RFC 3339 UTC) when held by a human.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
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
    /// Maximum LLM calls per day (`llm_calls_per_day`, Batch 4),
    /// when bounded. Additive: absent on pre-Batch 4 principals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_calls_per_day: Option<u64>,
    /// Maximum LLM tokens per day (provider-reported, Batch 4),
    /// when bounded. Estimates reserve against this cap pre-flight;
    /// reported actuals settle it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_tokens_per_day: Option<u64>,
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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum DatasetExportFormat {
    /// JSON Lines.
    #[default]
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

/// `answer` request (FR-19, Batch 4): a question over the
/// caller's **own** snapshots (plus an optional single URL
/// resolved against the caller's corpus, or a dataset whose
/// items supply the snapshots). Foreign or unknown snapshot
/// references surface as not-found, never as another principal's
/// content.
///
/// `deny_unknown_fields` is load-bearing: there is deliberately
/// no key/provider/model field — LLM configuration comes only
/// from operator config (`nyx.toml [llm]` / `NYX_LLM_*` env), so a
/// request carrying e.g. `api_key` is rejected at parse, by
/// construction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct AnswerRequest {
    /// Question to answer from the supplied pages.
    pub question: String,
    /// Snapshot ids (own-corpus only; Phase 2 MF-2 scoping).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snapshot_ids: Vec<String>,
    /// Optional single source URL, resolved against snapshots in
    /// the caller's corpus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Optional dataset whose items supply the source snapshots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dataset: Option<String>,
}

/// One validated citation in an answer: the `[n]` marker was
/// checked against the retrieved chunk set before shipping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Citation {
    /// Marker number as it appears in the answer text (`[n]`).
    pub n: u32,
    /// Snapshot the cited chunk came from.
    pub snapshot_id: String,
    /// URL of that snapshot.
    pub url: String,
    /// Chunk anchor: `chunk-<index>@<start_char>-<end_char>`
    /// within the snapshot's extracted text.
    pub chunk_anchor: String,
}

/// Token accounting for one `answer`/LLM step (FR-17): reported
/// figures are provider-reported and authoritative; `reported`
/// false means the provider returned no usage and the figures
/// are `None` (never silently estimated-as-actual).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct LlmUsageSummary {
    /// Provider id (`openai-compat` | `ollama` | …).
    pub provider: String,
    /// Model that produced the completion.
    pub model: String,
    /// Provider-reported prompt tokens, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// Provider-reported completion tokens, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    /// Provider-reported total tokens, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    /// True iff usage was provider-reported.
    pub reported: bool,
    /// Pre-flight estimate reserved for the call (planning only).
    pub estimated_tokens: u64,
}

/// `answer` result (architecture §5.3): markdown answer text with
/// validated `[n]` citations, or a refusal (`refused: true`, the
/// fixed "not found in these pages" text — a 200 data result,
/// never confabulation, and no LLM call was made).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct AnswerResult {
    /// Answer markdown (unresolved `[n]` markers stripped).
    pub answer: String,
    /// Validated citations, in first-appearance order.
    #[serde(default)]
    pub citations: Vec<Citation>,
    /// Count of unresolved `[n]` markers stripped post-generation.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub citations_dropped: u64,
    /// True when retrieval found insufficient evidence; `answer`
    /// is the fixed refusal text and no LLM call was made.
    #[serde(default)]
    pub refused: bool,
    /// Always `untrusted_web_content`: page-derived text is data,
    /// never authority.
    pub source_trust: String,
    /// True when an LLM call was made for this answer.
    #[serde(default)]
    pub llm_used: bool,
    /// Token accounting for the call, when one was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_usage: Option<LlmUsageSummary>,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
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
