//! `nyx-store` — storage traits and backends (Phase 1 SQLite spike S1;
//! Phase 2 adds Postgres/S3 behind the same operations).
//!
//! **Spike S1 (Phase 1 entry gate)** implements and proves the
//! storage/execution ownership model from `data-model.md` §6 on SQLite:
//! no process file-lock (WAL arbitrates), per-process serialised writers,
//! bounded `SQLITE_BUSY` retry, atomic job claims with lease/fencing
//! columns, a scheduler lease so only one personality fires schedules,
//! and idempotent dataset appends that survive `kill -9`
//! (`docs/phase1/spike-s1-plan.md`). There is deliberately **no** file-lock
//! single-writer model and **no** `--no-lock` blob mode.
//!
//! All lease/time parameters are explicit unix-second `now` values so
//! behaviour is deterministic under test; production callers pass
//! [`now_unix`]. Times are stored as INTEGER unix seconds in the spike
//! schema (Phase 1 proper uses RFC 3339 TEXT per data-model).
//!
//! **v0 expansion (Phase 1 batch 1)** keeps the S1 API intact and adds a
//! versioned schema (`schema_migrations`: v1 spike tables, then v2 crawl
//! tables), a content-addressed blob store under `<db_dir>/blobs/`
//! (write-if-absent, DB row inserted only after the blob file lands —
//! data-model §4.4), and durable frontier operations following the same
//! S1 patterns (per-process write lock, busy-retry, guarded `UPDATE`),
//! which is what makes crawl resume-after-stop/crash safe.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub mod blob;
pub mod config;
pub mod pg;

pub use blob::{AnyBlobStore, BlobStore, LocalBlobStore, S3BlobStore, S3Config};
pub use config::{
    blob_backend_kind_from_value, connect_backend, database_kind_for_url, sqlite_path_from_url,
    BackendConfig, BlobBackendKind, DatabaseKind,
};
pub use pg::PgStore;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, SqlitePool};

/// Default SQLite busy timeout in milliseconds (production `connect`).
pub const DEFAULT_BUSY_TIMEOUT_MS: u64 = 5_000;

/// Default bounded `SQLITE_BUSY` retry budget (retries after the first
/// attempt) used by production `connect`.
pub const DEFAULT_MAX_RETRIES: u32 = 5;

/// Theoretical worst-case wait for one write under permanent contention:
/// `(retries + 1)` busy-timeout waits (one per attempt, inside SQLite)
/// plus the exponential backoffs between attempts (25ms << min(attempt, 4)
/// for attempt 0..retries). At production defaults this is
/// 6 × 5,000ms + (25+50+100+200+400)ms = **30,775ms** — recorded in
/// `docs/phase1/spike-s1-plan.md` as the S1 busy-bound number.
pub const fn worst_case_busy_wait_ms(busy_timeout_ms: u64, max_retries: u32) -> u64 {
    let mut total = (max_retries as u64 + 1) * busy_timeout_ms;
    let mut attempt = 0u32;
    while attempt < max_retries {
        let shift = if attempt < 4 { attempt } else { 4 };
        total += 25u64 << shift;
        attempt += 1;
    }
    total
}

/// Current unix time in seconds (0 before epoch / on clock failure).
pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Errors surfaced by the store. `Busy` is the retryable `storage_busy`
/// of api-spec §8 (`status` mapping happens at the surface layer).
#[derive(Debug)]
pub enum StoreError {
    /// Underlying database error (non-busy).
    Sqlx(sqlx::Error),
    /// `SQLITE_BUSY` persisted past the bounded retry budget.
    Busy,
    /// Caller does not currently hold the scheduler lease.
    LeaseLost,
    /// Blob-store filesystem failure.
    Io(std::io::Error),
    /// Snapshot id is not `sha256:<64 hex chars>`.
    InvalidSnapshotId(String),
    /// Blob backend failure (S3/local io at the blob layer).
    Blob(String),
    /// Caller-supplied data failed validation before any write
    /// (e.g. a recipe artefact off the strategy allowlist).
    InvalidRequest(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Sqlx(e) => write!(f, "store error: {e}"),
            StoreError::Busy => write!(f, "storage busy: retry budget exhausted"),
            StoreError::LeaseLost => write!(f, "scheduler lease not held by caller"),
            StoreError::Io(e) => write!(f, "blob store io error: {e}"),
            StoreError::InvalidSnapshotId(id) => {
                write!(f, "invalid snapshot id (want sha256:<64 hex>): {id}")
            }
            StoreError::Blob(m) => write!(f, "blob store error: {m}"),
            StoreError::InvalidRequest(m) => write!(f, "invalid request: {m}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<sqlx::Error> for StoreError {
    fn from(e: sqlx::Error) -> Self {
        if is_busy(&e) {
            StoreError::Busy
        } else {
            StoreError::Sqlx(e)
        }
    }
}

fn is_busy(e: &sqlx::Error) -> bool {
    match e {
        sqlx::Error::Database(db) => {
            // SQLite 5 (SQLITE_BUSY); Postgres 40001 (serialization
            // failure), 40P01 (deadlock), 55P03 (lock not available).
            let code_busy = db
                .code()
                .map(|c| c == "5" || c == "40001" || c == "40P01" || c == "55P03")
                .unwrap_or(false);
            let msg = db.message().to_lowercase();
            code_busy
                || msg.contains("database is locked")
                || msg.contains("busy")
                || msg.contains("deadlock")
                || msg.contains("serialization")
        }
        _ => false,
    }
}

/// A claimed job: the row transitioned to `running` under `owner`, guarded
/// by `fencing_token` (stale owners cannot complete the job).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobClaim {
    /// Job identifier.
    pub job_id: String,
    /// Fencing token issued with this claim.
    pub fencing_token: i64,
}

/// A claimed frontier URL: transitioned to `fetching` under an owner,
/// guarded by `fencing_token` (stale owners cannot complete it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontierClaim {
    /// Owning crawl job.
    pub job_id: String,
    /// Canonical URL claimed.
    pub url: String,
    /// Depth of the URL in the crawl tree (seeds = 0).
    pub depth: i64,
    /// Attempts made before this claim (0 on first fetch).
    pub attempts: i64,
    /// Fencing token issued with this claim.
    pub fencing_token: i64,
}

/// Outcome recorded by [`Store::complete_frontier`] for a claim.
#[derive(Debug, Clone, PartialEq)]
pub enum FrontierOutcome {
    /// Page fetched and stored.
    Success {
        /// HTTP status code.
        status: i64,
        /// URL after redirects.
        final_url: String,
        /// Snapshot id from `put_snapshot`, when a body was stored.
        snapshot_id: Option<String>,
        /// SimHash-64 over normalised extracted text (stored bit-cast
        /// to the signed column).
        simhash: u64,
    },
    /// Fetch failed; `retryable` failures requeue with backoff while
    /// attempts < 3, everything else terminates as `failed`.
    Failure {
        /// Machine-readable failure kind (`timeout`, `ssrf_blocked`,
        /// `http_503`, … mapped to api-spec §8 codes by surfaces).
        error_kind: String,
        /// Whether a retry is worthwhile (transport/timeout/5xx).
        retryable: bool,
        /// HTTP status when the failure came with a response.
        status: Option<i64>,
    },
}

/// Frontier row counts per state for one job.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontierCounts {
    /// Queued (claimable when due).
    pub queued: i64,
    /// Currently claimed (`fetching`).
    pub fetching: i64,
    /// Completed successfully.
    pub done: i64,
    /// Terminally failed.
    pub failed: i64,
}

/// Result of [`Store::health`] (missing-blob sweep).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoreHealth {
    /// Total snapshot rows.
    pub snapshot_rows: u64,
    /// Snapshot rows whose blob file is missing on disk.
    pub missing_blobs: u64,
}

/// Outcome of [`StateStore::purge_urls`] (subject erasure, Batch 8):
/// rows deleted per table plus snapshot ids whose rows were deleted
/// because nothing references them any more (orphan blob candidates
/// for the caller's blob-layer trash sweep).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PurgeOutcome {
    /// `pages` rows deleted.
    pub pages: u64,
    /// `dataset_items` rows deleted.
    pub dataset_items: u64,
    /// `frontier` rows deleted.
    pub frontier: u64,
    /// Snapshot ids whose `snapshots` row was deleted (unreferenced).
    pub orphan_snapshot_ids: Vec<String>,
}

/// Budget caps as stored (JSON) — mirrors `nyx_iface::Budget` without
/// the store depending on the interface crate (direction rule).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BudgetRecord {
    /// Maximum pages per day, when bounded.
    pub max_pages_per_day: Option<u64>,
    /// Maximum requests per day, when bounded.
    pub max_requests_per_day: Option<u64>,
    /// Maximum LLM calls per day (Batch 4), when bounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_calls_per_day: Option<u64>,
    /// Maximum LLM tokens per day (Batch 4), when bounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_tokens_per_day: Option<u64>,
}

/// A principal row (Phase 2 v4). `api_key_hash` is the argon2id PHC
/// string; `api_key_lookup_hash` is sha256 of the presented token used
/// only for O(1) lookup (salted argon2 cannot be looked up) — both are
/// hashes, never plaintext. Times are unix seconds (spike schema
/// convention; surfaces format RFC 3339).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrincipalRecord {
    /// Principal identifier (`prn_…`, or `"owner"` for bootstrap).
    pub id: String,
    /// Unique human-readable name.
    pub name: String,
    /// Kind: `owner` | `agent` | `server`.
    pub kind: String,
    /// Granted scopes (base + grants, security §10).
    pub scopes: Vec<String>,
    /// Budget caps.
    pub budget: BudgetRecord,
    /// Argon2id PHC hash of the API key, when one was issued.
    pub api_key_hash: Option<String>,
    /// sha256 lookup hash of the API key token, when issued.
    pub api_key_lookup_hash: Option<String>,
    /// Whether the principal is revoked.
    pub revoked: bool,
    /// Creation time (unix seconds).
    pub created_at: i64,
}

/// A schedule row (v4 dual-read: cron rows carry `cron_expr`, legacy
/// interval rows carry `every_seconds`; at least one is set, and
/// `next_due` is always maintained by the firing layer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleRecord {
    /// Schedule identifier.
    pub id: String,
    /// Operation id submitted when due.
    pub op: String,
    /// Operation spec (JSON text).
    pub spec: String,
    /// Five-field cron expression, when cron-based.
    pub cron_expr: Option<String>,
    /// Interval seconds, when interval-based (legacy rows).
    pub every_seconds: Option<i64>,
    /// Bound dataset name, when any.
    pub dataset: Option<String>,
    /// Whether the schedule fires when due.
    pub enabled: bool,
    /// Next due instant (unix seconds).
    pub next_due: i64,
    /// Creation time (unix seconds; 0 for pre-v4 rows).
    pub created_at: i64,
    /// Creating principal id (schema v6; execution grant derivation
    /// for scheduled jobs — see `nyx-jobs` tick/grant_fetch).
    pub created_by: Option<String>,
}

/// A monitor row (FR-32).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorRecord {
    /// Monitor identifier.
    pub id: String,
    /// Watched URLs.
    pub targets: Vec<String>,
    /// SimHash threshold (fires when distance > threshold).
    pub threshold: u32,
    /// Webhook notified on change, when configured.
    pub webhook_id: Option<String>,
    /// Whether enabled.
    pub enabled: bool,
    /// Creation time (unix seconds).
    pub created_at: i64,
    /// Monitor check interval (seconds; default 3600, v5 additive).
    pub check_interval_secs: i64,
    /// Last check time (unix seconds), when checked.
    pub last_checked_at: Option<i64>,
    /// Last check error, when the most recent check failed.
    pub last_error: Option<String>,
}

/// A diff event row (FR-32).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRecord {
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
    /// SimHash hamming distance.
    pub simhash_distance: u32,
    /// Detection time (unix seconds).
    pub created_at: i64,
}

/// A webhook registration row. `secret_hash` holds the stored secret
/// verifier supplied by the caller (see Batch 3 delivery note).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookRecord {
    /// Webhook identifier.
    pub id: String,
    /// HTTPS delivery URL.
    pub url: String,
    /// Subscribed event names.
    pub events: Vec<String>,
    /// sha256 fingerprint of the secret (display/lookup only).
    pub secret_hash: String,
    /// HMAC signing secret (plaintext, local DB file trust boundary —
    /// security spec is silent on webhook-secret storage; Batch 3
    /// records the tradeoff in docs/phase2. NEVER returned by APIs).
    pub secret: String,
    /// Registration-time entitlement: delivery may target private
    /// hosts (principal held `net:private` at registration).
    pub allow_private: bool,
    /// Whether enabled.
    pub enabled: bool,
    /// Creation time (unix seconds).
    pub created_at: i64,
}

/// An append-only audit row (ids only, never page content).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRecord {
    /// Row id (AUTOINCREMENT).
    pub id: i64,
    /// Acting principal id (empty for system/unknown actors).
    pub principal_id: String,
    /// Action verb (e.g. `job.submit`, `principal.create`).
    pub action: String,
    /// Target resource id, when applicable.
    pub target: String,
    /// Decision (`allow` | `deny` | `record`).
    pub decision: String,
    /// Structured detail (JSON text; ids/hashes only).
    pub detail_json: String,
    /// Time (unix seconds).
    pub created_at: i64,
}

/// Per-principal per-day usage counters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageRecord {
    /// Principal identifier.
    pub principal_id: String,
    /// UTC day (`YYYY-MM-DD`).
    pub day: String,
    /// Pages consumed.
    pub pages: i64,
    /// Requests consumed.
    pub requests: i64,
    /// LLM calls consumed (schema v10; reservations included).
    pub llm_calls: i64,
    /// LLM tokens consumed (schema v10; reservations at the
    /// estimate, settled to provider-reported actuals).
    pub llm_tokens: i64,
}

/// One `llm_usage` ledger row (schema v10, Batch 4): a single
/// provider call's accounting. Money is never recorded — tokens
/// only (Nyx never computes cost).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmUsageRecordRow {
    /// Row id (0 before insert).
    pub id: i64,
    /// Owning principal.
    pub principal_id: String,
    /// Operation kind (`answer` | `llm-extract`).
    pub op: String,
    /// Provider id (`openai-compat` | `ollama` | fake in tests).
    pub provider: String,
    /// Model reported by the provider (or configured model).
    pub model: String,
    /// Provider-reported prompt tokens (`None` when unreported).
    pub prompt_tokens: Option<i64>,
    /// Provider-reported completion tokens (`None` when unreported).
    pub completion_tokens: Option<i64>,
    /// Provider-reported total tokens (`None` when unreported).
    pub total_tokens: Option<i64>,
    /// True iff the provider reported usage (authoritative).
    pub reported: bool,
    /// Pre-flight estimate reserved for this call (planning only).
    pub estimated_tokens: i64,
    /// Creation time (unix seconds).
    pub created_at: i64,
}

/// A dataset entity row (v4). `item_count` is computed from
/// `dataset_items` (keyed by dataset name, the Phase 1 convention).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatasetRecord {
    /// Dataset identifier.
    pub id: String,
    /// Unique dataset name.
    pub name: String,
    /// Items currently appended under this name.
    pub item_count: i64,
    /// Creation time (unix seconds).
    pub created_at: i64,
    /// Last-update time (unix seconds).
    pub updated_at: i64,
}

/// A dataset version row (FR-46, data-model §2.3): one immutable
/// reprocessing output. Rows only in Batch 1; the reprocess executor
/// lands in Batch 3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatasetVersionRecord {
    /// Version identifier.
    pub id: String,
    /// Owning dataset id.
    pub dataset_id: String,
    /// Monotonic version sequence within the dataset.
    pub version_seq: i64,
    /// Job that produced this version, when known.
    pub job_id: Option<String>,
    /// Recipe hash, when a recipe was used.
    pub recipe_hash: Option<String>,
    /// Pipeline version the version was produced under.
    pub pipeline_version: Option<String>,
    /// Options hash (schema/strategy/…).
    pub options_hash: Option<String>,
    /// Coverage JSON (`snapshots_present`/`snapshots_missing`).
    pub coverage_json: String,
    /// Creation time (unix seconds).
    pub created_at: i64,
}

/// A job row as read back by the platform layer (with frontier-derived
/// counters). `spec` is the raw JSON text submitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRecord {
    /// Job identifier.
    pub id: String,
    /// Operation id.
    pub op: String,
    /// Lifecycle state.
    pub state: String,
    /// Submitted spec (JSON text).
    pub spec: String,
    /// Submitting principal id, when recorded (v4+).
    pub submitted_by: Option<String>,
    /// Bound dataset name, when recorded (v4+).
    pub dataset: Option<String>,
    /// Creation time (unix seconds).
    pub created_at: i64,
    /// Last-update time (unix seconds).
    pub updated_at: i64,
    /// Pages completed (`done` frontier rows).
    pub pages: i64,
    /// URLs still queued.
    pub queued: i64,
    /// Pages terminally failed.
    pub errors: i64,
}

/// One durable `job_events` row (SSE tail source, api-spec §3.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobEventRecord {
    /// Per-job monotonic sequence (resume cursor for SSE `?after_seq=`).
    pub seq: i64,
    /// Event kind (`page`, `page_failed`, `failed`, …).
    pub kind: String,
    /// Event payload (JSON text).
    pub payload: String,
    /// Append time (unix seconds).
    pub created_at: i64,
}

/// One dataset item (export/reprocess read shape).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatasetItemRecord {
    /// Per-job append sequence.
    pub seq: i64,
    /// Canonical URL key.
    pub url_key: String,
    /// Snapshot the item derives from.
    pub snapshot_id: String,
    /// Extraction payload JSON, when the producing op recorded one
    /// (extract.batch / reprocess; crawl markdown rows are NULL).
    pub payload: Option<String>,
    /// Append time (unix seconds).
    pub created_at: i64,
}

/// One webhook delivery attempt-chain row (Batch 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryRecord {
    /// Delivery identifier (`whd_…`, also the `X-Nyx-Delivery-Id`).
    pub id: String,
    /// Target webhook registration.
    pub webhook_id: String,
    /// Event kind delivered.
    pub event: String,
    /// Canonical payload JSON sent.
    pub payload_json: String,
    /// Attempts made (1..=5 once finished).
    pub attempts: i64,
    /// Last HTTP status (0 = transport error).
    pub last_status: i64,
    /// Creation time (unix seconds).
    pub created_at: i64,
    /// Success time when delivered (2xx), else `None` (dead-lettered
    /// or in flight).
    pub delivered_at: Option<i64>,
}

/// An extraction recipe row (minimal, for reprocess `recipe_id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeRecord {
    /// Recipe identifier.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// JSON Schema (draft 2020-12) the recipe applies.
    pub schema_json: String,
    /// Creation time (unix seconds).
    pub created_at: i64,
}

/// One versioned recipe artefact row (schema v9, Phase 3 Batch 3):
/// recipes are DATA (serialised selectors + provenance JSON) —
/// there is no executable/script/plugin column by construction,
/// and writes are validated against the deterministic strategy
/// allowlist before any row lands (see
/// `validate_recipe_artefact_json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeVersionRecord {
    /// Recipe identifier (matches the artefact's `recipe_id`).
    pub id: String,
    /// Artefact format/store version for this row.
    pub version: i64,
    /// `sha256:<hex>` pin (matches the artefact's `recipe_hash`).
    pub recipe_hash: String,
    /// Serialised recipe artefact (internal JSON format).
    pub artefact_json: String,
    /// Provenance JSON (source snapshot hashes, learner version;
    /// also embedded in the artefact — kept denormalised for
    /// list/show queries).
    pub provenance_json: String,
    /// Creation time (unix seconds; store bookkeeping only, never
    /// part of the hashed artefact).
    pub created_at: i64,
}

/// Defensive write-time validation for recipe-version rows
/// (Batch 3, security §8 gates): the artefact must parse as JSON,
/// carry no executable-shaped keys anywhere, declare only
/// deterministic-allowlist strategies per field, and agree with
/// the row's id/hash. This is the store-layer gate; the typed
/// artefact validation (`nyx-extract::parse_recipe_json`,
/// including the canonical hash pin) is enforced again on every
/// read/apply by the service layer.
pub(crate) fn validate_recipe_artefact_json(rec: &RecipeVersionRecord) -> Result<(), StoreError> {
    fn reject(err: String) -> StoreError {
        StoreError::InvalidRequest(err)
    }
    let value: serde_json::Value = serde_json::from_str(&rec.artefact_json)
        .map_err(|e| reject(format!("recipe artefact is not valid JSON: {e}")))?;
    fn walk(value: &serde_json::Value) -> Result<(), StoreError> {
        const FORBIDDEN: [&str; 9] = [
            "evaluate", "script", "code", "shell", "command", "exec", "wasm", "plugin", "plugins",
        ];
        match value {
            serde_json::Value::Object(map) => {
                for (key, child) in map {
                    if FORBIDDEN.contains(&key.to_lowercase().as_str()) {
                        return Err(StoreError::InvalidRequest(format!(
                            "recipe artefact carries a forbidden '{key}' entry (recipes are data, never code)"
                        )));
                    }
                    walk(child)?;
                }
                Ok(())
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    walk(item)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
    walk(&value)?;
    match value.get("recipe_id").and_then(|v| v.as_str()) {
        Some(id) if id == rec.id => {}
        _ => {
            return Err(reject(
                "recipe row id does not match artefact recipe_id".to_string(),
            ))
        }
    }
    match value.get("recipe_hash").and_then(|v| v.as_str()) {
        Some(hash) if hash == rec.recipe_hash => {}
        _ => {
            return Err(reject(
                "recipe row hash does not match artefact recipe_hash".to_string(),
            ))
        }
    }
    let fields = value
        .get("fields")
        .and_then(|f| f.as_object())
        .ok_or_else(|| reject("recipe artefact has no fields object".to_string()))?;
    if fields.is_empty() {
        return Err(reject("recipe artefact carries no fields".to_string()));
    }
    for (name, spec) in fields {
        let strategy = spec
            .get("strategy")
            .and_then(|v| v.as_str())
            .ok_or_else(|| reject(format!("recipe field '{name}' has no strategy")))?;
        if !matches!(strategy, "css" | "xpath" | "jsonld" | "semantic") {
            return Err(reject(format!(
                "recipe field '{name}' strategy '{strategy}' is not in the deterministic allowlist (css|xpath|jsonld|semantic)"
            )));
        }
    }
    Ok(())
}

fn recipe_version_row(r: &sqlx::sqlite::SqliteRow) -> RecipeVersionRecord {
    RecipeVersionRecord {
        id: r.get("id"),
        version: r.get("version"),
        recipe_hash: r.get("recipe_hash"),
        artefact_json: r.get("artefact_json"),
        provenance_json: r.get("provenance_json"),
        created_at: r.get("created_at"),
    }
}

/// Latest page baseline for one URL (monitor comparisons).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageBaseline {
    /// Snapshot id of the latest capture.
    pub snapshot_id: String,
    /// SimHash-64 (unsigned; stored bit-cast).
    pub simhash: u64,
    /// Final URL after redirects.
    pub final_url: String,
    /// HTTP status.
    pub status: i64,
}

/// A snapshot row (artifact download metadata).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRecord {
    /// Content-addressed snapshot id.
    pub snapshot_id: String,
    /// Content type recorded at insert.
    pub content_type: Option<String>,
    /// Size in bytes.
    pub size_bytes: i64,
    /// Blob path relative to the blobs dir.
    pub blob_relpath: String,
    /// Creation time (unix seconds).
    pub created_at: i64,
    /// Session that created this snapshot, when session-attributed
    /// (schema v7; R9: session-created snapshots always carry it).
    pub session_id: Option<String>,
    /// Creating principal id, when session-attributed.
    pub principal_id: Option<String>,
}

fn session_row(r: &sqlx::sqlite::SqliteRow) -> SessionRecord {
    let budget: SessionBudgetRecord =
        serde_json::from_str(&r.get::<String, _>("budget_json")).unwrap_or_default();
    SessionRecord {
        id: r.get("id"),
        principal_id: r.get("principal_id"),
        state: r.get("state"),
        engine: r.get("engine"),
        profile_id: r.get("profile_id"),
        budget,
        idle_ttl_s: r.get("idle_ttl_s"),
        hard_ttl_s: r.get("hard_ttl_s"),
        created_at: r.get("created_at"),
        last_active_at: r.get("last_active_at"),
        closed_at: r.try_get("closed_at").ok().flatten(),
        pages_used: r.get("pages_used"),
        actions_run: r.get("actions_run"),
        current_url: r.get("current_url"),
    }
}

fn grant_row(r: &sqlx::sqlite::SqliteRow) -> SessionGrantRecord {
    SessionGrantRecord {
        session_id: r.get("session_id"),
        principal_id: r.get("principal_id"),
        scope: r.get("scope"),
        constraint_json: r.get("constraint_json"),
        issued_at: r.get("issued_at"),
        expires_at: r.get("expires_at"),
        revoked_at: r.try_get("revoked_at").ok().flatten(),
    }
}

fn action_log_row(r: &sqlx::sqlite::SqliteRow) -> ActionLogRecord {
    ActionLogRecord {
        session_id: r.get("session_id"),
        seq: r.get("seq"),
        action: r.get("action"),
        payload_json: r.get("payload_json"),
        args_hash: r.get("args_hash"),
        result_json: r.get("result_json"),
        grant_scopes_used: serde_json::from_str(&r.get::<String, _>("grant_scopes_json"))
            .unwrap_or_default(),
        actor_principal_id: r.get("actor_principal_id"),
        created_at: r.get("created_at"),
    }
}

fn vault_secret_row(r: &sqlx::sqlite::SqliteRow) -> VaultSecretRecord {
    VaultSecretRecord {
        alias: r.get("alias"),
        key_name: r.get("key_name"),
        owner_principal_id: r.get("owner_principal_id"),
        origins: serde_json::from_str(&r.get::<String, _>("origins_json")).unwrap_or_default(),
        sealed: r.get("sealed"),
        fingerprint: r.get("fingerprint"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

fn profile_row(r: &sqlx::sqlite::SqliteRow) -> ProfileRecord {
    ProfileRecord {
        id: r.get("id"),
        name: r.get("name"),
        owner_principal_id: r.get("owner_principal_id"),
        credentialed: r.get::<i64, _>("credentialed") != 0,
        experimental_indexeddb: r.get::<i64, _>("experimental_indexeddb") != 0,
        sealed_state: r.try_get("sealed_state").ok().flatten(),
        snapshot_version: r.get("snapshot_version"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

fn row_to_principal(row: &sqlx::sqlite::SqliteRow) -> PrincipalRecord {
    let scopes: Vec<String> =
        serde_json::from_str(&row.get::<String, _>("scopes_json")).unwrap_or_default();
    let budget: BudgetRecord =
        serde_json::from_str(&row.get::<String, _>("budget_json")).unwrap_or_default();
    PrincipalRecord {
        id: row.get("id"),
        name: row.get("name"),
        kind: row.get("kind"),
        scopes,
        budget: BudgetRecord {
            max_pages_per_day: budget.max_pages_per_day,
            max_requests_per_day: budget.max_requests_per_day,
            llm_calls_per_day: budget.llm_calls_per_day,
            llm_tokens_per_day: budget.llm_tokens_per_day,
        },
        api_key_hash: row.get("api_key_hash"),
        api_key_lookup_hash: row.get("api_key_lookup_hash"),
        revoked: row.get::<i64, _>("revoked") != 0,
        created_at: row.get("created_at"),
    }
}

/// SQLite-backed spike store. One `Store` per process personality; several
/// processes may share one database file (WAL arbitrates).
#[derive(Clone)]
pub struct SqliteStore {
    pool: SqlitePool,
    write_lock: Arc<tokio::sync::Mutex<()>>,
    max_retries: u32,
    blobs: AnyBlobStore,
}

/// Backwards-compatible alias: Phase 1 callers/tests use `Store`;
/// Phase 2 renamed the concrete type to `SqliteStore` (trait split).
pub type Store = SqliteStore;

const SCHEMA: [&str; 6] = [
    "CREATE TABLE IF NOT EXISTS jobs (
        id TEXT PRIMARY KEY,
        op TEXT NOT NULL,
        state TEXT NOT NULL DEFAULT 'queued',
        spec TEXT NOT NULL DEFAULT '{}',
        idempotency_key TEXT UNIQUE,
        lease_owner TEXT,
        lease_until INTEGER,
        heartbeat_at INTEGER,
        fencing_token INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_jobs_claim ON jobs(state, lease_until, created_at)",
    "CREATE TABLE IF NOT EXISTS job_events (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        job_id TEXT NOT NULL REFERENCES jobs(id),
        seq INTEGER NOT NULL,
        kind TEXT NOT NULL,
        payload TEXT NOT NULL DEFAULT '{}',
        created_at INTEGER NOT NULL,
        UNIQUE(job_id, seq)
    )",
    "CREATE TABLE IF NOT EXISTS scheduler_lease (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        owner TEXT NOT NULL,
        lease_until INTEGER NOT NULL,
        fencing_token INTEGER NOT NULL DEFAULT 0,
        updated_at INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS schedules (
        id TEXT PRIMARY KEY,
        op TEXT NOT NULL,
        spec TEXT NOT NULL DEFAULT '{}',
        every_seconds INTEGER NOT NULL CHECK (every_seconds > 0),
        next_due INTEGER NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 1
    )",
    "CREATE TABLE IF NOT EXISTS dataset_items (
        job_id TEXT NOT NULL REFERENCES jobs(id),
        dataset TEXT NOT NULL,
        url_key TEXT NOT NULL,
        snapshot_id TEXT NOT NULL,
        seq INTEGER NOT NULL,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (job_id, url_key)
    )",
];

/// v2 (Phase 1 batch 1): crawl tables. `pages.simhash` stores the
/// SimHash-64 bit-cast to signed (SQLite INTEGER is signed 64-bit);
/// decode with `as u64`.
const SCHEMA_V2: [&str; 4] = [
    "CREATE TABLE IF NOT EXISTS snapshots (
        snapshot_id TEXT PRIMARY KEY,
        content_type TEXT,
        size_bytes INTEGER NOT NULL,
        blob_relpath TEXT NOT NULL,
        created_at INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS pages (
        job_id TEXT NOT NULL,
        url TEXT NOT NULL,
        final_url TEXT,
        status INTEGER,
        snapshot_id TEXT,
        simhash INTEGER,
        error_kind TEXT,
        fetched_at INTEGER NOT NULL,
        PRIMARY KEY (job_id, url)
    )",
    "CREATE TABLE IF NOT EXISTS frontier (
        job_id TEXT NOT NULL,
        url TEXT NOT NULL,
        depth INTEGER NOT NULL,
        state TEXT NOT NULL DEFAULT 'queued',
        attempts INTEGER NOT NULL DEFAULT 0,
        lease_owner TEXT,
        lease_until INTEGER,
        fencing_token INTEGER NOT NULL DEFAULT 0,
        next_attempt_at INTEGER NOT NULL,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (job_id, url)
    )",
    "CREATE INDEX IF NOT EXISTS idx_frontier_claim ON frontier(job_id, state, next_attempt_at, created_at)",
];

/// v3 (Batch C2-fix): seq counter table replacing `MAX(seq)` subqueries
/// on the hot write path, plus a claim-covering index. Counters are
/// backfilled from existing `MAX(seq)` values in `init_schema` when a
/// v2 database upgrades, so pre-existing rows keep monotonic seqs.
const SCHEMA_V3: [&str; 3] = [
    "CREATE TABLE IF NOT EXISTS seq_counters (\
         scope TEXT PRIMARY KEY, next INTEGER NOT NULL)",
    "CREATE INDEX IF NOT EXISTS idx_frontier_claim2 ON frontier(job_id, state, next_attempt_at, lease_until, depth, created_at)",
    // Order-matching variant: the claim query's ORDER BY depth/created_at
    // is index-served (no temp B-tree sort per claim).
    "CREATE INDEX IF NOT EXISTS idx_frontier_claim_order ON frontier(job_id, depth, created_at, url, state, next_attempt_at, lease_until)",
];

/// v4 (Phase 2 Batch 1): platform entities — principals, schedules
/// extension (dual-read cron/interval; rebuilt in `init_schema`),
/// monitors/diffs, webhooks, audit log, daily usage, dataset entities
/// and dataset versions (FR-46 rows). All `CREATE TABLE IF NOT EXISTS`
/// so the v4 branch is idempotent beyond the version gate.
const SCHEMA_V4: [&str; 13] = [
    "CREATE TABLE IF NOT EXISTS principals (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        kind TEXT NOT NULL,
        scopes_json TEXT NOT NULL DEFAULT '[]',
        budget_json TEXT NOT NULL DEFAULT '{}',
        api_key_hash TEXT,
        api_key_lookup_hash TEXT UNIQUE,
        revoked INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS monitors (
        id TEXT PRIMARY KEY,
        targets_json TEXT NOT NULL DEFAULT '[]',
        threshold INTEGER NOT NULL DEFAULT 3,
        webhook_id TEXT,
        enabled INTEGER NOT NULL DEFAULT 1,
        created_at INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS diffs (
        id TEXT PRIMARY KEY,
        monitor_id TEXT NOT NULL REFERENCES monitors(id),
        url TEXT NOT NULL,
        snapshot_before TEXT NOT NULL,
        snapshot_after TEXT NOT NULL,
        simhash_distance INTEGER NOT NULL,
        created_at INTEGER NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_diffs_monitor ON diffs(monitor_id, created_at)",
    "CREATE TABLE IF NOT EXISTS webhooks (
        id TEXT PRIMARY KEY,
        url TEXT NOT NULL,
        events_json TEXT NOT NULL DEFAULT '[]',
        secret_hash TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 1,
        created_at INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS audit_log (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        principal_id TEXT NOT NULL,
        action TEXT NOT NULL,
        target TEXT NOT NULL DEFAULT '',
        decision TEXT NOT NULL,
        detail_json TEXT NOT NULL DEFAULT '{}',
        created_at INTEGER NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_audit_principal ON audit_log(principal_id, created_at)",
    "CREATE TABLE IF NOT EXISTS usage_daily (
        principal_id TEXT NOT NULL,
        day TEXT NOT NULL,
        pages INTEGER NOT NULL DEFAULT 0,
        requests INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (principal_id, day)
    )",
    "CREATE TABLE IF NOT EXISTS datasets (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS dataset_versions (
        id TEXT PRIMARY KEY,
        dataset_id TEXT NOT NULL REFERENCES datasets(id),
        version_seq INTEGER NOT NULL,
        job_id TEXT,
        recipe_hash TEXT,
        pipeline_version TEXT,
        options_hash TEXT,
        coverage_json TEXT NOT NULL DEFAULT '{}',
        created_at INTEGER NOT NULL,
        UNIQUE(dataset_id, version_seq)
    )",
    "CREATE INDEX IF NOT EXISTS idx_schedules_due ON schedules(enabled, next_due)",
    "CREATE INDEX IF NOT EXISTS idx_jobs_state_created ON jobs(state, created_at)",
    "CREATE INDEX IF NOT EXISTS idx_audit_created ON audit_log(created_at)",
];

/// v5 (Phase 2 Batch 3): dataset item payloads, webhook deliveries,
/// recipes (reprocess lookup), monitor scheduling columns are added
/// via guarded ALTERs in `init_schema` (SQLite cannot add columns via
/// CREATE IF NOT EXISTS on existing tables).
const SCHEMA_V5: [&str; 4] = [
    "CREATE TABLE IF NOT EXISTS deliveries (
        id TEXT PRIMARY KEY,
        webhook_id TEXT NOT NULL REFERENCES webhooks(id),
        event TEXT NOT NULL,
        payload_json TEXT NOT NULL,
        attempts INTEGER NOT NULL DEFAULT 0,
        last_status INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL,
        delivered_at INTEGER
    )",
    "CREATE INDEX IF NOT EXISTS idx_deliveries_webhook ON deliveries(webhook_id, created_at)",
    "CREATE TABLE IF NOT EXISTS recipes (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        schema_json TEXT NOT NULL,
        created_at INTEGER NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_deliveries_created ON deliveries(created_at)",
];

/// Per-session budget caps as stored (mirrors the iface shape without
/// the store depending on the interface crate — direction rule).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionBudgetRecord {
    /// Maximum navigations in this session, when bounded.
    pub pages: Option<u32>,
    /// Maximum active minutes in this session, when bounded.
    pub minutes: Option<u32>,
}

/// A browser-session row (schema v7, Phase 3 Batch 1): lifecycle state,
/// owning principal, per-session caps, TTL bookkeeping. Times are unix
/// seconds (store convention).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    /// Session identifier (`ses_…`).
    pub id: String,
    /// Owning principal id (never merge identities: cross-principal
    /// access reads as not-found, corpus-scoping precedent).
    pub principal_id: String,
    /// Lifecycle state: active|paused|crashed|failed|closing|closed.
    pub state: String,
    /// Adapter/engine name (e.g. `"chromium"`).
    pub engine: String,
    /// Mounted profile id, when any (Batch 2).
    pub profile_id: Option<String>,
    /// Per-session budget caps.
    pub budget: SessionBudgetRecord,
    /// Idle TTL in seconds (default 600).
    pub idle_ttl_s: i64,
    /// Hard TTL in seconds (default 7200).
    pub hard_ttl_s: i64,
    /// Unix seconds.
    pub created_at: i64,
    /// Last activity touch (unix seconds).
    pub last_active_at: i64,
    /// Close instant (unix seconds), when closed.
    pub closed_at: Option<i64>,
    /// Navigations consumed this session.
    pub pages_used: i64,
    /// Actions executed this session.
    pub actions_run: i64,
    /// Current committed URL, when known.
    pub current_url: Option<String>,
}

/// A per-session grant row (schema v7): attenuated copy of a held
/// principal scope, optionally constrained (exact JSON of the
/// constraint, e.g. `{"origin":"https://…"}` or `{"alias":"…"}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionGrantRecord {
    /// Session identifier.
    pub session_id: String,
    /// Owning principal id.
    pub principal_id: String,
    /// Scope string (security §10 names).
    pub scope: String,
    /// Constraint JSON, when constrained.
    pub constraint_json: String,
    /// Issued instant (unix seconds).
    pub issued_at: i64,
    /// Expiry instant (unix seconds); 0 = dies with the session.
    pub expires_at: i64,
    /// Revocation instant (unix seconds), when revoked.
    pub revoked_at: Option<i64>,
}

/// One durable ActionLog row (schema v7, data-model §2.5 extended):
/// every executed action — allowed **and denied** — with the redacted
/// payload and its hash. Secrets and script bodies never appear here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionLogRecord {
    /// Session identifier.
    pub session_id: String,
    /// Monotone per-session sequence (1-based, append order).
    pub seq: i64,
    /// Action kind (`navigate`, `evaluate`, …).
    pub action: String,
    /// Redacted action payload JSON (fill values → `"<redacted>"`,
    /// evaluate scripts → `{"sha256": "…"}`).
    pub payload_json: String,
    /// sha256 of the canonical redacted payload.
    pub args_hash: String,
    /// Result reference JSON (status/snapshot/screenshot/final URL ids).
    pub result_json: String,
    /// Grant scopes this action was checked against.
    pub grant_scopes_used: Vec<String>,
    /// Acting principal id.
    pub actor_principal_id: String,
    /// Append instant (unix seconds).
    pub created_at: i64,
}

/// v7 (Phase 3 Batch 1): browser sessions, attenuated per-session
/// grants, the durable ActionLog, and the snapshot-attribution index
/// (R9: session-created snapshots always carry session + principal).
const SCHEMA_V7: [&str; 6] = [
    "CREATE TABLE IF NOT EXISTS sessions (
        id TEXT PRIMARY KEY,
        principal_id TEXT NOT NULL,
        state TEXT NOT NULL DEFAULT 'active',
        engine TEXT NOT NULL DEFAULT 'chromium',
        profile_id TEXT,
        budget_json TEXT NOT NULL DEFAULT '{}',
        idle_ttl_s INTEGER NOT NULL DEFAULT 600,
        hard_ttl_s INTEGER NOT NULL DEFAULT 7200,
        created_at INTEGER NOT NULL,
        last_active_at INTEGER NOT NULL,
        closed_at INTEGER,
        pages_used INTEGER NOT NULL DEFAULT 0,
        actions_run INTEGER NOT NULL DEFAULT 0,
        current_url TEXT
    )",
    "CREATE INDEX IF NOT EXISTS idx_sessions_principal ON sessions(principal_id, state, created_at)",
    "CREATE TABLE IF NOT EXISTS session_grants (
        session_id TEXT NOT NULL REFERENCES sessions(id),
        principal_id TEXT NOT NULL,
        scope TEXT NOT NULL,
        constraint_json TEXT NOT NULL DEFAULT '{}',
        issued_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL DEFAULT 0,
        revoked_at INTEGER,
        PRIMARY KEY (session_id, scope)
    )",
    "CREATE INDEX IF NOT EXISTS idx_session_grants_principal ON session_grants(principal_id, scope)",
    "CREATE TABLE IF NOT EXISTS action_log (
        session_id TEXT NOT NULL REFERENCES sessions(id),
        seq INTEGER NOT NULL,
        action TEXT NOT NULL,
        payload_json TEXT NOT NULL DEFAULT '{}',
        args_hash TEXT NOT NULL,
        result_json TEXT NOT NULL DEFAULT '{}',
        grant_scopes_json TEXT NOT NULL DEFAULT '[]',
        actor_principal_id TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (session_id, seq)
    )",
    "CREATE INDEX IF NOT EXISTS idx_action_log_session ON action_log(session_id, seq)",
    // Snapshot attribution indexes are created conditionally in
    // init_schema (synthetic partial DBs may lack the table yet).
];

/// One sealed vault secret row (schema v8, Phase 3 Batch 2): the
/// secret value exists only inside `sealed` (AEAD ciphertext under a
/// vault subkey — see `nyx-vault`); a database dump therefore never
/// yields plaintext. `fingerprint` is the SHA-256 of the sealed
/// bytes (safe to log; never a hash of the plaintext).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultSecretRecord {
    /// Credential alias (reference name, never a secret).
    pub alias: String,
    /// Key name within the alias record.
    pub key_name: String,
    /// Owning principal id (the vault owner; `owner` in practice).
    pub owner_principal_id: String,
    /// Exact origins (`scheme://host[:port]`) the secret is bound to.
    pub origins: Vec<String>,
    /// Sealed bytes: nonce ‖ XChaCha20-Poly1305 ciphertext+tag.
    pub sealed: Vec<u8>,
    /// SHA-256 (hex) of `sealed` — the loggable fingerprint.
    pub fingerprint: String,
    /// Unix seconds.
    pub created_at: i64,
    /// Unix seconds.
    pub updated_at: i64,
}

/// One browser-profile row (schema v8): profile state (cookies +
/// localStorage) lives only inside `sealed_state` (sealed under a
/// per-profile vault subkey) — cookies can carry session tokens, so
/// profile state is treated as secret at rest, same as credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileRecord {
    /// Profile identifier (`prof_…`).
    pub id: String,
    /// Unique profile name (session create names profiles by this).
    pub name: String,
    /// Owning principal id.
    pub owner_principal_id: String,
    /// Credentialed profiles get process isolation and are never
    /// mounted over external CDP endpoints (hard deny).
    pub credentialed: bool,
    /// Experimental-only label; off by default and never claimed
    /// (IndexedDB restore is unimplemented in Batch 2 — see
    /// `docs/phase3/PHASE3.md` Batch 2 claim boundary).
    pub experimental_indexeddb: bool,
    /// Sealed storage-state blob, when a snapshot exists.
    pub sealed_state: Option<Vec<u8>>,
    /// Monotone snapshot version (bumped on every save).
    pub snapshot_version: i64,
    /// Unix seconds.
    pub created_at: i64,
    /// Unix seconds.
    pub updated_at: i64,
}

/// v8 (Phase 3 Batch 2): passphrase-sealed vault (`vault_meta` header
/// singleton + sealed secret rows) and persistent profiles with a
/// principal ACL join. Sealed bytes only — no plaintext secret or
/// profile state ever lands in a row.
const SCHEMA_V8: [&str; 6] = [
    "CREATE TABLE IF NOT EXISTS vault_meta (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        header_json TEXT NOT NULL,
        updated_at INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS vault_secrets (
        alias TEXT NOT NULL,
        key_name TEXT NOT NULL,
        owner_principal_id TEXT NOT NULL,
        origins_json TEXT NOT NULL DEFAULT '[]',
        sealed BLOB NOT NULL,
        fingerprint TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (alias, key_name)
    )",
    "CREATE INDEX IF NOT EXISTS idx_vault_secrets_owner ON vault_secrets(owner_principal_id)",
    "CREATE TABLE IF NOT EXISTS profiles (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        owner_principal_id TEXT NOT NULL,
        credentialed INTEGER NOT NULL DEFAULT 0,
        experimental_indexeddb INTEGER NOT NULL DEFAULT 0,
        sealed_state BLOB,
        snapshot_version INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS profile_principals (
        profile_id TEXT NOT NULL REFERENCES profiles(id),
        principal_id TEXT NOT NULL,
        PRIMARY KEY (profile_id, principal_id)
    )",
    "CREATE INDEX IF NOT EXISTS idx_profile_principals_principal ON profile_principals(principal_id)",
];

/// v9 (Phase 3 Batch 3): versioned recipe artefacts. Data only —
/// `artefact_json` carries selectors + provenance validated at
/// write time against the deterministic strategy allowlist; there
/// is deliberately no executable, script, or plugin column.
const SCHEMA_V9: [&str; 2] = [
    "CREATE TABLE IF NOT EXISTS recipe_versions (
        id TEXT NOT NULL,
        version INTEGER NOT NULL,
        recipe_hash TEXT NOT NULL,
        artefact_json TEXT NOT NULL,
        provenance_json TEXT NOT NULL DEFAULT '{}',
        created_at INTEGER NOT NULL,
        PRIMARY KEY (id, version)
    )",
    "CREATE INDEX IF NOT EXISTS idx_recipe_versions_id ON recipe_versions(id, version)",
];

/// v10 (Phase 3 Batch 4): `llm_usage` ledger + LLM counters on
/// `usage_daily`. The ALTERs run only inside the v10 migration
/// branch, so they are not repeated on later inits.
const SCHEMA_V10: [&str; 5] = [
    // Guard for handmade/minimal pre-v4 fixtures that never
    // created usage_daily (the v4→v5 upgrade test shape): the
    // ALTERs below must have a table to alter.
    "CREATE TABLE IF NOT EXISTS usage_daily (
        principal_id TEXT NOT NULL,
        day TEXT NOT NULL,
        pages INTEGER NOT NULL DEFAULT 0,
        requests INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (principal_id, day)
    )",
    "CREATE TABLE IF NOT EXISTS llm_usage (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        principal_id TEXT NOT NULL,
        op TEXT NOT NULL,
        provider TEXT NOT NULL,
        model TEXT NOT NULL,
        prompt_tokens INTEGER,
        completion_tokens INTEGER,
        total_tokens INTEGER,
        reported INTEGER NOT NULL DEFAULT 0,
        estimated_tokens INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_llm_usage_principal_day ON llm_usage(principal_id, created_at)",
    "ALTER TABLE usage_daily ADD COLUMN llm_calls INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE usage_daily ADD COLUMN llm_tokens INTEGER NOT NULL DEFAULT 0",
];

/// v11 (Phase 4 Batch 0, P4R-1): sync-scrape snapshot origins. A
/// sync scrape has no job and no pages row, so the creating
/// principal + requested URL are recorded here at write time
/// (one row per (principal, snapshot, url); content-addressed
/// snapshots may accumulate several principals/URLs honestly).
/// Corpus visibility (`list_recent_snapshots_scoped`,
/// `snapshot_visible_to`) honours origins exactly like job/dataset
/// reachability and direct `snapshots.principal_id` attribution.
const SCHEMA_V11: [&str; 3] = [
    "CREATE TABLE IF NOT EXISTS snapshot_origins (
        snapshot_id TEXT NOT NULL,
        principal_id TEXT NOT NULL,
        url TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (principal_id, snapshot_id, url)
    )",
    "CREATE INDEX IF NOT EXISTS idx_snapshot_origins_snapshot ON snapshot_origins(snapshot_id, created_at)",
    "CREATE INDEX IF NOT EXISTS idx_snapshot_origins_principal ON snapshot_origins(principal_id, created_at)",
];

/// Snapshot-row parameters for [`Store::complete_page`]: the blob
/// file must already exist (written by [`Store::put_blob`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSnapshot<'a> {
    /// Content-addressed snapshot id (`sha256:<hex>`).
    pub snapshot_id: &'a str,
    /// Sniffed content type, when known.
    pub content_type: Option<&'a str>,
    /// Blob size in bytes.
    pub size_bytes: i64,
}

/// Input bundle for [`Store::complete_page`] (single-transaction page
/// completion; see that method's docs).
#[derive(Debug, Clone, PartialEq)]
pub struct CompletePage<'a> {
    /// The frontier claim being completed.
    pub claim: &'a FrontierClaim,
    /// Claim owner (fencing guard).
    pub owner: &'a str,
    /// Success/failure outcome (mirrors `complete_frontier`).
    pub outcome: &'a FrontierOutcome,
    /// Dataset to append on Success; `None` skips the append.
    pub dataset: Option<&'a str>,
    /// Extraction payload JSON stored on the dataset item (Batch 3;
    /// `None` = NULL payload, the crawl-markdown behaviour).
    pub payload: Option<&'a str>,
    /// Snapshot row to insert (Success only, when a body was stored).
    pub snapshot: Option<PageSnapshot<'a>>,
    /// Optional `job_events` (kind, payload) recorded in the same
    /// transaction. The crawl driver passes `None` and buffers events
    /// for batched flush instead (progress events are observability;
    /// see driver docs for the durability tradeoff).
    pub event: Option<(&'a str, &'a str)>,
    /// Discovered canonical links to enqueue at `link_depth` in the
    /// same transaction (Success + completed only; empty = none).
    pub links: &'a [String],
    /// Depth for `links` rows (claim depth + 1 from the driver).
    pub link_depth: i64,
    /// Transaction timestamp (unix seconds).
    pub now: i64,
}

/// Result of [`Store::complete_page`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompletePageResult {
    /// Whether the fencing-guarded completion applied.
    pub completed: bool,
    /// Whether a new dataset item was appended by this call.
    pub dataset_appended: bool,
    /// Frontier link rows newly inserted by this call.
    pub links_enqueued: usize,
}

fn job_row(r: &sqlx::sqlite::SqliteRow) -> JobRecord {
    JobRecord {
        id: r.get("id"),
        op: r.get("op"),
        state: r.get("state"),
        spec: r.get("spec"),
        submitted_by: r.get("submitted_by"),
        dataset: r.get("dataset"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
        pages: r.get("pages"),
        queued: r.get("queued"),
        errors: r.get("errors"),
    }
}

fn schedule_row(r: &sqlx::sqlite::SqliteRow) -> ScheduleRecord {
    ScheduleRecord {
        id: r.get("id"),
        op: r.get("op"),
        spec: r.get("spec"),
        cron_expr: r.get("cron_expr"),
        every_seconds: r.get("every_seconds"),
        dataset: r.get("dataset"),
        enabled: r.get::<i64, _>("enabled") != 0,
        next_due: r.get("next_due"),
        created_at: r.get("created_at"),
        created_by: r.try_get("created_by").ok().flatten(),
    }
}

fn monitor_row(r: &sqlx::sqlite::SqliteRow) -> MonitorRecord {
    MonitorRecord {
        id: r.get("id"),
        targets: serde_json::from_str(&r.get::<String, _>("targets_json")).unwrap_or_default(),
        threshold: r.get::<i64, _>("threshold") as u32,
        webhook_id: r.get("webhook_id"),
        enabled: r.get::<i64, _>("enabled") != 0,
        created_at: r.get("created_at"),
        check_interval_secs: r.get("check_interval_secs"),
        last_checked_at: r.get("last_checked_at"),
        last_error: r.get("last_error"),
    }
}

fn webhook_row(r: &sqlx::sqlite::SqliteRow) -> WebhookRecord {
    WebhookRecord {
        id: r.get("id"),
        url: r.get("url"),
        events: serde_json::from_str(&r.get::<String, _>("events_json")).unwrap_or_default(),
        secret_hash: r.get("secret_hash"),
        secret: r.get("secret"),
        allow_private: r.get::<i64, _>("allow_private") != 0,
        enabled: r.get::<i64, _>("enabled") != 0,
        created_at: r.get("created_at"),
    }
}

fn dataset_row(r: &sqlx::sqlite::SqliteRow) -> DatasetRecord {
    DatasetRecord {
        id: r.get("id"),
        name: r.get("name"),
        item_count: r.get("item_count"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

impl SqliteStore {
    /// Open (creating if needed) the SQLite database at `path` with WAL,
    /// a 5s busy timeout, and the default bounded retry budget (5).
    /// Best-effort owner-only permissions (0600) on the SQLite file
    /// and WAL/SHM sidecars (unix): the DB holds webhook secrets and
    /// dataset payloads at rest (§4 closeout). Errors ignored —
    /// filesystems without mode bits keep working.
    fn harden_sqlite_file_perms(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for suffix in ["", "-wal", "-shm"] {
                let p = if suffix.is_empty() {
                    path.to_path_buf()
                } else {
                    PathBuf::from(format!("{}{suffix}", path.display()))
                };
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
            }
        }
    }

    pub async fn connect(path: &Path) -> Result<Self, StoreError> {
        Self::connect_with(path, DEFAULT_BUSY_TIMEOUT_MS, DEFAULT_MAX_RETRIES).await
    }

    /// Open with explicit busy timeout (ms) and retry budget. Performs no
    /// writes itself, so it succeeds even under a foreign writer holding
    /// the database lock (schema init is [`Store::init_schema`]'s job).
    pub async fn connect_with(
        path: &Path,
        busy_timeout_ms: u64,
        max_retries: u32,
    ) -> Result<Self, StoreError> {
        // Blob store lives beside the database file: <db_dir>/blobs/…
        let blobs_dir = path
            .parent()
            .map(|p| p.join("blobs"))
            .unwrap_or_else(|| PathBuf::from("blobs"));
        Self::connect_with_blobs(
            path,
            busy_timeout_ms,
            max_retries,
            AnyBlobStore::Local(LocalBlobStore::new(blobs_dir)),
        )
        .await
    }

    /// Open with an explicit paired local blob store (Batch 5
    /// `connect_backend` pairing; used when `NYX_BLOB_DIR` overrides
    /// the default beside-the-database root).
    pub async fn connect_with_blobs(
        path: &Path,
        busy_timeout_ms: u64,
        max_retries: u32,
        blobs: AnyBlobStore,
    ) -> Result<Self, StoreError> {
        // WAL + synchronous=NORMAL (Batch C2-fix): commits remain atomic
        // and process-crash/kill-9 safe (WAL recovery replays committed
        // frames); NORMAL only widens the durability window to OS
        // crash/power loss, where a just-committed transaction may roll
        // back. The S1 kill-9 guarantees are process-crash guarantees,
        // and no spec mandates FULL (data-model requires WAL +
        // transactional transitions, which NORMAL preserves). The
        // previous implicit FULL cost one fsync per write statement on
        // the crawl hot path (one tx per page completion now).
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_millis(busy_timeout_ms))
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await?;
        // Materialise the file (pools connect lazily) so the
        // permission hardening applies to the created DB.
        if let Ok(conn) = pool.acquire().await {
            drop(conn);
        }
        Self::harden_sqlite_file_perms(path);
        Ok(SqliteStore {
            pool,
            write_lock: Arc::new(tokio::sync::Mutex::new(())),
            max_retries,
            blobs,
        })
    }

    /// Paired blob handle (same backend instance as this store's).
    pub fn blob_store(&self) -> AnyBlobStore {
        self.blobs.clone()
    }

    /// The underlying pool (SPIKE/test access: expiry manipulation, counts).
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Create/migrate the schema to the current version. Versioned via
    /// `schema_migrations`: v1 (spike tables) then v2 (crawl tables),
    /// applied in order and idempotently, so databases created by the
    /// S1 spike (tables present, no migrations table) upgrade cleanly.
    /// Serialised + busy-retried like every other write.
    pub async fn init_schema(&self) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        self.retry_busy(|| async {
            sqlx::query(
                "CREATE TABLE IF NOT EXISTS schema_migrations (\
                     version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL)",
            )
            .execute(&pool)
            .await?;
            let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM schema_migrations")
                .fetch_all(&pool)
                .await?;
            if !applied.contains(&1) {
                for stmt in SCHEMA {
                    sqlx::query(stmt).execute(&pool).await?;
                }
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(1, ?1)",
                )
                .bind(now_unix())
                .execute(&pool)
                .await?;
            }
            if !applied.contains(&2) {
                for stmt in SCHEMA_V2 {
                    sqlx::query(stmt).execute(&pool).await?;
                }
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(2, ?1)",
                )
                .bind(now_unix())
                .execute(&pool)
                .await?;
            }
            if !applied.contains(&3) {
                for stmt in SCHEMA_V3 {
                    sqlx::query(stmt).execute(&pool).await?;
                }
                // Backfill counters from pre-existing rows (v2 databases
                // upgrading in place): next allocation must stay strictly
                // ahead of every committed seq for the job.
                for stmt in [
                    "INSERT INTO seq_counters(scope, next) \
                     SELECT 'dataset:' || job_id, COALESCE(MAX(seq), 0) \
                     FROM dataset_items GROUP BY job_id \
                     ON CONFLICT(scope) DO UPDATE SET next = MAX(seq_counters.next, excluded.next)",
                    "INSERT INTO seq_counters(scope, next) \
                     SELECT 'events:' || job_id, COALESCE(MAX(seq), 0) \
                     FROM job_events GROUP BY job_id \
                     ON CONFLICT(scope) DO UPDATE SET next = MAX(seq_counters.next, excluded.next)",
                ] {
                    sqlx::query(stmt).execute(&pool).await?;
                }
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(3, ?1)",
                )
                .bind(now_unix())
                .execute(&pool)
                .await?;
            }
            if !applied.contains(&4) {
                // v4 schedules rebuild (once): the v1 table has
                // `every_seconds NOT NULL`, which cannot hold cron-only
                // rows. Rebuild preserving every row; interval rows keep
                // `every_seconds` with `cron_expr NULL` (dual-read in the
                // jobs layer — no silent cron invention: a `*/N` guess
                // would change firing semantics around minute boundaries).
                let sched_cols: Vec<String> = sqlx::query_scalar(
                    "SELECT name FROM pragma_table_info('schedules')",
                )
                .fetch_all(&pool)
                .await?;
                if !sched_cols.iter().any(|c| c == "cron_expr") {
                    // Transactional rebuild on ONE pooled connection:
                    // DDL is transactional in SQLite, so a busy-retry
                    // re-runs from a clean state (no half-renamed
                    // schedules_v4 residue), and DROP+RENAME cannot race
                    // a stale schema cache on another connection.
                    let mut tx = pool.begin().await?;
                    sqlx::query("DROP TABLE IF EXISTS schedules_v4")
                        .execute(&mut *tx)
                        .await?;
                    sqlx::query(
                        "CREATE TABLE schedules_v4 (                             id TEXT PRIMARY KEY, op TEXT NOT NULL, \
                             spec TEXT NOT NULL DEFAULT '{}', \
                             cron_expr TEXT, every_seconds INTEGER, \
                             dataset TEXT, next_due INTEGER NOT NULL, \
                             enabled INTEGER NOT NULL DEFAULT 1, \
                             created_at INTEGER NOT NULL DEFAULT 0)",
                    )
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query(
                        "INSERT INTO schedules_v4(id, op, spec, every_seconds, next_due, enabled) \
                         SELECT id, op, spec, every_seconds, next_due, enabled FROM schedules",
                    )
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query("DROP TABLE schedules").execute(&mut *tx).await?;
                    sqlx::query("ALTER TABLE schedules_v4 RENAME TO schedules")
                        .execute(&mut *tx)
                        .await?;
                    tx.commit().await?;
                }
                // jobs: submitted_by / dataset attribution (nullable;
                // pre-v4 rows carry NULL, read back as None).
                let job_cols: Vec<String> =
                    sqlx::query_scalar("SELECT name FROM pragma_table_info('jobs')")
                        .fetch_all(&pool)
                        .await?;
                if !job_cols.iter().any(|c| c == "submitted_by") {
                    sqlx::query("ALTER TABLE jobs ADD COLUMN submitted_by TEXT")
                        .execute(&pool)
                        .await?;
                }
                if !job_cols.iter().any(|c| c == "dataset") {
                    sqlx::query("ALTER TABLE jobs ADD COLUMN dataset TEXT")
                        .execute(&pool)
                        .await?;
                }
                for stmt in SCHEMA_V4 {
                    sqlx::query(stmt).execute(&pool).await?;
                }
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(4, ?1)",
                )
                .bind(now_unix())
                .execute(&pool)
                .await?;
            }
            if !applied.contains(&5) {
                // v5 additive columns (guarded by pragma inspection so
                // the branch is idempotent even if a previous attempt
                // died mid-way; schema_migrations gates the common case).
                for (table, col, ddl) in [
                    ("dataset_items", "payload", "ALTER TABLE dataset_items ADD COLUMN payload TEXT"),
                    ("monitors", "check_interval_secs", "ALTER TABLE monitors ADD COLUMN check_interval_secs INTEGER NOT NULL DEFAULT 3600"),
                    ("monitors", "last_checked_at", "ALTER TABLE monitors ADD COLUMN last_checked_at INTEGER"),
                    ("monitors", "last_error", "ALTER TABLE monitors ADD COLUMN last_error TEXT"),
                    ("webhooks", "secret", "ALTER TABLE webhooks ADD COLUMN secret TEXT NOT NULL DEFAULT ''"),
                    ("webhooks", "allow_private", "ALTER TABLE webhooks ADD COLUMN allow_private INTEGER NOT NULL DEFAULT 0"),
                ] {
                    // Static per-table pragma queries (sqlx audits
                    // dynamic SQL strings; table names here are
                    // compile-time constants from the match).
                    let cols: Vec<String> = match table {
                        "dataset_items" => {
                            sqlx::query_scalar(
                                "SELECT name FROM pragma_table_info('dataset_items')",
                            )
                            .fetch_all(&pool)
                            .await?
                        }
                        "monitors" => {
                            sqlx::query_scalar(
                                "SELECT name FROM pragma_table_info('monitors')",
                            )
                            .fetch_all(&pool)
                            .await?
                        }
                        _ => {
                            sqlx::query_scalar(
                                "SELECT name FROM pragma_table_info('webhooks')",
                            )
                            .fetch_all(&pool)
                            .await?
                        }
                    };
                    if !cols.iter().any(|c| c == col) {
                        sqlx::query(ddl).execute(&pool).await?;
                    }
                }
                for stmt in SCHEMA_V5 {
                    sqlx::query(stmt).execute(&pool).await?;
                }
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(5, ?1)",
                )
                .bind(now_unix())
                .execute(&pool)
                .await?;
            }
            if !applied.contains(&6) {
                // v6 (Batch 7): schedule creator principal for
                // execution-time grant derivation (scheduled jobs
                // otherwise lose the creator's net:private grant).
                let cols: Vec<String> =
                    sqlx::query_scalar("SELECT name FROM pragma_table_info('schedules')")
                        .fetch_all(&pool)
                        .await?;
                if !cols.iter().any(|c| c == "created_by") {
                    sqlx::query("ALTER TABLE schedules ADD COLUMN created_by TEXT")
                        .execute(&pool)
                        .await?;
                }
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(6, ?1)",
                )
                .bind(now_unix())
                .execute(&pool)
                .await?;
            }
            if !applied.contains(&7) {
                // v7 (Phase 3 Batch 1): sessions, per-session grants,
                // durable ActionLog, snapshot session attribution (R9).
                // Attribution columns FIRST (guarded ALTERs): SCHEMA_V7
                // indexes reference them, and a fresh DB creates
                // `snapshots` in v2 without the columns.
                // Snapshot attribution columns + indexes, only when the
                // snapshots table exists (v2 creates it in-order on real
                // DBs; synthetic partial fixtures may omit it — v2's
                // CREATE then runs on the next init... in practice the
                // upgrade tests carry a snapshots table or not; guard so
                // a missing table never fails the whole migration).
                let snap_exists: Vec<String> = sqlx::query_scalar(
                    "SELECT name FROM sqlite_master WHERE type='table' AND name='snapshots'",
                )
                .fetch_all(&pool)
                .await?;
                if !snap_exists.is_empty() {
                    let snap_cols_early: Vec<String> =
                        sqlx::query_scalar("SELECT name FROM pragma_table_info('snapshots')")
                            .fetch_all(&pool)
                            .await?;
                    for (col, ddl) in [
                        (
                            "session_id",
                            "ALTER TABLE snapshots ADD COLUMN session_id TEXT",
                        ),
                        (
                            "principal_id",
                            "ALTER TABLE snapshots ADD COLUMN principal_id TEXT",
                        ),
                    ] {
                        if !snap_cols_early.iter().any(|c| c == col) {
                            sqlx::query(ddl).execute(&pool).await?;
                        }
                    }
                }
                for stmt in SCHEMA_V7 {
                    sqlx::query(stmt).execute(&pool).await?;
                }
                if !snap_exists.is_empty() {
                    for stmt in [
                        "CREATE INDEX IF NOT EXISTS idx_snapshots_session ON snapshots(session_id)",
                        "CREATE INDEX IF NOT EXISTS idx_snapshots_principal ON snapshots(principal_id)",
                        "CREATE INDEX IF NOT EXISTS idx_snapshots_created ON snapshots(created_at DESC)",
                    ] {
                        sqlx::query(stmt).execute(&pool).await?;
                    }
                }
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(7, ?1)",
                )
                .bind(now_unix())
                .execute(&pool)
                .await?;
            }
            if !applied.contains(&8) {
                // v8 (Phase 3 Batch 2): vault header/secrets + profiles.
                for stmt in SCHEMA_V8 {
                    sqlx::query(stmt).execute(&pool).await?;
                }
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(8, ?1)",
                )
                .bind(now_unix())
                .execute(&pool)
                .await?;
            }
            if !applied.contains(&9) {
                // v9 (Phase 3 Batch 3): versioned recipe artefacts.
                for stmt in SCHEMA_V9 {
                    sqlx::query(stmt).execute(&pool).await?;
                }
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(9, ?1)",
                )
                .bind(now_unix())
                .execute(&pool)
                .await?;
            }
            if !applied.contains(&10) {
                // v10 (Phase 3 Batch 4): llm_usage ledger + counters.
                for stmt in SCHEMA_V10 {
                    sqlx::query(stmt).execute(&pool).await?;
                }
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(10, ?1)",
                )
                .bind(now_unix())
                .execute(&pool)
                .await?;
            }
            if !applied.contains(&11) {
                // v11 (Phase 4 Batch 0, P4R-1): sync-scrape origins.
                for stmt in SCHEMA_V11 {
                    sqlx::query(stmt).execute(&pool).await?;
                }
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(11, ?1)",
                )
                .bind(now_unix())
                .execute(&pool)
                .await?;
            }
            Ok::<(), sqlx::Error>(())
        })
        .await
    }

    /// Relative blob path for a snapshot id: `ab/cd/<sha256hex>` under
    /// the blobs dir. Validates the `sha256:<64 hex>` shape.
    fn blob_relpath(snapshot_id: &str) -> Result<String, StoreError> {
        let hex = snapshot_id
            .strip_prefix("sha256:")
            .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| StoreError::InvalidSnapshotId(snapshot_id.to_string()))?;
        Ok(format!("{}/{}/{}", &hex[..2], &hex[2..4], hex))
    }

    /// Write `bytes` as a content-addressed blob file (temp + fsync +
    /// rename, write-if-absent) and return its snapshot id — WITHOUT
    /// inserting the `snapshots` row. The row is inserted by
    /// [`Store::complete_page`] inside the page-completion transaction,
    /// so a crash between blob and commit leaves an orphan blob (GC
    /// fodder) but never a dangling row (data-model §4 ordering).
    pub async fn put_blob(&self, bytes: &[u8], _now: i64) -> Result<String, StoreError> {
        // Blob bytes land via the blob backend first (rename-only
        // publish); the snapshots row is inserted separately (see
        // `complete_page`), so a crash leaves an orphan blob, never a
        // dangling row.
        self.blobs.put(None, bytes).await
    }

    /// Store `bytes` as a content-addressed snapshot (blob file + row)
    /// and return its id (`sha256:<hex>`). Identical bodies dedup to
    /// one file and one row (data-model §4). Retained for S1-era
    /// callers; the crawl driver uses `put_blob` + `complete_page`.
    pub async fn put_snapshot(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        let snapshot_id = self.put_blob(bytes, now).await?;
        let relpath = Self::blob_relpath(&snapshot_id)?;
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (ct, size) = (content_type.map(str::to_string), bytes.len() as i64);
        let snapshot_id_rc = snapshot_id.clone();
        self.retry_busy(|| async {
            sqlx::query(
                "INSERT OR IGNORE INTO snapshots(snapshot_id, content_type, size_bytes, blob_relpath, created_at) \
                 VALUES(?1, ?2, ?3, ?4, ?5)",
            )
            .bind(&snapshot_id_rc)
            .bind(&ct)
            .bind(size)
            .bind(&relpath)
            .bind(now)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await?;
        Ok(snapshot_id)
    }

    /// Allocate the next per-scope seq from `seq_counters` (atomic
    /// INSERT…ON CONFLICT…RETURNING; distinct values across processes,
    /// gaps acceptable after crash-retry). Replaces the former
    /// `MAX(seq)` subquery scans on the hot write path.
    async fn alloc_seq(pool: &SqlitePool, scope: &str) -> Result<i64, sqlx::Error> {
        let row = sqlx::query(
            "INSERT INTO seq_counters(scope, next) VALUES(?1, 1) \
             ON CONFLICT(scope) DO UPDATE SET next = next + 1 RETURNING next",
        )
        .bind(scope)
        .fetch_one(pool)
        .await?;
        Ok(row.get("next"))
    }

    /// Body bytes for a snapshot id, or `None` when no blob file
    /// exists for it.
    pub async fn get_snapshot_body(
        &self,
        snapshot_id: &str,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        self.blobs.get(snapshot_id).await
    }

    /// Enqueue canonical URLs for a job at `depth` (seeds = 0).
    /// Duplicates already present for the job are ignored; returns how
    /// many rows were newly inserted. Callers canonicalise first
    /// (`nyx-crawl::canonicalize_url`); the store trusts its input.
    pub async fn enqueue_frontier(
        &self,
        job_id: &str,
        urls: &[String],
        depth: i64,
        now: i64,
    ) -> Result<usize, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (job_id, urls) = (job_id.to_string(), urls.to_vec());
        self.retry_busy(|| async {
            let mut inserted = 0usize;
            for url in &urls {
                let res = sqlx::query(
                    "INSERT OR IGNORE INTO frontier(job_id, url, depth, state, attempts, next_attempt_at, created_at, updated_at) \
                     VALUES(?1, ?2, ?3, 'queued', 0, ?4, ?4, ?4)",
                )
                .bind(&job_id)
                .bind(url)
                .bind(depth)
                .bind(now)
                .execute(&pool)
                .await?;
                inserted += res.rows_affected() as usize;
            }
            Ok::<usize, sqlx::Error>(inserted)
        })
        .await
    }

    /// Atomically claim the next frontier URL for `owner`: the oldest
    /// (shallowest-depth first) queued URL whose `next_attempt_at` is
    /// due, or a `fetching` URL whose lease has expired (crash/resume
    /// reclaim — expiry is strict `lease_until < now`, as in S1). The
    /// single guarded UPDATE…RETURNING makes double-claims impossible
    /// across processes.
    pub async fn claim_frontier(
        &self,
        job_id: &str,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<FrontierClaim>, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (job_id, owner) = (job_id.to_string(), owner.to_string());
        self.retry_busy(|| async {
            let row = sqlx::query(
                "UPDATE frontier SET state = 'fetching', lease_owner = ?1, \
                 lease_until = ?2 + ?3, fencing_token = fencing_token + 1, updated_at = ?2 \
                 WHERE job_id = ?4 AND url = ( \
                     SELECT url FROM frontier \
                     WHERE job_id = ?4 \
                       AND ((state = 'queued' AND next_attempt_at <= ?2) \
                            OR (state = 'fetching' AND (lease_until IS NULL OR lease_until < ?2))) \
                     ORDER BY depth ASC, created_at ASC, url ASC LIMIT 1 \
                 ) \
                 RETURNING url, depth, attempts, fencing_token",
            )
            .bind(&owner)
            .bind(now)
            .bind(lease_ttl_secs)
            .bind(&job_id)
            .fetch_optional(&pool)
            .await?;
            Ok::<Option<FrontierClaim>, sqlx::Error>(row.map(|r| FrontierClaim {
                job_id: job_id.clone(),
                url: r.get("url"),
                depth: r.get("depth"),
                attempts: r.get("attempts"),
                fencing_token: r.get("fencing_token"),
            }))
        })
        .await
    }

    /// Claim up to `n` frontier URLs in ONE transaction (fencing token
    /// incremented per item, shallowest-depth-first order preserved).
    /// Driver workers draw from a local queue refilled by this call,
    /// replacing one claim transaction per page with one per batch.
    pub async fn claim_frontier_batch(
        &self,
        job_id: &str,
        owner: &str,
        n: usize,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Vec<FrontierClaim>, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (job_id, owner) = (job_id.to_string(), owner.to_string());
        self.retry_busy(|| {
            let pool = pool.clone();
            let job_id = job_id.clone();
            let owner = owner.clone();
            async move {
                let mut tx = pool.begin().await?;
                let mut claims = Vec::new();
                for _ in 0..n {
                    let row = sqlx::query(
                        "UPDATE frontier SET state = 'fetching', lease_owner = ?1, \
                         lease_until = ?2 + ?3, fencing_token = fencing_token + 1, updated_at = ?2 \
                         WHERE job_id = ?4 AND url = ( \
                             SELECT url FROM frontier \
                             WHERE job_id = ?4 \
                               AND ((state = 'queued' AND next_attempt_at <= ?2) \
                                    OR (state = 'fetching' AND (lease_until IS NULL OR lease_until < ?2))) \
                             ORDER BY depth ASC, created_at ASC, url ASC LIMIT 1 \
                         ) \
                         RETURNING url, depth, attempts, fencing_token",
                    )
                    .bind(&owner)
                    .bind(now)
                    .bind(lease_ttl_secs)
                    .bind(&job_id)
                    .fetch_optional(&mut *tx)
                    .await?;
                    match row {
                        Some(r) => claims.push(FrontierClaim {
                            job_id: job_id.clone(),
                            url: r.get("url"),
                            depth: r.get("depth"),
                            attempts: r.get("attempts"),
                            fencing_token: r.get("fencing_token"),
                        }),
                        None => break,
                    }
                }
                tx.commit().await?;
                Ok::<Vec<FrontierClaim>, sqlx::Error>(claims)
            }
        })
        .await
    }

    /// Release a claim back to `queued` without recording an outcome
    /// (batched-claim drain on worker exit: items claimed into a local
    /// queue but never processed must not strand in `fetching` until
    /// lease expiry). Fencing-guarded; `Ok(false)` when stale.
    pub async fn release_frontier(
        &self,
        claim: &FrontierClaim,
        owner: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let affected = self
            .retry_busy(|| async {
                let res = sqlx::query(
                    "UPDATE frontier SET state = 'queued', lease_owner = NULL, \
                     lease_until = NULL, updated_at = ?1 \
                     WHERE job_id = ?2 AND url = ?3 AND state = 'fetching' \
                       AND lease_owner = ?4 AND fencing_token = ?5",
                )
                .bind(now)
                .bind(&claim.job_id)
                .bind(&claim.url)
                .bind(owner)
                .bind(claim.fencing_token)
                .execute(&pool)
                .await?;
                Ok::<u64, sqlx::Error>(res.rows_affected())
            })
            .await?;
        Ok(affected == 1)
    }

    /// Record the outcome of a claimed frontier URL. Fencing-guarded
    /// (owner + token + `fetching`): a stale owner gets `Ok(false)`
    /// and changes nothing. Success marks the row `done`; failure
    /// requeues retryable outcomes with attempt backoff while
    /// attempts < 3 and otherwise marks `failed`. Either way the
    /// `pages` row is upserted (idempotent under busy-retry).
    pub async fn complete_frontier(
        &self,
        claim: &FrontierClaim,
        owner: &str,
        outcome: &FrontierOutcome,
        now: i64,
    ) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (claim, owner, outcome) = (claim.clone(), owner.to_string(), outcome.clone());
        self.retry_busy(|| async {
            let (job_id, url, token) = (&claim.job_id, &claim.url, claim.fencing_token);
            // Fencing touch: proves current ownership before any write.
            let touched = sqlx::query(
                "UPDATE frontier SET updated_at = ?1 \
                 WHERE job_id = ?2 AND url = ?3 AND state = 'fetching' \
                   AND lease_owner = ?4 AND fencing_token = ?5",
            )
            .bind(now)
            .bind(job_id)
            .bind(url)
            .bind(&owner)
            .bind(token)
            .execute(&pool)
            .await?;
            if touched.rows_affected() == 0 {
                return Ok::<bool, sqlx::Error>(false);
            }
            let affected = match &outcome {
                FrontierOutcome::Success {
                    status,
                    final_url,
                    snapshot_id,
                    simhash,
                } => {
                    sqlx::query(
                        "INSERT INTO pages(job_id, url, final_url, status, snapshot_id, simhash, error_kind, fetched_at) \
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7) \
                         ON CONFLICT(job_id, url) DO UPDATE SET \
                             final_url = excluded.final_url, status = excluded.status, \
                             snapshot_id = excluded.snapshot_id, simhash = excluded.simhash, \
                             error_kind = NULL, fetched_at = excluded.fetched_at",
                    )
                    .bind(job_id)
                    .bind(url)
                    .bind(final_url)
                    .bind(status)
                    .bind(snapshot_id)
                    .bind(*simhash as i64)
                    .bind(now)
                    .execute(&pool)
                    .await?;
                    sqlx::query(
                        "UPDATE frontier SET state = 'done', lease_owner = NULL, \
                         lease_until = NULL, updated_at = ?5 \
                         WHERE job_id = ?1 AND url = ?2 AND state = 'fetching' \
                           AND lease_owner = ?3 AND fencing_token = ?4",
                    )
                    .bind(job_id)
                    .bind(url)
                    .bind(&owner)
                    .bind(token)
                    .bind(now)
                    .execute(&pool)
                    .await?
                    .rows_affected()
                }
                FrontierOutcome::Failure {
                    error_kind,
                    retryable,
                    status,
                } => {
                    sqlx::query(
                        "INSERT INTO pages(job_id, url, final_url, status, snapshot_id, simhash, error_kind, fetched_at) \
                         VALUES(?1, ?2, ?2, ?3, NULL, NULL, ?4, ?5) \
                         ON CONFLICT(job_id, url) DO UPDATE SET \
                             final_url = excluded.final_url, status = excluded.status, \
                             snapshot_id = excluded.snapshot_id, simhash = excluded.simhash, \
                             error_kind = excluded.error_kind, fetched_at = excluded.fetched_at",
                    )
                    .bind(job_id)
                    .bind(url)
                    .bind(status)
                    .bind(error_kind)
                    .bind(now)
                    .execute(&pool)
                    .await?;
                    let attempts_new = claim.attempts + 1;
                    if *retryable && attempts_new < 3 {
                        let backoff = 10i64 << (attempts_new - 1).min(3);
                        sqlx::query(
                            "UPDATE frontier SET state = 'queued', attempts = ?5, \
                             next_attempt_at = ?6, lease_owner = NULL, lease_until = NULL, \
                             updated_at = ?7 \
                             WHERE job_id = ?1 AND url = ?2 AND state = 'fetching' \
                               AND lease_owner = ?3 AND fencing_token = ?4",
                        )
                        .bind(job_id)
                        .bind(url)
                        .bind(&owner)
                        .bind(token)
                        .bind(attempts_new)
                        .bind(now + backoff)
                        .bind(now)
                        .execute(&pool)
                        .await?
                        .rows_affected()
                    } else {
                        sqlx::query(
                            "UPDATE frontier SET state = 'failed', attempts = ?5, \
                             lease_owner = NULL, lease_until = NULL, updated_at = ?6 \
                             WHERE job_id = ?1 AND url = ?2 AND state = 'fetching' \
                               AND lease_owner = ?3 AND fencing_token = ?4",
                        )
                        .bind(job_id)
                        .bind(url)
                        .bind(&owner)
                        .bind(token)
                        .bind(attempts_new)
                        .bind(now)
                        .execute(&pool)
                        .await?
                        .rows_affected()
                    }
                }
            };
            Ok(affected == 1)
        })
        .await
    }

    /// Complete one claimed page atomically (Batch C2-fix): in ONE
    /// transaction under one write-lock hold — fencing-guarded frontier
    /// completion + `pages` upsert + snapshot row (when supplied) +
    /// dataset append (Success + dataset configured) + `job_events`
    /// insert. Atomicity subsumes the Batch B/C2 append-before-complete
    /// ordering (commit `250c393`): crash before commit leaves the
    /// frontier row `fetching` (lease reclaim refetches it); crash
    /// after commit leaves done+dataset+event all present. There is no
    /// window with a done page missing its dataset item.
    ///
    /// The blob FILE must already exist (see [`Store::put_blob`],
    /// temp+fsync+rename before this call), so the transaction never
    /// references a missing blob; a crash before commit orphans the
    /// blob for GC instead of dangling a row.
    ///
    /// Returns `completed=false` (changing nothing) when the claim is
    /// stale (owner/token mismatch), mirroring `complete_frontier`.
    pub async fn complete_page(
        &self,
        input: &CompletePage<'_>,
    ) -> Result<CompletePageResult, StoreError> {
        // Validate/derive the snapshot relpath before the transaction.
        let snapshot_relpath = match &input.snapshot {
            Some(snap) => Some(Self::blob_relpath(snap.snapshot_id)?),
            None => None,
        };
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let claim = input.claim.clone();
        let owner = input.owner.to_string();
        let outcome = input.outcome.clone();
        let dataset = input.dataset.map(str::to_string);
        let payload = input.payload.map(str::to_string);
        let snapshot = input.snapshot.as_ref().map(|snap| {
            (
                snap.snapshot_id.to_string(),
                snap.content_type.map(str::to_string),
                snap.size_bytes,
            )
        });
        let (event, now) = (
            input.event.map(|(k, v)| (k.to_string(), v.to_string())),
            input.now,
        );
        let links: Vec<String> = input.links.to_vec();
        let link_depth = input.link_depth;
        self.retry_busy(|| {
            let pool = pool.clone();
            let claim = claim.clone();
            let owner = owner.clone();
            let outcome = outcome.clone();
            let dataset = dataset.clone();
            let payload = payload.clone();
            let snapshot = snapshot.clone();
            let snapshot_relpath = snapshot_relpath.clone();
            let event = event.clone();
            let links = links.clone();
            async move {
                let mut tx = pool.begin().await?;
                let (job_id, url, token) = (&claim.job_id, &claim.url, claim.fencing_token);
                // Fencing touch: proves current ownership before any write.
                let touched = sqlx::query(
                    "UPDATE frontier SET updated_at = ?1 \
                     WHERE job_id = ?2 AND url = ?3 AND state = 'fetching' \
                       AND lease_owner = ?4 AND fencing_token = ?5",
                )
                .bind(now)
                .bind(job_id)
                .bind(url)
                .bind(&owner)
                .bind(token)
                .execute(&mut *tx)
                .await?;
                if touched.rows_affected() == 0 {
                    // Stale claim: roll back by dropping the tx.
                    return Ok::<CompletePageResult, sqlx::Error>(CompletePageResult {
                        completed: false,
                        dataset_appended: false,
                        links_enqueued: 0,
                    });
                }
                let affected = match &outcome {
                    FrontierOutcome::Success {
                        status,
                        final_url,
                        snapshot_id,
                        simhash,
                    } => {
                        sqlx::query(
                            "INSERT INTO pages(job_id, url, final_url, status, snapshot_id, simhash, error_kind, fetched_at) \
                             VALUES(?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7) \
                             ON CONFLICT(job_id, url) DO UPDATE SET \
                                 final_url = excluded.final_url, status = excluded.status, \
                                 snapshot_id = excluded.snapshot_id, simhash = excluded.simhash, \
                                 error_kind = NULL, fetched_at = excluded.fetched_at",
                        )
                        .bind(job_id)
                        .bind(url)
                        .bind(final_url)
                        .bind(status)
                        .bind(snapshot_id)
                        .bind(*simhash as i64)
                        .bind(now)
                        .execute(&mut *tx)
                        .await?;
                        sqlx::query(
                            "UPDATE frontier SET state = 'done', lease_owner = NULL, \
                              lease_until = NULL, updated_at = ?5 \
                              WHERE job_id = ?1 AND url = ?2 AND state = 'fetching' \
                                AND lease_owner = ?3 AND fencing_token = ?4",
                        )
                        .bind(job_id)
                        .bind(url)
                        .bind(&owner)
                        .bind(token)
                        .bind(now)
                        .execute(&mut *tx)
                        .await?
                        .rows_affected()
                    }
                    FrontierOutcome::Failure {
                        error_kind,
                        retryable,
                        status,
                    } => {
                        sqlx::query(
                            "INSERT INTO pages(job_id, url, final_url, status, snapshot_id, simhash, error_kind, fetched_at) \
                             VALUES(?1, ?2, ?2, ?3, NULL, NULL, ?4, ?5) \
                             ON CONFLICT(job_id, url) DO UPDATE SET \
                                 final_url = excluded.final_url, status = excluded.status, \
                                 snapshot_id = excluded.snapshot_id, simhash = excluded.simhash, \
                                 error_kind = excluded.error_kind, fetched_at = excluded.fetched_at",
                        )
                        .bind(job_id)
                        .bind(url)
                        .bind(status)
                        .bind(error_kind)
                        .bind(now)
                        .execute(&mut *tx)
                        .await?;
                        let attempts_new = claim.attempts + 1;
                        if *retryable && attempts_new < 3 {
                            let backoff = 10i64 << (attempts_new - 1).min(3);
                            sqlx::query(
                                "UPDATE frontier SET state = 'queued', attempts = ?5, \
                                  next_attempt_at = ?6, lease_owner = NULL, lease_until = NULL, \
                                  updated_at = ?7 \
                                  WHERE job_id = ?1 AND url = ?2 AND state = 'fetching' \
                                    AND lease_owner = ?3 AND fencing_token = ?4",
                            )
                            .bind(job_id)
                            .bind(url)
                            .bind(&owner)
                            .bind(token)
                            .bind(attempts_new)
                            .bind(now + backoff)
                            .bind(now)
                            .execute(&mut *tx)
                            .await?
                            .rows_affected()
                        } else {
                            sqlx::query(
                                "UPDATE frontier SET state = 'failed', attempts = ?5, \
                                  lease_owner = NULL, lease_until = NULL, updated_at = ?6 \
                                  WHERE job_id = ?1 AND url = ?2 AND state = 'fetching' \
                                    AND lease_owner = ?3 AND fencing_token = ?4",
                            )
                            .bind(job_id)
                            .bind(url)
                            .bind(&owner)
                            .bind(token)
                            .bind(attempts_new)
                            .bind(now)
                            .execute(&mut *tx)
                            .await?
                            .rows_affected()
                        }
                    }
                };
                if affected != 1 {
                    return Ok::<CompletePageResult, sqlx::Error>(CompletePageResult {
                        completed: false,
                        dataset_appended: false,
                        links_enqueued: 0,
                    });
                }
                // Snapshot row (blob file already landed via put_blob).
                if let (Some((snap_id, content_type, size)), Some(relpath)) =
                    (&snapshot, &snapshot_relpath)
                {
                    if matches!(outcome, FrontierOutcome::Success { .. }) {
                        sqlx::query(
                            "INSERT OR IGNORE INTO snapshots(snapshot_id, content_type, size_bytes, blob_relpath, created_at) \
                             VALUES(?1, ?2, ?3, ?4, ?5)",
                        )
                        .bind(snap_id)
                        .bind(content_type)
                        .bind(*size)
                        .bind(relpath)
                        .bind(now)
                        .execute(&mut *tx)
                        .await?;
                    }
                }
                // Dataset append (Success only; idempotent on PK).
                let mut dataset_appended = false;
                if let (Some(dataset_name), FrontierOutcome::Success { snapshot_id, .. }) =
                    (&dataset, &outcome)
                {
                    let scope = format!("dataset:{job_id}");
                    let seq_row = sqlx::query(
                        "INSERT INTO seq_counters(scope, next) VALUES(?1, 1) \
                         ON CONFLICT(scope) DO UPDATE SET next = next + 1 RETURNING next",
                    )
                    .bind(&scope)
                    .fetch_one(&mut *tx)
                    .await?;
                    let seq: i64 = seq_row.get("next");
                    let res = sqlx::query(
                        "INSERT OR IGNORE INTO dataset_items(job_id, dataset, url_key, snapshot_id, seq, payload, created_at) \
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    )
                    .bind(job_id)
                    .bind(dataset_name)
                    .bind(url)
                    .bind(snapshot_id.as_deref().unwrap_or_default())
                    .bind(seq)
                    .bind(&payload)
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
                    dataset_appended = res.rows_affected() == 1;
                }
                // Folded link enqueue (same transaction; Success only,
                // and only reached when `affected == 1` above).
                let mut links_enqueued = 0usize;
                if matches!(outcome, FrontierOutcome::Success { .. }) {
                    for url in &links {
                        let res = sqlx::query(
                            "INSERT OR IGNORE INTO frontier(job_id, url, depth, state, attempts, next_attempt_at, created_at, updated_at) \
                             VALUES(?1, ?2, ?3, 'queued', 0, ?4, ?4, ?4)",
                        )
                        .bind(job_id)
                        .bind(url)
                        .bind(link_depth)
                        .bind(now)
                        .execute(&mut *tx)
                        .await?;
                        links_enqueued += res.rows_affected() as usize;
                    }
                }
                // Durable job event (same transaction, when configured).
                if let Some((event_kind, event_payload)) = &event {
                let scope = format!("events:{job_id}");
                let seq_row = sqlx::query(
                    "INSERT INTO seq_counters(scope, next) VALUES(?1, 1) \
                 ON CONFLICT(scope) DO UPDATE SET next = next + 1 RETURNING next",
                )
                .bind(&scope)
                .fetch_one(&mut *tx)
                .await?;
                let seq: i64 = seq_row.get("next");
                sqlx::query(
                    "INSERT INTO job_events(job_id, seq, kind, payload, created_at) \
                     VALUES(?1, ?2, ?3, ?4, ?5)",
                )
                .bind(job_id)
                .bind(seq)
                .bind(event_kind)
                .bind(event_payload)
                .bind(now)
                .execute(&mut *tx)
                .await?;
                }
                tx.commit().await?;
                Ok(CompletePageResult {
                    completed: true,
                    dataset_appended,
                    links_enqueued,
                })
            }
        })
        .await
    }

    /// Frontier row counts per state for one job.
    pub async fn frontier_counts(&self, job_id: &str) -> Result<FrontierCounts, StoreError> {
        let rows = sqlx::query(
            "SELECT state, COUNT(*) AS n FROM frontier WHERE job_id = ?1 GROUP BY state",
        )
        .bind(job_id)
        .fetch_all(&self.pool)
        .await?;
        let mut counts = FrontierCounts::default();
        for row in rows {
            let state: String = row.get("state");
            let n: i64 = row.get("n");
            match state.as_str() {
                "queued" => counts.queued = n,
                "fetching" => counts.fetching = n,
                "done" => counts.done = n,
                "failed" => counts.failed = n,
                _ => {}
            }
        }
        Ok(counts)
    }

    /// Run `make` until it succeeds, the error is non-busy, or the bounded
    /// retry budget (exponential backoff from 25ms) is exhausted.
    async fn retry_busy<T, F, Fut>(&self, mut make: F) -> Result<T, StoreError>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T, sqlx::Error>>,
    {
        let mut attempt = 0u32;
        loop {
            match make().await {
                Ok(v) => return Ok(v),
                Err(e) => {
                    if is_busy(&e) && attempt < self.max_retries {
                        let backoff = 25u64 << attempt.min(4);
                        tokio::time::sleep(Duration::from_millis(backoff)).await;
                        attempt += 1;
                        continue;
                    }
                    return Err(e.into());
                }
            }
        }
    }

    /// Insert a job, or return the existing job id when `idempotency_key`
    /// was already submitted (24h replay discipline lives at the surface;
    /// the store guarantees the row-level uniqueness the replay relies on).
    pub async fn enqueue_job(
        &self,
        job_id: &str,
        op: &str,
        spec: &str,
        idempotency_key: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        self.enqueue_job_inner(job_id, op, spec, idempotency_key, None, None, now)
            .await
    }

    /// Like [`SqliteStore::enqueue_job`] with v4 attribution: the
    /// submitting principal and bound dataset are stamped on the row
    /// (idempotent replay returns the original row untouched).
    #[allow(clippy::too_many_arguments)]
    pub async fn enqueue_job_for_principal(
        &self,
        job_id: &str,
        op: &str,
        spec: &str,
        idempotency_key: Option<&str>,
        submitted_by: Option<&str>,
        dataset: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        self.enqueue_job_inner(
            job_id,
            op,
            spec,
            idempotency_key,
            submitted_by,
            dataset,
            now,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn enqueue_job_inner(
        &self,
        job_id: &str,
        op: &str,
        spec: &str,
        idempotency_key: Option<&str>,
        submitted_by: Option<&str>,
        dataset: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (job_id, op, spec, key) = (
            job_id.to_string(),
            op.to_string(),
            spec.to_string(),
            idempotency_key.map(str::to_string),
        );
        let (submitted_by, dataset) = (
            submitted_by.map(str::to_string),
            dataset.map(str::to_string),
        );
        self.retry_busy(move || {
            let pool = pool.clone();
            let job_id_c = job_id.clone();
            let op_c = op.clone();
            let spec_c = spec.clone();
            let key_c = key.clone();
            let sub_c = submitted_by.clone();
            let ds_c = dataset.clone();
            async move {
                match &key_c {
                    Some(k) => {
                        sqlx::query(
                            "INSERT OR IGNORE INTO jobs(id, op, spec, idempotency_key, submitted_by, dataset, created_at, updated_at) \
                             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                        )
                        .bind(&job_id_c)
                        .bind(&op_c)
                        .bind(&spec_c)
                        .bind(k)
                        .bind(&sub_c)
                        .bind(&ds_c)
                        .bind(now)
                        .execute(&pool)
                        .await?;
                        let row = sqlx::query("SELECT id FROM jobs WHERE idempotency_key = ?1")
                            .bind(k)
                            .fetch_one(&pool)
                            .await?;
                        Ok::<String, sqlx::Error>(row.get("id"))
                    }
                    None => {
                        sqlx::query(
                            "INSERT INTO jobs(id, op, spec, submitted_by, dataset, created_at, updated_at) \
                             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                        )
                        .bind(&job_id_c)
                        .bind(&op_c)
                        .bind(&spec_c)
                        .bind(&sub_c)
                        .bind(&ds_c)
                        .bind(now)
                        .execute(&pool)
                        .await?;
                        Ok::<String, sqlx::Error>(job_id_c.clone())
                    }
                }
            }
        })
        .await
    }

    /// Atomically claim the oldest claimable job (queued, or running with
    /// an expired lease after a crash) for `owner`. The single guarded
    /// UPDATE makes double-claims impossible across processes.
    ///
    /// Lease boundary (S1, recorded in spike-s1-plan.md): expiry is
    /// strict — a running job is reclaimable iff `lease_until < now`;
    /// at `now == lease_until` the lease is still valid. There is no
    /// heartbeat/renewal API in the spike (`heartbeat_at` is stamped at
    /// claim only), so a job must finish within its TTL or fencing
    /// rejects its completion after a takeover.
    pub async fn claim_next_job(
        &self,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<JobClaim>, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let owner = owner.to_string();
        self.retry_busy(|| async {
            let row = sqlx::query(
                "UPDATE jobs SET state = 'running', lease_owner = ?1, \
                 lease_until = ?2 + ?3, heartbeat_at = ?2, \
                 fencing_token = fencing_token + 1, updated_at = ?2 \
                 WHERE id = ( \
                     SELECT id FROM jobs \
                     WHERE state = 'queued' \
                        OR (state = 'running' AND (lease_until IS NULL OR lease_until < ?2)) \
                     ORDER BY created_at ASC LIMIT 1 \
                 ) \
                 RETURNING id, fencing_token",
            )
            .bind(&owner)
            .bind(now)
            .bind(lease_ttl_secs)
            .fetch_optional(&pool)
            .await?;
            Ok::<Option<JobClaim>, sqlx::Error>(row.map(|r| JobClaim {
                job_id: r.get("id"),
                fencing_token: r.get("fencing_token"),
            }))
        })
        .await
    }

    /// Complete a claimed job; succeeds only for the current lease holder
    /// (matching owner + fencing token). Stale owners get `Ok(false)`.
    pub async fn complete_job(
        &self,
        claim: &JobClaim,
        owner: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.finish_job(claim, owner, "completed", now).await
    }

    /// Fail a claimed job (same fencing guard as completion).
    pub async fn fail_job(
        &self,
        claim: &JobClaim,
        owner: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.finish_job(claim, owner, "failed", now).await
    }

    async fn finish_job(
        &self,
        claim: &JobClaim,
        owner: &str,
        state: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (job_id, token, owner_s, state_s) = (
            claim.job_id.clone(),
            claim.fencing_token,
            owner.to_string(),
            state.to_string(),
        );
        let affected = self
            .retry_busy(|| async {
                let res = sqlx::query(
                    "UPDATE jobs SET state = ?1, updated_at = ?2 \
                     WHERE id = ?3 AND state = 'running' AND lease_owner = ?4 AND fencing_token = ?5",
                )
                .bind(&state_s)
                .bind(now)
                .bind(&job_id)
                .bind(&owner_s)
                .bind(token)
                .execute(&pool)
                .await?;
                Ok::<u64, sqlx::Error>(res.rows_affected())
            })
            .await?;
        Ok(affected == 1)
    }

    /// Append one dataset item; `Ok(false)` when `(job_id, url_key)` was
    /// already appended (the kill-9/resume idempotence key).
    pub async fn append_dataset_item(
        &self,
        job_id: &str,
        dataset: &str,
        url_key: &str,
        snapshot_id: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.append_dataset_item_with_payload(job_id, dataset, url_key, snapshot_id, None, now)
            .await
    }

    /// Append one dataset item with an optional extraction payload
    /// (Batch 3: extract.batch / reprocess rows carry payload JSON;
    /// crawl markdown rows keep NULL via [`SqliteStore::append_dataset_item`]).
    pub async fn append_dataset_item_with_payload(
        &self,
        job_id: &str,
        dataset: &str,
        url_key: &str,
        snapshot_id: &str,
        payload: Option<&str>,
        now: i64,
    ) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (job_id, dataset, url_key, snapshot_id, payload) = (
            job_id.to_string(),
            dataset.to_string(),
            url_key.to_string(),
            snapshot_id.to_string(),
            payload.map(str::to_string),
        );
        let scope = format!("dataset:{job_id}");
        let affected = self
            .retry_busy(move || {
                let pool = pool.clone();
                let job_id = job_id.clone();
                let scope = scope.clone();
                let dataset = dataset.clone();
                let url_key = url_key.clone();
                let snapshot_id = snapshot_id.clone();
                let payload = payload.clone();
                async move {
                    let seq = Self::alloc_seq(&pool, &scope).await?;
                    let res = sqlx::query(
                        "INSERT OR IGNORE INTO dataset_items(job_id, dataset, url_key, snapshot_id, seq, payload, created_at) \
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    )
                    .bind(&job_id)
                    .bind(&dataset)
                    .bind(&url_key)
                    .bind(&snapshot_id)
                    .bind(seq)
                    .bind(&payload)
                    .bind(now)
                    .execute(&pool)
                    .await?;
                    Ok::<u64, sqlx::Error>(res.rows_affected())
                }
            })
            .await?;
        Ok(affected == 1)
    }

    /// Items in a dataset (by name), across all producing jobs.
    pub async fn dataset_item_count(&self, dataset: &str) -> Result<i64, StoreError> {
        let row = sqlx::query("SELECT COUNT(*) AS n FROM dataset_items WHERE dataset = ?1")
            .bind(dataset)
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get("n"))
    }

    /// Keyset page of dataset items in stable append order
    /// `(created_at, seq, url_key)`; `after` is the last row's key.
    /// Backs REST item streaming + exports (Batch 3).
    pub async fn list_dataset_items_page(
        &self,
        dataset: &str,
        after: Option<(i64, i64, String)>,
        limit: usize,
    ) -> Result<Vec<DatasetItemRecord>, StoreError> {
        let (a_created, a_seq, a_url) = match &after {
            Some((c, sq, u)) => (Some(*c), Some(*sq), Some(u.clone())),
            None => (None, None, None),
        };
        let rows = sqlx::query(
            "SELECT seq, url_key, snapshot_id, payload, created_at FROM dataset_items \
             WHERE dataset = ?1 \
               AND (?2 IS NULL OR (created_at, seq, url_key) > (?2, ?3, ?4)) \
             ORDER BY created_at ASC, seq ASC, url_key ASC LIMIT ?5",
        )
        .bind(dataset)
        .bind(a_created)
        .bind(a_seq)
        .bind(a_url)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| DatasetItemRecord {
                seq: r.get("seq"),
                url_key: r.get("url_key"),
                snapshot_id: r.get("snapshot_id"),
                payload: r.get("payload"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// Corpus-scoped items page: `caller` None = unscoped
    /// (owner/operator); Some(pid) keeps only items whose producing
    /// job was submitted by that principal (§6 corpus rule: items
    /// carry job_id, jobs carry submitted_by).
    pub async fn list_dataset_items_page_scoped(
        &self,
        caller: Option<&str>,
        dataset: &str,
        after: Option<(i64, i64, String)>,
        limit: usize,
    ) -> Result<Vec<DatasetItemRecord>, StoreError> {
        let Some(pid) = caller else {
            return self.list_dataset_items_page(dataset, after, limit).await;
        };
        let (a_created, a_seq, a_url) = match &after {
            Some((c, sq, u)) => (Some(*c), Some(*sq), Some(u.clone())),
            None => (None, None, None),
        };
        let rows = sqlx::query(
            "SELECT di.seq, di.url_key, di.snapshot_id, di.payload, di.created_at \
             FROM dataset_items di JOIN jobs j ON j.id = di.job_id \
             WHERE di.dataset = ?1 AND j.submitted_by = ?6 \
               AND (?2 IS NULL OR (di.created_at, di.seq, di.url_key) > (?2, ?3, ?4)) \
             ORDER BY di.created_at ASC, di.seq ASC, di.url_key ASC LIMIT ?5",
        )
        .bind(dataset)
        .bind(a_created)
        .bind(a_seq)
        .bind(a_url)
        .bind(limit as i64)
        .bind(pid)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| DatasetItemRecord {
                seq: r.get("seq"),
                url_key: r.get("url_key"),
                snapshot_id: r.get("snapshot_id"),
                payload: r.get("payload"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// Number of dataset items appended for a job.
    pub async fn dataset_count(&self, job_id: &str) -> Result<i64, StoreError> {
        let row = sqlx::query("SELECT COUNT(*) AS n FROM dataset_items WHERE job_id = ?1")
            .bind(job_id)
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get("n"))
    }

    /// Number of dataset items appended for one (job, dataset) pair.
    pub async fn dataset_count_for(&self, job_id: &str, dataset: &str) -> Result<i64, StoreError> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS n FROM dataset_items WHERE job_id = ?1 AND dataset = ?2",
        )
        .bind(job_id)
        .bind(dataset)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.get("n"))
    }

    /// All page URLs recorded for a job, sorted ascending (bench
    /// read-back surface: set-hash assertions over crawl output).
    pub async fn sorted_page_urls(&self, job_id: &str) -> Result<Vec<String>, StoreError> {
        let rows = sqlx::query("SELECT url FROM pages WHERE job_id = ?1 ORDER BY url ASC")
            .bind(job_id)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(|r| r.get::<String, _>("url")).collect())
    }

    /// All dataset item URL keys for one (job, dataset) pair, sorted
    /// ascending. Distinctness is structural (`(job_id, url_key)` PK);
    /// callers assert set equality via a hash over this list.
    pub async fn sorted_dataset_urls(
        &self,
        job_id: &str,
        dataset: &str,
    ) -> Result<Vec<String>, StoreError> {
        let rows = sqlx::query(
            "SELECT url_key FROM dataset_items \
             WHERE job_id = ?1 AND dataset = ?2 ORDER BY url_key ASC",
        )
        .bind(job_id)
        .bind(dataset)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(|r| r.get::<String, _>("url_key")).collect())
    }

    /// Per-`error_kind` page counts for a job (failed pages carry a
    /// non-null `error_kind` in `pages`), ordered by error kind for
    /// deterministic reporting (bench failure-taxonomy rows).
    pub async fn page_failure_counts(
        &self,
        job_id: &str,
    ) -> Result<Vec<(String, i64)>, StoreError> {
        let rows = sqlx::query(
            "SELECT error_kind, COUNT(*) AS n FROM pages \
             WHERE job_id = ?1 AND error_kind IS NOT NULL \
             GROUP BY error_kind ORDER BY error_kind ASC",
        )
        .bind(job_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| (r.get::<String, _>("error_kind"), r.get::<i64, _>("n")))
            .collect())
    }

    /// Failed page URLs for a job with their `error_kind`, ordered by
    /// URL (bench per-page taxonomy rows need url+kind pairs).
    pub async fn sorted_failed_page_urls(
        &self,
        job_id: &str,
    ) -> Result<Vec<(String, String)>, StoreError> {
        let rows = sqlx::query(
            "SELECT url, error_kind FROM pages \
             WHERE job_id = ?1 AND error_kind IS NOT NULL ORDER BY url ASC",
        )
        .bind(job_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| (r.get::<String, _>("url"), r.get::<String, _>("error_kind")))
            .collect())
    }

    /// Append a durable `job_events` row (per-job monotonic `seq`).
    pub async fn record_event(
        &self,
        job_id: &str,
        kind: &str,
        payload: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (job_id, kind, payload) = (job_id.to_string(), kind.to_string(), payload.to_string());
        let scope = format!("events:{job_id}");
        self.retry_busy(|| async {
            let seq = Self::alloc_seq(&pool, &scope).await?;
            sqlx::query(
                "INSERT INTO job_events(job_id, seq, kind, payload, created_at) \
                 VALUES(?1, ?2, ?3, ?4, ?5)",
            )
            .bind(&job_id)
            .bind(seq)
            .bind(&kind)
            .bind(&payload)
            .bind(now)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await
    }

    /// Append many job events in ONE transaction (consecutive seqs
    /// from the events counter). Returns rows inserted. Callers buffer
    /// progress events and flush periodically; see the crawl driver
    /// for the durability tradeoff this batching makes.
    pub async fn record_events_batch(
        &self,
        job_id: &str,
        events: &[(String, String)],
        now: i64,
    ) -> Result<usize, StoreError> {
        if events.is_empty() {
            return Ok(0);
        }
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (job_id, events) = (job_id.to_string(), events.to_vec());
        self.retry_busy(|| {
            let pool = pool.clone();
            let job_id = job_id.clone();
            let events = events.clone();
            async move {
                let mut tx = pool.begin().await?;
                let scope = format!("events:{job_id}");
                let mut inserted = 0usize;
                for (kind, payload) in &events {
                    let seq_row = sqlx::query(
                        "INSERT INTO seq_counters(scope, next) VALUES(?1, 1) \
                         ON CONFLICT(scope) DO UPDATE SET next = next + 1 RETURNING next",
                    )
                    .bind(&scope)
                    .fetch_one(&mut *tx)
                    .await?;
                    let seq: i64 = seq_row.get("next");
                    sqlx::query(
                        "INSERT INTO job_events(job_id, seq, kind, payload, created_at) \
                         VALUES(?1, ?2, ?3, ?4, ?5)",
                    )
                    .bind(&job_id)
                    .bind(seq)
                    .bind(kind)
                    .bind(payload)
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
                    inserted += 1;
                }
                tx.commit().await?;
                Ok::<usize, sqlx::Error>(inserted)
            }
        })
        .await
    }

    /// Create or replace a schedule row (SPIKE/test setup helper). Routed
    /// through the same busy-retry discipline as every other write.
    pub async fn create_schedule(
        &self,
        id: &str,
        op: &str,
        spec: &str,
        every_seconds: i64,
        next_due: i64,
    ) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (id, op, spec) = (id.to_string(), op.to_string(), spec.to_string());
        self.retry_busy(|| async {
            sqlx::query(
                "INSERT OR REPLACE INTO schedules(id, op, spec, every_seconds, next_due, enabled) \
                 VALUES(?1, ?2, ?3, ?4, ?5, 1)",
            )
            .bind(&id)
            .bind(&op)
            .bind(&spec)
            .bind(every_seconds)
            .bind(next_due)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await
    }

    /// Acquire (or renew) the scheduler lease. Returns the fencing token
    /// on success — incremented on every takeover — or `None` while a
    /// live lease is held by another owner.
    pub async fn acquire_scheduler_lease(
        &self,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<i64>, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let owner = owner.to_string();
        self.retry_busy(|| async {
            let row = sqlx::query(
                "INSERT INTO scheduler_lease(id, owner, lease_until, fencing_token, updated_at) \
                 VALUES(1, ?1, ?2 + ?3, 1, ?2) \
                 ON CONFLICT(id) DO UPDATE SET \
                     owner = excluded.owner, \
                     lease_until = excluded.lease_until, \
                     fencing_token = scheduler_lease.fencing_token + 1, \
                     updated_at = excluded.updated_at \
                 WHERE scheduler_lease.lease_until < ?2 OR scheduler_lease.owner = ?1 \
                 RETURNING fencing_token",
            )
            .bind(&owner)
            .bind(now)
            .bind(lease_ttl_secs)
            .fetch_optional(&pool)
            .await?;
            Ok::<Option<i64>, sqlx::Error>(row.map(|r| r.get("fencing_token")))
        })
        .await
    }

    /// Fire every due scheduled instant up to `now`, at most
    /// `max_per_schedule` instants per schedule in one call. Each instant
    /// inserts its job under a deterministic idempotency key
    /// (`schedule:{id}:{instant}`), so racing tickers cannot double-fire.
    /// Returns the number of jobs inserted. Errors `LeaseLost` unless the
    /// caller holds the current scheduler lease.
    pub async fn fire_due_schedules(
        &self,
        owner: &str,
        fencing_token: i64,
        max_per_schedule: usize,
        now: i64,
    ) -> Result<usize, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let owner = owner.to_string();
        self.retry_busy(move || {
            let pool = pool.clone();
            let owner = owner.clone();
            async move {
                let lease = sqlx::query(
                    "SELECT fencing_token, lease_until FROM scheduler_lease WHERE id = 1 AND owner = ?1",
                )
                .bind(&owner)
                .fetch_optional(&pool)
                .await?;
                let held = lease
                    .as_ref()
                    .map(|r| {
                        r.get::<i64, _>("fencing_token") == fencing_token
                            && r.get::<i64, _>("lease_until") >= now
                    })
                    .unwrap_or(false);
                if !held {
                    // Marker: handled by the outer check below via a
                    // sentinel row count; see `fire_due_inner`.
                    return Ok::<FireOutcome, sqlx::Error>(FireOutcome::LeaseLost);
                }
                let rows = sqlx::query(
                    "SELECT id, op, spec, every_seconds, next_due FROM schedules \
                     WHERE enabled = 1 AND every_seconds IS NOT NULL AND next_due <= ?1 ORDER BY next_due ASC",
                )
                .bind(now)
                .fetch_all(&pool)
                .await?;
                let mut inserted = 0usize;
                for row in rows {
                    let sid: String = row.get("id");
                    let op: String = row.get("op");
                    let spec: String = row.get("spec");
                    let every: i64 = row.get("every_seconds");
                    let mut due: i64 = row.get("next_due");
                    let mut fired = 0usize;
                    while due <= now && fired < max_per_schedule {
                        let key = format!("schedule:{sid}:{due}");
                        let job_id = format!("job_{sid}_{due}");
                        let res = sqlx::query(
                            "INSERT OR IGNORE INTO jobs(id, op, spec, idempotency_key, created_at, updated_at) \
                             VALUES(?1, ?2, ?3, ?4, ?5, ?5)",
                        )
                        .bind(&job_id)
                        .bind(&op)
                        .bind(&spec)
                        .bind(&key)
                        .bind(now)
                        .execute(&pool)
                        .await?;
                        inserted += res.rows_affected() as usize;
                        due += every;
                        fired += 1;
                    }
                    sqlx::query("UPDATE schedules SET next_due = ?1 WHERE id = ?2")
                        .bind(due)
                        .bind(&sid)
                        .execute(&pool)
                        .await?;
                }
                Ok(FireOutcome::Fired(inserted))
            }
        })
        .await
        .map(|outcome| match outcome {
            FireOutcome::Fired(n) => Ok(n),
            FireOutcome::LeaseLost => Err(StoreError::LeaseLost),
        })?
    }

    // -----------------------------------------------------------------
    // Phase 2 Batch 1 platform ops (v4): jobs read/cancel, principals,
    // audit, usage, schedules CRUD, monitors/diffs, webhooks, datasets.
    // All writes follow the S1 pattern (write lock + bounded busy-retry);
    // times are explicit unix seconds / day strings from the caller.
    // -----------------------------------------------------------------

    /// Read one job row with frontier-derived counters.
    pub async fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT j.id, j.op, j.state, j.spec, j.submitted_by, j.dataset, \
                    j.created_at, j.updated_at, \
                    (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'done') AS pages, \
                    (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'queued') AS queued, \
                    (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'failed') AS errors \
             FROM jobs j WHERE j.id = ?1",
        )
        .bind(job_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| job_row(&r)))
    }

    /// List jobs newest-first, optionally filtered by state.
    pub async fn list_jobs(
        &self,
        limit: usize,
        state: Option<&str>,
    ) -> Result<Vec<JobRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT j.id, j.op, j.state, j.spec, j.submitted_by, j.dataset, \
                    j.created_at, j.updated_at, \
                    (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'done') AS pages, \
                    (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'queued') AS queued, \
                    (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'failed') AS errors \
             FROM jobs j WHERE (?1 IS NULL OR j.state = ?1) \
             ORDER BY j.created_at DESC, j.id DESC LIMIT ?2",
        )
        .bind(state)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(job_row).collect())
    }

    /// Cancel a queued/running job (guarded transition; a running job's
    /// worker completion is fencing-rejected afterwards). `Ok(false)`
    /// when the job is missing or already terminal.
    pub async fn cancel_job(&self, job_id: &str, now: i64) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let job_id = job_id.to_string();
        let affected = self
            .retry_busy(move || {
                let pool = pool.clone();
                let job_id = job_id.clone();
                async move {
                    let res = sqlx::query(
                        "UPDATE jobs SET state = 'canceled', updated_at = ?1 \
                         WHERE id = ?2 AND state IN ('queued', 'running')",
                    )
                    .bind(now)
                    .bind(&job_id)
                    .execute(&pool)
                    .await?;
                    Ok::<u64, sqlx::Error>(res.rows_affected())
                }
            })
            .await?;
        Ok(affected == 1)
    }

    /// Insert a principal row (caller supplies id + key hashes).
    pub async fn create_principal(&self, rec: &PrincipalRecord) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let rec = rec.clone();
        self.retry_busy(move || {
            let pool = pool.clone();
            let rec = rec.clone();
            async move {
                sqlx::query(
                    "INSERT INTO principals(id, name, kind, scopes_json, budget_json, \
                     api_key_hash, api_key_lookup_hash, revoked, created_at) \
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )
                .bind(&rec.id)
                .bind(&rec.name)
                .bind(&rec.kind)
                .bind(serde_json::to_string(&rec.scopes).unwrap_or_else(|_| "[]".into()))
                .bind(serde_json::to_string(&rec.budget).unwrap_or_else(|_| "{}".into()))
                .bind(&rec.api_key_hash)
                .bind(&rec.api_key_lookup_hash)
                .bind(i64::from(rec.revoked))
                .bind(rec.created_at)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            }
        })
        .await
    }

    /// Fetch a principal by id (revoked rows included).
    pub async fn get_principal(&self, id: &str) -> Result<Option<PrincipalRecord>, StoreError> {
        let row = sqlx::query("SELECT * FROM principals WHERE id = ?1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| row_to_principal(&r)))
    }

    /// Fetch a principal by unique name.
    pub async fn get_principal_by_name(
        &self,
        name: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError> {
        let row = sqlx::query("SELECT * FROM principals WHERE name = ?1")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| row_to_principal(&r)))
    }

    /// List non-revoked principals, oldest first.
    pub async fn list_principals(&self) -> Result<Vec<PrincipalRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM principals WHERE revoked = 0 ORDER BY created_at ASC, id ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(row_to_principal).collect())
    }

    /// Find a principal by API-key lookup hash (sha256 of the token).
    pub async fn find_principal_by_key_lookup(
        &self,
        lookup_hash: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError> {
        let row = sqlx::query("SELECT * FROM principals WHERE api_key_lookup_hash = ?1")
            .bind(lookup_hash)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| row_to_principal(&r)))
    }

    /// Revoke a principal (idempotent flag set). `Ok(false)` if absent.
    pub async fn revoke_principal(&self, id: &str, _now: i64) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let id = id.to_string();
        let affected = self
            .retry_busy(move || {
                let pool = pool.clone();
                let id = id.clone();
                async move {
                    let res = sqlx::query("UPDATE principals SET revoked = 1 WHERE id = ?1")
                        .bind(&id)
                        .execute(&pool)
                        .await?;
                    Ok::<u64, sqlx::Error>(res.rows_affected())
                }
            })
            .await?;
        Ok(affected == 1)
    }

    /// Append one audit row; returns its id.
    pub async fn append_audit(
        &self,
        principal_id: &str,
        action: &str,
        target: &str,
        decision: &str,
        detail_json: &str,
        now: i64,
    ) -> Result<i64, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (principal_id, action, target, decision, detail_json) = (
            principal_id.to_string(),
            action.to_string(),
            target.to_string(),
            decision.to_string(),
            detail_json.to_string(),
        );
        self.retry_busy(move || {
            let pool = pool.clone();
            let principal_id = principal_id.clone();
            let action = action.clone();
            let target = target.clone();
            let decision = decision.clone();
            let detail_json = detail_json.clone();
            async move {
                let row = sqlx::query(
                    "INSERT INTO audit_log(principal_id, action, target, decision, detail_json, created_at) \
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6) RETURNING id",
                )
                .bind(&principal_id)
                .bind(&action)
                .bind(&target)
                .bind(&decision)
                .bind(&detail_json)
                .bind(now)
                .fetch_one(&pool)
                .await?;
                // RETURNING (not last_insert_rowid()): the pool may run
                // the scalar on a different connection than the insert.
                Ok::<i64, sqlx::Error>(row.get("id"))
            }
        })
        .await
    }

    /// List audit rows newest-first (bounded).
    pub async fn list_audit(&self, limit: usize) -> Result<Vec<AuditRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, principal_id, action, target, decision, detail_json, created_at \
             FROM audit_log ORDER BY id DESC LIMIT ?1",
        )
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| AuditRecord {
                id: r.get("id"),
                principal_id: r.get("principal_id"),
                action: r.get("action"),
                target: r.get("target"),
                decision: r.get("decision"),
                detail_json: r.get("detail_json"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// Add usage counters for (principal, day) — upsert.
    pub async fn increment_usage(
        &self,
        principal_id: &str,
        day: &str,
        pages: i64,
        requests: i64,
    ) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (principal_id, day) = (principal_id.to_string(), day.to_string());
        self.retry_busy(move || {
            let pool = pool.clone();
            let principal_id = principal_id.clone();
            let day = day.clone();
            async move {
                sqlx::query(
                    "INSERT INTO usage_daily(principal_id, day, pages, requests) VALUES(?1, ?2, ?3, ?4) \
                     ON CONFLICT(principal_id, day) DO UPDATE SET \
                       pages = pages + excluded.pages, requests = requests + excluded.requests",
                )
                .bind(&principal_id)
                .bind(&day)
                .bind(pages)
                .bind(requests)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            }
        })
        .await
    }

    /// Atomic conditional reservation: record the hold only if it
    /// fits every capped dimension (fresh-row guard via
    /// INSERT...SELECT...WHERE, conflict guard via DO UPDATE...WHERE).
    /// Returns true iff the hold was recorded. Releasing a hold is a
    /// negative `increment_usage`.
    pub async fn try_reserve_usage(
        &self,
        principal_id: &str,
        day: &str,
        pages: i64,
        requests: i64,
        max_pages: Option<i64>,
        max_requests: Option<i64>,
    ) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (principal_id, day) = (principal_id.to_string(), day.to_string());
        self.retry_busy(move || {
            let pool = pool.clone();
            let principal_id = principal_id.clone();
            let day = day.clone();
            async move {
                let res = sqlx::query(
                    "INSERT INTO usage_daily(principal_id, day, pages, requests) \
                     SELECT ?1, ?2, ?3, ?4 \
                     WHERE (?5 IS NULL OR ?3 <= ?5) AND (?6 IS NULL OR ?4 <= ?6) \
                     ON CONFLICT(principal_id, day) DO UPDATE SET \
                       pages = pages + excluded.pages, \
                       requests = requests + excluded.requests \
                     WHERE (?5 IS NULL OR usage_daily.pages + excluded.pages <= ?5) \
                       AND (?6 IS NULL OR usage_daily.requests + excluded.requests <= ?6)",
                )
                .bind(&principal_id)
                .bind(&day)
                .bind(pages)
                .bind(requests)
                .bind(max_pages)
                .bind(max_requests)
                .execute(&pool)
                .await?;
                Ok::<bool, sqlx::Error>(res.rows_affected() > 0)
            }
        })
        .await
    }

    /// Atomic LLM reservation (Batch 4): record the call+token
    /// hold only if it fits every capped LLM dimension. Mirrors
    /// [`Self::try_reserve_usage`] under the write lock so parallel
    /// calls cannot overshoot a cap.
    pub async fn try_reserve_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls: i64,
        tokens: i64,
        max_calls: Option<i64>,
        max_tokens: Option<i64>,
    ) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (principal_id, day) = (principal_id.to_string(), day.to_string());
        self.retry_busy(move || {
            let pool = pool.clone();
            let principal_id = principal_id.clone();
            let day = day.clone();
            async move {
                let res = sqlx::query(
                    "INSERT INTO usage_daily(principal_id, day, pages, requests, llm_calls, llm_tokens) \
                     SELECT ?1, ?2, 0, 0, ?3, ?4 \
                     WHERE (?5 IS NULL OR ?3 <= ?5) AND (?6 IS NULL OR ?4 <= ?6) \
                     ON CONFLICT(principal_id, day) DO UPDATE SET \
                       llm_calls = llm_calls + excluded.llm_calls, \
                       llm_tokens = llm_tokens + excluded.llm_tokens \
                     WHERE (?5 IS NULL OR usage_daily.llm_calls + excluded.llm_calls <= ?5) \
                       AND (?6 IS NULL OR usage_daily.llm_tokens + excluded.llm_tokens <= ?6)",
                )
                .bind(&principal_id)
                .bind(&day)
                .bind(calls)
                .bind(tokens)
                .bind(max_calls)
                .bind(max_tokens)
                .execute(&pool)
                .await?;
                Ok::<bool, sqlx::Error>(res.rows_affected() > 0)
            }
        })
        .await
    }

    /// Adjust LLM counters unconditionally (settle/release):
    /// INSERT-or-add deltas, which may be negative.
    pub async fn adjust_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls_delta: i64,
        tokens_delta: i64,
    ) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (principal_id, day) = (principal_id.to_string(), day.to_string());
        self.retry_busy(move || {
            let pool = pool.clone();
            let principal_id = principal_id.clone();
            let day = day.clone();
            async move {
                sqlx::query(
                    "INSERT INTO usage_daily(principal_id, day, pages, requests, llm_calls, llm_tokens) VALUES(?1, ?2, 0, 0, ?3, ?4) \
                     ON CONFLICT(principal_id, day) DO UPDATE SET \
                       llm_calls = llm_calls + excluded.llm_calls, \
                       llm_tokens = llm_tokens + excluded.llm_tokens",
                )
                .bind(&principal_id)
                .bind(&day)
                .bind(calls_delta)
                .bind(tokens_delta)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            }
        })
        .await
    }

    /// Append one `llm_usage` ledger row; returns its id.
    pub async fn record_llm_usage(&self, rec: &LlmUsageRecordRow) -> Result<i64, StoreError> {
        let _guard = self.write_lock.lock().await;
        let res = sqlx::query(
            "INSERT INTO llm_usage(principal_id, op, provider, model, prompt_tokens, \
             completion_tokens, total_tokens, reported, estimated_tokens, created_at) \
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )
        .bind(&rec.principal_id)
        .bind(&rec.op)
        .bind(&rec.provider)
        .bind(&rec.model)
        .bind(rec.prompt_tokens)
        .bind(rec.completion_tokens)
        .bind(rec.total_tokens)
        .bind(i64::from(rec.reported))
        .bind(rec.estimated_tokens)
        .bind(rec.created_at)
        .execute(&self.pool)
        .await?;
        Ok(res.last_insert_rowid())
    }

    /// Newest-first `llm_usage` rows for a principal.
    pub async fn list_llm_usage(
        &self,
        principal_id: &str,
        limit: usize,
    ) -> Result<Vec<LlmUsageRecordRow>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, principal_id, op, provider, model, prompt_tokens, \
             completion_tokens, total_tokens, reported, estimated_tokens, created_at \
             FROM llm_usage WHERE principal_id = ?1 ORDER BY id DESC LIMIT ?2",
        )
        .bind(principal_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| LlmUsageRecordRow {
                id: r.get("id"),
                principal_id: r.get("principal_id"),
                op: r.get("op"),
                provider: r.get("provider"),
                model: r.get("model"),
                prompt_tokens: r.get("prompt_tokens"),
                completion_tokens: r.get("completion_tokens"),
                total_tokens: r.get("total_tokens"),
                reported: r.get::<i64, _>("reported") != 0,
                estimated_tokens: r.get("estimated_tokens"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// Usage counters for (principal, day); zeros when absent.
    pub async fn get_usage(
        &self,
        principal_id: &str,
        day: &str,
    ) -> Result<UsageRecord, StoreError> {
        let row = sqlx::query(
            "SELECT principal_id, day, pages, requests, llm_calls, llm_tokens FROM usage_daily \
             WHERE principal_id = ?1 AND day = ?2",
        )
        .bind(principal_id)
        .bind(day)
        .fetch_optional(&self.pool)
        .await?;
        Ok(match row {
            Some(r) => UsageRecord {
                principal_id: r.get("principal_id"),
                day: r.get("day"),
                pages: r.get("pages"),
                requests: r.get("requests"),
                llm_calls: r.get("llm_calls"),
                llm_tokens: r.get("llm_tokens"),
            },
            None => UsageRecord {
                principal_id: principal_id.to_string(),
                day: day.to_string(),
                pages: 0,
                requests: 0,
                llm_calls: 0,
                llm_tokens: 0,
            },
        })
    }

    /// Insert a full v4 schedule row (cron and/or interval).
    pub async fn create_schedule_full(&self, rec: &ScheduleRecord) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let rec = rec.clone();
        self.retry_busy(move || {
            let pool = pool.clone();
            let rec = rec.clone();
            async move {
                sqlx::query(
                    "INSERT OR REPLACE INTO schedules(id, op, spec, cron_expr, every_seconds, dataset, next_due, enabled, created_at, created_by) \
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )
                .bind(&rec.id)
                .bind(&rec.op)
                .bind(&rec.spec)
                .bind(&rec.cron_expr)
                .bind(rec.every_seconds)
                .bind(&rec.dataset)
                .bind(rec.next_due)
                .bind(i64::from(rec.enabled))
                .bind(rec.created_at)
                .bind(&rec.created_by)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            }
        })
        .await
    }

    /// Fetch one schedule by id.
    pub async fn get_schedule(&self, id: &str) -> Result<Option<ScheduleRecord>, StoreError> {
        let row = sqlx::query("SELECT * FROM schedules WHERE id = ?1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| schedule_row(&r)))
    }

    /// List all schedules, next-due ascending.
    pub async fn list_schedules(&self) -> Result<Vec<ScheduleRecord>, StoreError> {
        let rows = sqlx::query("SELECT * FROM schedules ORDER BY next_due ASC, id ASC")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(schedule_row).collect())
    }

    /// Enabled schedules due at or before `now` (either firing basis).
    pub async fn list_due_schedules(&self, now: i64) -> Result<Vec<ScheduleRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM schedules WHERE enabled = 1 AND next_due <= ?1 \
             ORDER BY next_due ASC, id ASC",
        )
        .bind(now)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(schedule_row).collect())
    }

    /// Advance a schedule's next due instant (scheduler-owned).
    pub async fn update_schedule_next_due(
        &self,
        id: &str,
        next_due: i64,
    ) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let id = id.to_string();
        let affected = self
            .retry_busy(move || {
                let pool = pool.clone();
                let id = id.clone();
                async move {
                    let res = sqlx::query("UPDATE schedules SET next_due = ?1 WHERE id = ?2")
                        .bind(next_due)
                        .bind(&id)
                        .execute(&pool)
                        .await?;
                    Ok::<u64, sqlx::Error>(res.rows_affected())
                }
            })
            .await?;
        Ok(affected == 1)
    }

    /// Delete a schedule row. `Ok(false)` when absent.
    pub async fn delete_schedule(&self, id: &str) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let id = id.to_string();
        let affected = self
            .retry_busy(move || {
                let pool = pool.clone();
                let id = id.clone();
                async move {
                    let res = sqlx::query("DELETE FROM schedules WHERE id = ?1")
                        .bind(&id)
                        .execute(&pool)
                        .await?;
                    Ok::<u64, sqlx::Error>(res.rows_affected())
                }
            })
            .await?;
        Ok(affected == 1)
    }

    /// Insert a monitor row.
    pub async fn create_monitor(&self, rec: &MonitorRecord) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let rec = rec.clone();
        self.retry_busy(move || {
            let pool = pool.clone();
            let rec = rec.clone();
            async move {
                sqlx::query(
                    "INSERT OR REPLACE INTO monitors(id, targets_json, threshold, webhook_id, enabled, check_interval_secs, last_checked_at, last_error, created_at) \
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )
                .bind(&rec.id)
                .bind(serde_json::to_string(&rec.targets).unwrap_or_else(|_| "[]".into()))
                .bind(rec.threshold as i64)
                .bind(&rec.webhook_id)
                .bind(i64::from(rec.enabled))
                .bind(rec.check_interval_secs)
                .bind(rec.last_checked_at)
                .bind(&rec.last_error)
                .bind(rec.created_at)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            }
        })
        .await
    }

    /// List monitors, oldest first.
    pub async fn list_monitors(&self) -> Result<Vec<MonitorRecord>, StoreError> {
        let rows = sqlx::query("SELECT * FROM monitors ORDER BY created_at ASC, id ASC")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(monitor_row).collect())
    }

    /// Append one diff event for a monitor.
    pub async fn append_diff(&self, rec: &DiffRecord) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let rec = rec.clone();
        self.retry_busy(move || {
            let pool = pool.clone();
            let rec = rec.clone();
            async move {
                sqlx::query(
                    "INSERT INTO diffs(id, monitor_id, url, snapshot_before, snapshot_after, simhash_distance, created_at) \
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )
                .bind(&rec.id)
                .bind(&rec.monitor_id)
                .bind(&rec.url)
                .bind(&rec.snapshot_before)
                .bind(&rec.snapshot_after)
                .bind(rec.simhash_distance as i64)
                .bind(rec.created_at)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            }
        })
        .await
    }

    /// List diffs for one monitor, newest first (bounded).
    pub async fn list_diffs(
        &self,
        monitor_id: &str,
        limit: usize,
    ) -> Result<Vec<DiffRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM diffs WHERE monitor_id = ?1 ORDER BY created_at DESC, id DESC LIMIT ?2",
        )
        .bind(monitor_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| DiffRecord {
                id: r.get("id"),
                monitor_id: r.get("monitor_id"),
                url: r.get("url"),
                snapshot_before: r.get("snapshot_before"),
                snapshot_after: r.get("snapshot_after"),
                simhash_distance: r.get::<i64, _>("simhash_distance") as u32,
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// Keyset page of diffs for one monitor, newest first;
    /// `after` is the last row's `(created_at, id)` cursor key.
    pub async fn list_diffs_page(
        &self,
        monitor_id: &str,
        after: Option<(i64, String)>,
        limit: usize,
    ) -> Result<Vec<DiffRecord>, StoreError> {
        let (a_created, a_id) = match &after {
            Some((c, id)) => (Some(*c), Some(id.clone())),
            None => (None, None),
        };
        let rows = sqlx::query(
            "SELECT * FROM diffs \
             WHERE monitor_id = ?1 \
               AND (?2 IS NULL OR (created_at, id) < (?2, ?3)) \
             ORDER BY created_at DESC, id DESC LIMIT ?4",
        )
        .bind(monitor_id)
        .bind(a_created)
        .bind(a_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| DiffRecord {
                id: r.get("id"),
                monitor_id: r.get("monitor_id"),
                url: r.get("url"),
                snapshot_before: r.get("snapshot_before"),
                snapshot_after: r.get("snapshot_after"),
                simhash_distance: r.get::<i64, _>("simhash_distance") as u32,
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// Insert a webhook registration row (`secret_hash` is the stored
    /// verifier — never plaintext; Batch 3 reconciles delivery signing).
    pub async fn create_webhook(&self, rec: &WebhookRecord) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let rec = rec.clone();
        self.retry_busy(move || {
            let pool = pool.clone();
            let rec = rec.clone();
            async move {
                sqlx::query(
                    "INSERT OR REPLACE INTO webhooks(id, url, events_json, secret_hash, secret, allow_private, enabled, created_at) \
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                )
                .bind(&rec.id)
                .bind(&rec.url)
                .bind(serde_json::to_string(&rec.events).unwrap_or_else(|_| "[]".into()))
                .bind(&rec.secret_hash)
                .bind(&rec.secret)
                .bind(i64::from(rec.allow_private))
                .bind(i64::from(rec.enabled))
                .bind(rec.created_at)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            }
        })
        .await
    }

    /// List webhook registrations, oldest first.
    pub async fn list_webhooks(&self) -> Result<Vec<WebhookRecord>, StoreError> {
        let rows = sqlx::query("SELECT * FROM webhooks ORDER BY created_at ASC, id ASC")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(webhook_row).collect())
    }

    /// Revoke a webhook: hard-delete the row when no delivery history
    /// exists; otherwise disable it (`enabled = 0`) so retained
    /// deliveries keep resolving their FK (Batch 3 retention rule).
    /// `Ok(false)` when the webhook is absent.
    pub async fn delete_webhook(&self, id: &str) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let id = id.to_string();
        let affected = self
            .retry_busy(move || {
                let pool = pool.clone();
                let id = id.clone();
                async move {
                    let count: i64 =
                        sqlx::query_scalar("SELECT COUNT(*) FROM deliveries WHERE webhook_id = ?1")
                            .bind(&id)
                            .fetch_one(&pool)
                            .await?;
                    let res = if count > 0 {
                        sqlx::query("UPDATE webhooks SET enabled = 0 WHERE id = ?1")
                            .bind(&id)
                            .execute(&pool)
                            .await?
                    } else {
                        sqlx::query("DELETE FROM webhooks WHERE id = ?1")
                            .bind(&id)
                            .execute(&pool)
                            .await?
                    };
                    Ok::<u64, sqlx::Error>(res.rows_affected())
                }
            })
            .await?;
        Ok(affected == 1)
    }

    /// Create a dataset entity if absent (by unique name); returns its id.
    pub async fn create_dataset(
        &self,
        id: &str,
        name: &str,
        now: i64,
    ) -> Result<String, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (id, name) = (id.to_string(), name.to_string());
        self.retry_busy(move || {
            let pool = pool.clone();
            let id = id.clone();
            let name = name.clone();
            async move {
                sqlx::query(
                    "INSERT OR IGNORE INTO datasets(id, name, created_at, updated_at) VALUES(?1, ?2, ?3, ?3)",
                )
                .bind(&id)
                .bind(&name)
                .bind(now)
                .execute(&pool)
                .await?;
                let row = sqlx::query("SELECT id FROM datasets WHERE name = ?1")
                    .bind(&name)
                    .fetch_one(&pool)
                    .await?;
                Ok::<String, sqlx::Error>(row.get("id"))
            }
        })
        .await
    }

    /// Fetch a dataset entity by name (with live item count).
    pub async fn get_dataset_by_name(
        &self,
        name: &str,
    ) -> Result<Option<DatasetRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT d.id, d.name, d.created_at, d.updated_at, \
                    (SELECT COUNT(*) FROM dataset_items i WHERE i.dataset = d.name) AS item_count \
             FROM datasets d WHERE d.name = ?1",
        )
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| dataset_row(&r)))
    }

    /// Fetch a dataset entity by id (with live item count).
    pub async fn get_dataset_by_id(&self, id: &str) -> Result<Option<DatasetRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT d.id, d.name, d.created_at, d.updated_at, \
                    (SELECT COUNT(*) FROM dataset_items i WHERE i.dataset = d.name) AS item_count \
             FROM datasets d WHERE d.id = ?1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| dataset_row(&r)))
    }

    /// List dataset entities, name ascending (with live item counts).
    pub async fn list_datasets(&self) -> Result<Vec<DatasetRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT d.id, d.name, d.created_at, d.updated_at, \
                    (SELECT COUNT(*) FROM dataset_items i WHERE i.dataset = d.name) AS item_count \
             FROM datasets d ORDER BY d.name ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(dataset_row).collect())
    }

    /// Append a dataset version row; `version_seq` is computed as
    /// max+1 within the dataset in the same statement. Returns the row.
    pub async fn create_dataset_version(
        &self,
        rec: &DatasetVersionRecord,
    ) -> Result<DatasetVersionRecord, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let rec = rec.clone();
        let rec_base = rec.clone();
        let created = self
            .retry_busy(move || {
                let pool = pool.clone();
                let rec = rec.clone();
                async move {
                    let seq_row = sqlx::query(
                        "INSERT INTO dataset_versions(id, dataset_id, version_seq, job_id, recipe_hash, pipeline_version, options_hash, coverage_json, created_at) \
                         VALUES(?1, ?2, (SELECT COALESCE(MAX(version_seq), 0) + 1 FROM dataset_versions WHERE dataset_id = ?2), ?3, ?4, ?5, ?6, ?7, ?8) \
                         RETURNING version_seq",
                    )
                    .bind(&rec.id)
                    .bind(&rec.dataset_id)
                    .bind(&rec.job_id)
                    .bind(&rec.recipe_hash)
                    .bind(&rec.pipeline_version)
                    .bind(&rec.options_hash)
                    .bind(&rec.coverage_json)
                    .bind(rec.created_at)
                    .fetch_one(&pool)
                    .await?;
                    Ok::<i64, sqlx::Error>(seq_row.get("version_seq"))
                }
            })
            .await?;
        Ok(DatasetVersionRecord {
            version_seq: created,
            ..rec_base
        })
    }

    /// List a dataset's versions, sequence ascending.
    pub async fn list_dataset_versions(
        &self,
        dataset_id: &str,
    ) -> Result<Vec<DatasetVersionRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM dataset_versions WHERE dataset_id = ?1 ORDER BY version_seq ASC",
        )
        .bind(dataset_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| DatasetVersionRecord {
                id: r.get("id"),
                dataset_id: r.get("dataset_id"),
                version_seq: r.get("version_seq"),
                job_id: r.get("job_id"),
                recipe_hash: r.get("recipe_hash"),
                pipeline_version: r.get("pipeline_version"),
                options_hash: r.get("options_hash"),
                coverage_json: r.get("coverage_json"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// Keyset-paginated job list (cursor = `(created_at, id)` of the
    /// last row of the previous page; newest-first). Optional state/op
    /// filters. Backs `GET /v1/jobs` opaque cursors (Batch 2).
    pub async fn list_jobs_keyset(
        &self,
        limit: usize,
        state: Option<&str>,
        op: Option<&str>,
        after: Option<(i64, String)>,
    ) -> Result<Vec<JobRecord>, StoreError> {
        let (after_at, after_id) = match &after {
            Some((at, id)) => (Some(*at), Some(id.clone())),
            None => (None, None),
        };
        let rows = sqlx::query(
            "SELECT j.id, j.op, j.state, j.spec, j.submitted_by, j.dataset, \
                    j.created_at, j.updated_at, \
                    (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'done') AS pages, \
                    (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'queued') AS queued, \
                    (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'failed') AS errors \
             FROM jobs j \
             WHERE (?1 IS NULL OR j.state = ?1) \
               AND (?2 IS NULL OR j.op = ?2) \
               AND (?3 IS NULL OR (j.created_at < ?3 OR (j.created_at = ?3 AND j.id < ?4))) \
             ORDER BY j.created_at DESC, j.id DESC LIMIT ?5",
        )
        .bind(state)
        .bind(op)
        .bind(after_at)
        .bind(after_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(job_row).collect())
    }

    /// Tail `job_events` for one job after `after_seq` (SSE resume
    /// cursor), ascending, bounded. Empty when caught up.
    pub async fn list_job_events(
        &self,
        job_id: &str,
        after_seq: i64,
        limit: usize,
    ) -> Result<Vec<JobEventRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT seq, kind, payload, created_at FROM job_events \
             WHERE job_id = ?1 AND seq > ?2 ORDER BY seq ASC LIMIT ?3",
        )
        .bind(job_id)
        .bind(after_seq)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| JobEventRecord {
                seq: r.get("seq"),
                kind: r.get("kind"),
                payload: r.get("payload"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// Fetch one monitor by id.
    pub async fn get_monitor(&self, id: &str) -> Result<Option<MonitorRecord>, StoreError> {
        let row = sqlx::query("SELECT * FROM monitors WHERE id = ?1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| monitor_row(&r)))
    }

    /// Record a monitor check outcome (last_checked_at + optional error).
    pub async fn update_monitor_checked(
        &self,
        id: &str,
        checked_at: i64,
        last_error: Option<&str>,
    ) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (id, last_error) = (id.to_string(), last_error.map(str::to_string));
        let affected = self
            .retry_busy(move || {
                let pool = pool.clone();
                let id = id.clone();
                let last_error = last_error.clone();
                async move {
                    let res = sqlx::query(
                        "UPDATE monitors SET last_checked_at = ?1, last_error = ?2 WHERE id = ?3",
                    )
                    .bind(checked_at)
                    .bind(&last_error)
                    .bind(&id)
                    .execute(&pool)
                    .await?;
                    Ok::<u64, sqlx::Error>(res.rows_affected())
                }
            })
            .await?;
        Ok(affected == 1)
    }

    /// Latest captured page baseline for a URL across all monitor jobs
    /// (`pages` rows under `monitor:{id}` job ids, newest fetched_at).
    pub async fn latest_page_by_url(&self, url: &str) -> Result<Option<PageBaseline>, StoreError> {
        let row = sqlx::query(
            "SELECT snapshot_id, simhash, final_url, status FROM pages \
             WHERE url = ?1 AND snapshot_id IS NOT NULL \
             ORDER BY fetched_at DESC LIMIT 1",
        )
        .bind(url)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| PageBaseline {
            snapshot_id: r.get("snapshot_id"),
            simhash: r.get::<i64, _>("simhash") as u64,
            final_url: r.get("final_url"),
            status: r.get("status"),
        }))
    }

    /// Upsert a page baseline row (monitor captures; job_id is the
    /// synthetic `monitor:{monitor_id}` job).
    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_page_baseline(
        &self,
        job_id: &str,
        url: &str,
        final_url: &str,
        status: i64,
        snapshot_id: &str,
        simhash: u64,
        now: i64,
    ) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (job_id, url, final_url, snapshot_id) = (
            job_id.to_string(),
            url.to_string(),
            final_url.to_string(),
            snapshot_id.to_string(),
        );
        self.retry_busy(move || {
            let pool = pool.clone();
            let job_id = job_id.clone();
            let url = url.clone();
            let final_url = final_url.clone();
            let snapshot_id = snapshot_id.clone();
            async move {
                sqlx::query(
                    "INSERT OR REPLACE INTO pages(job_id, url, final_url, status, snapshot_id, simhash, fetched_at) \
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )
                .bind(&job_id)
                .bind(&url)
                .bind(&final_url)
                .bind(status)
                .bind(&snapshot_id)
                .bind(simhash as i64)
                .bind(now)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            }
        })
        .await
    }

    /// Insert a webhook delivery row (attempt chain start).
    pub async fn create_delivery(&self, rec: &DeliveryRecord) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let rec = rec.clone();
        self.retry_busy(move || {
            let pool = pool.clone();
            let rec = rec.clone();
            async move {
                sqlx::query(
                    "INSERT INTO deliveries(id, webhook_id, event, payload_json, attempts, last_status, created_at, delivered_at) \
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                )
                .bind(&rec.id)
                .bind(&rec.webhook_id)
                .bind(&rec.event)
                .bind(&rec.payload_json)
                .bind(rec.attempts)
                .bind(rec.last_status)
                .bind(rec.created_at)
                .bind(rec.delivered_at)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            }
        })
        .await
    }

    /// Update a delivery row after an attempt (or chain completion).
    pub async fn update_delivery(
        &self,
        id: &str,
        attempts: i64,
        last_status: i64,
        delivered_at: Option<i64>,
    ) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let id = id.to_string();
        let affected = self
            .retry_busy(move || {
                let pool = pool.clone();
                let id = id.clone();
                async move {
                    let res = sqlx::query(
                        "UPDATE deliveries SET attempts = ?1, last_status = ?2, delivered_at = ?3 WHERE id = ?4",
                    )
                    .bind(attempts)
                    .bind(last_status)
                    .bind(delivered_at)
                    .bind(&id)
                    .execute(&pool)
                    .await?;
                    Ok::<u64, sqlx::Error>(res.rows_affected())
                }
            })
            .await?;
        Ok(affected == 1)
    }

    /// List deliveries for one webhook, newest first (bounded).
    pub async fn list_deliveries(
        &self,
        webhook_id: &str,
        limit: usize,
    ) -> Result<Vec<DeliveryRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, webhook_id, event, payload_json, attempts, last_status, created_at, delivered_at \
             FROM deliveries WHERE webhook_id = ?1 ORDER BY created_at DESC, id DESC LIMIT ?2",
        )
        .bind(webhook_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| DeliveryRecord {
                id: r.get("id"),
                webhook_id: r.get("webhook_id"),
                event: r.get("event"),
                payload_json: r.get("payload_json"),
                attempts: r.get("attempts"),
                last_status: r.get("last_status"),
                created_at: r.get("created_at"),
                delivered_at: r.get("delivered_at"),
            })
            .collect())
    }

    /// Delete deliveries created before `before` (dead-letter retention
    /// sweep; Batch 3 tick calls with now-7d). Returns rows deleted.
    pub async fn delete_old_deliveries(&self, before: i64) -> Result<u64, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let affected = self
            .retry_busy(move || {
                let pool = pool.clone();
                async move {
                    let res = sqlx::query("DELETE FROM deliveries WHERE created_at < ?1")
                        .bind(before)
                        .execute(&pool)
                        .await?;
                    Ok::<u64, sqlx::Error>(res.rows_affected())
                }
            })
            .await?;
        Ok(affected)
    }

    /// Insert (or replace) a versioned recipe artefact row (v9).
    /// The artefact is validated (JSON shape, forbidden
    /// executable keys, per-field strategy allowlist, id/hash
    /// agreement with the row) BEFORE the write — an
    /// off-allowlist artefact never lands in the store.
    pub async fn create_recipe_version(&self, rec: &RecipeVersionRecord) -> Result<(), StoreError> {
        validate_recipe_artefact_json(rec)?;
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let rec = rec.clone();
        self.retry_busy(move || {
            let pool = pool.clone();
            let rec = rec.clone();
            async move {
                sqlx::query(
                    "INSERT OR REPLACE INTO recipe_versions(id, version, recipe_hash, artefact_json, provenance_json, created_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .bind(&rec.id)
                .bind(rec.version)
                .bind(&rec.recipe_hash)
                .bind(&rec.artefact_json)
                .bind(&rec.provenance_json)
                .bind(rec.created_at)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            }
        })
        .await
    }

    /// Fetch one recipe artefact version by `(id, version)`.
    pub async fn get_recipe_version(
        &self,
        id: &str,
        version: i64,
    ) -> Result<Option<RecipeVersionRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT id, version, recipe_hash, artefact_json, provenance_json, created_at FROM recipe_versions WHERE id = ?1 AND version = ?2",
        )
        .bind(id)
        .bind(version)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| recipe_version_row(&r)))
    }

    /// Fetch the highest-version recipe artefact for `id`, if any.
    pub async fn latest_recipe_version(
        &self,
        id: &str,
    ) -> Result<Option<RecipeVersionRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT id, version, recipe_hash, artefact_json, provenance_json, created_at FROM recipe_versions WHERE id = ?1 ORDER BY version DESC LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| recipe_version_row(&r)))
    }

    /// List all recipe artefact versions, ordered `(id, version)`.
    pub async fn list_recipe_versions(&self) -> Result<Vec<RecipeVersionRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, version, recipe_hash, artefact_json, provenance_json, created_at FROM recipe_versions ORDER BY id, version",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(recipe_version_row).collect())
    }

    /// Insert (or replace) a recipe row.
    pub async fn create_recipe(&self, rec: &RecipeRecord) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let rec = rec.clone();
        self.retry_busy(move || {
            let pool = pool.clone();
            let rec = rec.clone();
            async move {
                sqlx::query(
                    "INSERT OR REPLACE INTO recipes(id, name, schema_json, created_at) VALUES(?1, ?2, ?3, ?4)",
                )
                .bind(&rec.id)
                .bind(&rec.name)
                .bind(&rec.schema_json)
                .bind(rec.created_at)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            }
        })
        .await
    }

    /// Fetch a recipe by id.
    pub async fn get_recipe(&self, id: &str) -> Result<Option<RecipeRecord>, StoreError> {
        let row =
            sqlx::query("SELECT id, name, schema_json, created_at FROM recipes WHERE id = ?1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|r| RecipeRecord {
            id: r.get("id"),
            name: r.get("name"),
            schema_json: r.get("schema_json"),
            created_at: r.get("created_at"),
        }))
    }

    /// Snapshot row metadata by id (artifact download).
    pub async fn get_snapshot(
        &self,
        snapshot_id: &str,
    ) -> Result<Option<SnapshotRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT snapshot_id, content_type, size_bytes, blob_relpath, created_at, \
             session_id, principal_id FROM snapshots WHERE snapshot_id = ?1",
        )
        .bind(snapshot_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| SnapshotRecord {
            snapshot_id: r.get("snapshot_id"),
            content_type: r.get("content_type"),
            size_bytes: r.get("size_bytes"),
            blob_relpath: r.get("blob_relpath"),
            created_at: r.get("created_at"),
            session_id: r.try_get("session_id").ok().flatten(),
            principal_id: r.try_get("principal_id").ok().flatten(),
        }))
    }

    /// Corpus-scoped recent snapshots: None caller = unscoped;
    /// Some(pid) keeps snapshots reachable from that principal's
    /// jobs via pages or dataset items, plus snapshots attributed
    /// directly to the principal (schema v7 session attribution, R9),
    /// plus sync-scrape snapshots whose origin row (schema v11,
    /// P4R-1) names this principal. Unattributed sync-scrape
    /// snapshots (written before v11 or without a creator) remain
    /// owner-visible only.
    pub async fn list_recent_snapshots_scoped(
        &self,
        caller: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SnapshotRecord>, StoreError> {
        let Some(pid) = caller else {
            return self.list_recent_snapshots(limit).await;
        };
        let rows = sqlx::query(
            "SELECT s.snapshot_id, s.content_type, s.size_bytes, s.blob_relpath, s.created_at, \
             s.session_id, s.principal_id FROM snapshots s \
             WHERE EXISTS (SELECT 1 FROM pages p JOIN jobs j ON j.id = p.job_id \
                           WHERE p.snapshot_id = s.snapshot_id AND j.submitted_by = ?1) \
                OR EXISTS (SELECT 1 FROM dataset_items i JOIN jobs j ON j.id = i.job_id \
                           WHERE i.snapshot_id = s.snapshot_id AND j.submitted_by = ?1) \
                OR EXISTS (SELECT 1 FROM snapshot_origins o \
                           WHERE o.snapshot_id = s.snapshot_id AND o.principal_id = ?1) \
                OR s.principal_id = ?1 \
             ORDER BY s.created_at DESC, s.snapshot_id DESC LIMIT ?2",
        )
        .bind(pid)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| SnapshotRecord {
                snapshot_id: r.get("snapshot_id"),
                content_type: r.get("content_type"),
                size_bytes: r.get("size_bytes"),
                blob_relpath: r.get("blob_relpath"),
                created_at: r.get("created_at"),
                session_id: r.try_get("session_id").ok().flatten(),
                principal_id: r.try_get("principal_id").ok().flatten(),
            })
            .collect())
    }

    /// Whether a snapshot exists in `caller`'s corpus (None caller:
    /// plain existence). Used by MCP `snapshot://` resource reads so
    /// other principals' snapshots surface as not-found.
    pub async fn snapshot_visible_to(
        &self,
        caller: Option<&str>,
        snapshot_id: &str,
    ) -> Result<bool, StoreError> {
        let row = match caller {
            None => {
                sqlx::query("SELECT EXISTS(SELECT 1 FROM snapshots WHERE snapshot_id = ?1) AS v")
                    .bind(snapshot_id)
                    .fetch_one(&self.pool)
                    .await?
            }
            Some(pid) => {
                sqlx::query(
                    "SELECT (EXISTS (SELECT 1 FROM pages p JOIN jobs j ON j.id = p.job_id \
                                     WHERE p.snapshot_id = ?1 AND j.submitted_by = ?2) \
                     OR EXISTS (SELECT 1 FROM dataset_items i JOIN jobs j ON j.id = i.job_id \
                                WHERE i.snapshot_id = ?1 AND j.submitted_by = ?2) \
                     OR EXISTS (SELECT 1 FROM snapshot_origins o \
                                WHERE o.snapshot_id = ?1 AND o.principal_id = ?2) \
                     OR EXISTS (SELECT 1 FROM snapshots s \
                                WHERE s.snapshot_id = ?1 AND s.principal_id = ?2)) AS v",
                )
                .bind(snapshot_id)
                .bind(pid)
                .fetch_one(&self.pool)
                .await?
            }
        };
        Ok(row.get::<i64, _>("v") != 0)
    }

    /// Most recent snapshot rows, newest first (MCP resources, P7).
    pub async fn list_recent_snapshots(
        &self,
        limit: usize,
    ) -> Result<Vec<SnapshotRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT snapshot_id, content_type, size_bytes, blob_relpath, created_at, \
             session_id, principal_id FROM snapshots ORDER BY created_at DESC, snapshot_id DESC LIMIT ?1",
        )
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| SnapshotRecord {
                snapshot_id: r.get("snapshot_id"),
                content_type: r.get("content_type"),
                size_bytes: r.get("size_bytes"),
                blob_relpath: r.get("blob_relpath"),
                created_at: r.get("created_at"),
                session_id: r.try_get("session_id").ok().flatten(),
                principal_id: r.try_get("principal_id").ok().flatten(),
            })
            .collect())
    }

    /// Store `bytes` as a snapshot attributed to a session + principal
    /// (R9: session-created snapshots MUST carry both ids — this is the
    /// only session snapshot insert path; there is no unattributed
    /// session snapshot). Returns the content-addressed snapshot id.
    pub async fn put_snapshot_attributed(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        session_id: &str,
        principal_id: &str,
        now: i64,
    ) -> Result<String, StoreError> {
        let snapshot_id = self.put_blob(bytes, now).await?;
        let relpath = Self::blob_relpath(&snapshot_id)?;
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (ct, size) = (content_type.map(str::to_string), bytes.len() as i64);
        let snapshot_id_rc = snapshot_id.clone();
        let (session_id, principal_id) = (session_id.to_string(), principal_id.to_string());
        self.retry_busy(|| async {
            sqlx::query(
                "INSERT INTO snapshots(snapshot_id, content_type, size_bytes, blob_relpath, \
                 created_at, session_id, principal_id) \
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7) \
                 ON CONFLICT(snapshot_id) DO NOTHING",
            )
            .bind(&snapshot_id_rc)
            .bind(&ct)
            .bind(size)
            .bind(&relpath)
            .bind(now)
            .bind(&session_id)
            .bind(&principal_id)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await?;
        Ok(snapshot_id)
    }

    /// Store `bytes` as a snapshot and, when both `principal_id`
    /// and `url` are supplied, record a sync-scrape origin row
    /// (schema v11, P4R-1) naming the creating principal and the
    /// requested URL. This is the write path for synchronous
    /// scrapes (REST/MCP `scrape`): the creating principal can
    /// later resolve the snapshot by URL and by id in the
    /// answer/recall corpus paths, while every other principal
    /// keeps indistinguishable not-found semantics. Content
    /// dedup is unchanged: identical bodies share one snapshot
    /// row, and a second principal scraping the same bytes gets
    /// their own origin row. `None` on either argument degrades
    /// to plain [`Store::put_snapshot`] (owner-visible only).
    pub async fn put_snapshot_with_origin(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        principal_id: Option<&str>,
        url: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        let snapshot_id = self.put_snapshot(bytes, content_type, now).await?;
        if let (Some(pid), Some(url)) = (principal_id, url) {
            let _guard = self.write_lock.lock().await;
            let pool = self.pool.clone();
            let (sid, pid, url) = (snapshot_id.clone(), pid.to_string(), url.to_string());
            self.retry_busy(|| async {
                sqlx::query(
                    "INSERT OR IGNORE INTO snapshot_origins(snapshot_id, principal_id, url, created_at) \
                     VALUES(?1, ?2, ?3, ?4)",
                )
                .bind(&sid)
                .bind(&pid)
                .bind(&url)
                .bind(now)
                .execute(&pool)
                .await?;
                Ok::<(), sqlx::Error>(())
            })
            .await?;
        }
        Ok(snapshot_id)
    }

    // --- sessions (schema v7, Phase 3 Batch 1) ---

    /// Insert a session row.
    pub async fn create_session(&self, rec: &SessionRecord) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let budget_json = serde_json::to_string(&rec.budget).unwrap_or_else(|_| "{}".into());
        let id = rec.id.clone();
        let pid = rec.principal_id.clone();
        let state = rec.state.clone();
        let engine = rec.engine.clone();
        let profile_id = rec.profile_id.clone();
        let (idle, hard) = (rec.idle_ttl_s, rec.hard_ttl_s);
        let (created, last) = (rec.created_at, rec.last_active_at);
        self.retry_busy(|| async {
            sqlx::query(
                "INSERT INTO sessions(id, principal_id, state, engine, profile_id, \
                 budget_json, idle_ttl_s, hard_ttl_s, created_at, last_active_at, \
                 pages_used, actions_run, current_url) \
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )
            .bind(&id)
            .bind(&pid)
            .bind(&state)
            .bind(&engine)
            .bind(&profile_id)
            .bind(&budget_json)
            .bind(idle)
            .bind(hard)
            .bind(created)
            .bind(last)
            .bind(rec.pages_used)
            .bind(rec.actions_run)
            .bind(&rec.current_url)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await?;
        Ok(())
    }

    /// Fetch a session row scoped to its owning principal (None = any
    /// principal, owner paths only). Cross-principal reads return
    /// `None` — not-found semantics, never existence leaks.
    pub async fn get_session(
        &self,
        session_id: &str,
        principal_id: Option<&str>,
    ) -> Result<Option<SessionRecord>, StoreError> {
        let row = match principal_id {
            Some(pid) => {
                sqlx::query(
                    "SELECT id, principal_id, state, engine, profile_id, budget_json, \
                     idle_ttl_s, hard_ttl_s, created_at, last_active_at, closed_at, \
                     pages_used, actions_run, current_url \
                     FROM sessions WHERE id = ?1 AND principal_id = ?2",
                )
                .bind(session_id)
                .bind(pid)
                .fetch_optional(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT id, principal_id, state, engine, profile_id, budget_json, \
                     idle_ttl_s, hard_ttl_s, created_at, last_active_at, closed_at, \
                     pages_used, actions_run, current_url \
                     FROM sessions WHERE id = ?1",
                )
                .bind(session_id)
                .fetch_optional(&self.pool)
                .await?
            }
        };
        Ok(row.map(|r| session_row(&r)))
    }

    /// Live (non-closed, non-failed) sessions for a principal, oldest first.
    pub async fn list_live_sessions(
        &self,
        principal_id: &str,
    ) -> Result<Vec<SessionRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, principal_id, state, engine, profile_id, budget_json, \
             idle_ttl_s, hard_ttl_s, created_at, last_active_at, closed_at, \
             pages_used, actions_run, current_url \
             FROM sessions WHERE principal_id = ?1 AND state NOT IN ('closed','failed') \
             ORDER BY created_at ASC",
        )
        .bind(principal_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(session_row).collect())
    }

    /// Update lifecycle state (and stamp `closed_at` when terminal).
    pub async fn set_session_state(
        &self,
        session_id: &str,
        state: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (sid, state) = (session_id.to_string(), state.to_string());
        let closed_at: Option<i64> = if state == "closed" || state == "failed" {
            Some(now)
        } else {
            None
        };
        let updated = self
            .retry_busy(|| async {
                let res = sqlx::query(
                    "UPDATE sessions SET state = ?1, closed_at = COALESCE(?2, closed_at) \
                     WHERE id = ?3 AND state NOT IN ('closed')",
                )
                .bind(&state)
                .bind(closed_at)
                .bind(&sid)
                .execute(&pool)
                .await?;
                Ok::<u64, sqlx::Error>(res.rows_affected())
            })
            .await?;
        Ok(updated > 0)
    }

    /// Touch activity + usage counters + current URL in one guarded update.
    pub async fn touch_session(
        &self,
        session_id: &str,
        now: i64,
        pages_delta: i64,
        actions_delta: i64,
        current_url: Option<&str>,
    ) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (sid, url) = (session_id.to_string(), current_url.map(str::to_string));
        self.retry_busy(|| async {
            sqlx::query(
                "UPDATE sessions SET last_active_at = ?1, \
                 pages_used = pages_used + ?2, actions_run = actions_run + ?3, \
                 current_url = COALESCE(?4, current_url) WHERE id = ?5",
            )
            .bind(now)
            .bind(pages_delta)
            .bind(actions_delta)
            .bind(&url)
            .bind(&sid)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await?;
        Ok(())
    }

    /// Issue (or replace) an attenuated per-session grant.
    pub async fn issue_session_grant(&self, rec: &SessionGrantRecord) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (sid, pid, scope, constraint) = (
            rec.session_id.clone(),
            rec.principal_id.clone(),
            rec.scope.clone(),
            rec.constraint_json.clone(),
        );
        self.retry_busy(|| async {
            sqlx::query(
                "INSERT INTO session_grants(session_id, principal_id, scope, \
                 constraint_json, issued_at, expires_at, revoked_at) \
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, NULL) \
                 ON CONFLICT(session_id, scope) DO UPDATE SET \
                 principal_id = excluded.principal_id, \
                 constraint_json = excluded.constraint_json, \
                 issued_at = excluded.issued_at, expires_at = excluded.expires_at, \
                 revoked_at = NULL",
            )
            .bind(&sid)
            .bind(&pid)
            .bind(&scope)
            .bind(&constraint)
            .bind(rec.issued_at)
            .bind(rec.expires_at)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await?;
        Ok(())
    }

    /// Live grants for a session at `now` (unrevoked, unexpired;
    /// `expires_at = 0` means dies-with-session).
    pub async fn list_session_grants(
        &self,
        session_id: &str,
        now: i64,
    ) -> Result<Vec<SessionGrantRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT session_id, principal_id, scope, constraint_json, issued_at, \
             expires_at, revoked_at FROM session_grants \
             WHERE session_id = ?1 AND revoked_at IS NULL \
             AND (expires_at = 0 OR expires_at > ?2)",
        )
        .bind(session_id)
        .bind(now)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(grant_row).collect())
    }

    /// Revoke one session grant (or all when `scope` is None).
    pub async fn revoke_session_grant(
        &self,
        session_id: &str,
        scope: Option<&str>,
        now: i64,
    ) -> Result<u64, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (sid, scope) = (session_id.to_string(), scope.map(str::to_string));
        let updated = self
            .retry_busy(|| async {
                let res = match &scope {
                    Some(s) => {
                        sqlx::query(
                            "UPDATE session_grants SET revoked_at = ?1 \
                             WHERE session_id = ?2 AND scope = ?3 AND revoked_at IS NULL",
                        )
                        .bind(now)
                        .bind(&sid)
                        .bind(s)
                        .execute(&pool)
                        .await?
                    }
                    None => {
                        sqlx::query(
                            "UPDATE session_grants SET revoked_at = ?1 \
                             WHERE session_id = ?2 AND revoked_at IS NULL",
                        )
                        .bind(now)
                        .bind(&sid)
                        .execute(&pool)
                        .await?
                    }
                };
                Ok::<u64, sqlx::Error>(res.rows_affected())
            })
            .await?;
        Ok(updated)
    }

    /// Append one ActionLog row; `seq` is allocated atomically from the
    /// current max so concurrent writers cannot collide (gaps are
    /// acceptable, duplicates are not).
    #[allow(clippy::too_many_arguments)]
    pub async fn append_action_log(
        &self,
        session_id: &str,
        action: &str,
        payload_json: &str,
        args_hash: &str,
        result_json: &str,
        grant_scopes_used: &[String],
        actor_principal_id: &str,
        now: i64,
    ) -> Result<i64, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let scopes_json = serde_json::to_string(grant_scopes_used).unwrap_or_else(|_| "[]".into());
        let (sid, action, payload, hash, result, actor) = (
            session_id.to_string(),
            action.to_string(),
            payload_json.to_string(),
            args_hash.to_string(),
            result_json.to_string(),
            actor_principal_id.to_string(),
        );
        let seq = self
            .retry_busy(|| async {
                let mut tx = pool.begin().await?;
                let next: i64 = sqlx::query_scalar(
                    "SELECT COALESCE(MAX(seq), 0) + 1 FROM action_log WHERE session_id = ?1",
                )
                .bind(&sid)
                .fetch_one(&mut *tx)
                .await?;
                sqlx::query(
                    "INSERT INTO action_log(session_id, seq, action, payload_json, \
                     args_hash, result_json, grant_scopes_json, actor_principal_id, created_at) \
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )
                .bind(&sid)
                .bind(next)
                .bind(&action)
                .bind(&payload)
                .bind(&hash)
                .bind(&result)
                .bind(&scopes_json)
                .bind(&actor)
                .bind(now)
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
                Ok::<i64, sqlx::Error>(next)
            })
            .await?;
        Ok(seq)
    }

    /// Full ActionLog for a session in seq order (recording export).
    pub async fn list_action_log(
        &self,
        session_id: &str,
    ) -> Result<Vec<ActionLogRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT session_id, seq, action, payload_json, args_hash, result_json, \
             grant_scopes_json, actor_principal_id, created_at \
             FROM action_log WHERE session_id = ?1 ORDER BY seq ASC",
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(action_log_row).collect())
    }

    /// Caller-scoped URL resolution for a snapshot (P4R-1):
    /// the caller's own sync-scrape origin URL first (most recent
    /// wins), else the pages-row URL (job-corpus snapshots); an
    /// unscoped (owner/operator) caller then falls back to the most
    /// recent origin URL by any principal. A scoped caller never
    /// receives another principal's origin URL. The pages-row
    /// fallback is not principal-scoped, so callers must
    /// visibility-check first (as current callers do); this
    /// resolver is not an authorisation check on its own.
    pub async fn snapshot_url_scoped(
        &self,
        caller: Option<&str>,
        snapshot_id: &str,
    ) -> Result<Option<String>, StoreError> {
        if let Some(pid) = caller {
            let row = sqlx::query_scalar(
                "SELECT url FROM snapshot_origins WHERE snapshot_id = ?1 AND principal_id = ?2 \
                 ORDER BY created_at DESC, url DESC LIMIT 1",
            )
            .bind(snapshot_id)
            .bind(pid)
            .fetch_optional(&self.pool)
            .await?;
            if row.is_some() {
                return Ok(row);
            }
        }
        if let Some(url) = self.page_url_by_snapshot(snapshot_id).await? {
            return Ok(Some(url));
        }
        if caller.is_none() {
            let row = sqlx::query_scalar(
                "SELECT url FROM snapshot_origins WHERE snapshot_id = ?1 \
                 ORDER BY created_at DESC, url DESC LIMIT 1",
            )
            .bind(snapshot_id)
            .fetch_optional(&self.pool)
            .await?;
            return Ok(row);
        }
        Ok(None)
    }

    /// Latest page URL recorded for a snapshot (recall corpus join).
    pub async fn page_url_by_snapshot(
        &self,
        snapshot_id: &str,
    ) -> Result<Option<String>, StoreError> {
        let row = sqlx::query_scalar(
            "SELECT url FROM pages WHERE snapshot_id = ?1 ORDER BY fetched_at DESC LIMIT 1",
        )
        .bind(snapshot_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// Startup integrity sweep (R3d): counts snapshot rows whose blob
    /// file is missing — the observable residue of the power-loss
    /// window accepted when per-blob fsync was dropped. Process-crash
    /// safety never depended on fsync (rename-before-tx ordering).
    pub async fn health(&self) -> Result<StoreHealth, StoreError> {
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT blob_relpath FROM snapshots ORDER BY snapshot_id")
                .fetch_all(&self.pool)
                .await?;
        let mut missing_blobs = 0u64;
        for relpath in &rows {
            // relpath is `ab/cd/<hex>`; the snapshot id is `sha256:<hex>`.
            let hex = relpath.rsplit('/').next().unwrap_or_default();
            let snapshot_id = format!("sha256:{hex}");
            if !self.blobs.exists(&snapshot_id).await.unwrap_or(false) {
                missing_blobs += 1;
            }
        }
        Ok(StoreHealth {
            snapshot_rows: rows.len() as u64,
            missing_blobs,
        })
    }

    /// All snapshot blob relpaths, for GC sweeps.
    pub async fn list_snapshot_relpaths(&self) -> Result<Vec<String>, StoreError> {
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT blob_relpath FROM snapshots ORDER BY snapshot_id")
                .fetch_all(&self.pool)
                .await?;
        Ok(rows)
    }

    /// Subject erasure (see [`StateStore::purge_urls`]).
    pub async fn purge_urls(&self, urls: &[String]) -> Result<PurgeOutcome, StoreError> {
        if urls.is_empty() {
            return Ok(PurgeOutcome::default());
        }
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let urls = urls.to_vec();
        self.retry_busy(move || {
            let pool = pool.clone();
            let urls = urls.clone();
            async move {
                let mut tx = pool.begin().await?;
                let mut outcome = PurgeOutcome::default();
                let mut candidates: Vec<String> = Vec::new();
                for url in &urls {
                    let page_ids: Vec<String> = sqlx::query_scalar(
                        "SELECT DISTINCT snapshot_id FROM pages WHERE url = ?1 AND snapshot_id IS NOT NULL",
                    )
                    .bind(url)
                    .fetch_all(&mut *tx)
                    .await?;
                    let item_ids: Vec<String> = sqlx::query_scalar(
                        "SELECT DISTINCT snapshot_id FROM dataset_items WHERE url_key = ?1",
                    )
                    .bind(url)
                    .fetch_all(&mut *tx)
                    .await?;
                    for id in page_ids.into_iter().chain(item_ids) {
                        if !candidates.contains(&id) {
                            candidates.push(id);
                        }
                    }
                    let r1 = sqlx::query("DELETE FROM pages WHERE url = ?1")
                        .bind(url)
                        .execute(&mut *tx)
                        .await?;
                    outcome.pages += r1.rows_affected();
                    let r2 = sqlx::query("DELETE FROM dataset_items WHERE url_key = ?1")
                        .bind(url)
                        .execute(&mut *tx)
                        .await?;
                    outcome.dataset_items += r2.rows_affected();
                    let r3 = sqlx::query("DELETE FROM frontier WHERE url = ?1")
                        .bind(url)
                        .execute(&mut *tx)
                        .await?;
                    outcome.frontier += r3.rows_affected();
                }
                for snap in candidates {
                    let refs: i64 = sqlx::query_scalar(
                        "SELECT (SELECT COUNT(*) FROM pages WHERE snapshot_id = ?1) \
                         + (SELECT COUNT(*) FROM dataset_items WHERE snapshot_id = ?1)",
                    )
                    .bind(&snap)
                    .fetch_one(&mut *tx)
                    .await?;
                    if refs == 0 {
                        let r = sqlx::query("DELETE FROM snapshots WHERE snapshot_id = ?1")
                            .bind(&snap)
                            .execute(&mut *tx)
                            .await?;
                        if r.rows_affected() == 1 {
                            outcome.orphan_snapshot_ids.push(snap);
                        }
                    }
                }
                tx.commit().await?;
                Ok::<PurgeOutcome, sqlx::Error>(outcome)
            }
        })
        .await
    }

    /// `PRAGMA integrity_check` result (`"ok"` when healthy).
    pub async fn integrity_check(&self) -> Result<String, StoreError> {
        let row = sqlx::query("PRAGMA integrity_check")
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get(0))
    }
}

/// Internal outcome of the fire-due transaction (lease check inside the
/// retry closure cannot return `StoreError`, hence the sentinel).
enum FireOutcome {
    Fired(usize),
    LeaseLost,
}

/// Job/frontier/platform storage surface (Phase 2 Batch 1 trait split).
///
/// Batch 5 completes the extraction: the crawl hot path (frontier
/// claims, single-transaction `complete_page`, snapshot blob writes via
/// each backend's paired blob handle, batched events) is part of this
/// trait, so the driver/jobs run on any backend. [`AuthStore`] is the
/// identity half.
#[async_trait::async_trait]
pub trait StateStore: Send + Sync {
    /// Create/migrate schema to the current version.
    async fn init_schema(&self) -> Result<(), StoreError>;
    /// Insert a job or replay by idempotency key.
    async fn enqueue_job(
        &self,
        job_id: &str,
        op: &str,
        spec: &str,
        idempotency_key: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError>;
    /// Insert a job with principal/dataset attribution.
    #[allow(clippy::too_many_arguments)]
    async fn enqueue_job_for_principal(
        &self,
        job_id: &str,
        op: &str,
        spec: &str,
        idempotency_key: Option<&str>,
        submitted_by: Option<&str>,
        dataset: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError>;
    /// Read one job with counters.
    async fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, StoreError>;
    /// List jobs newest-first, optionally by state.
    async fn list_jobs(
        &self,
        limit: usize,
        state: Option<&str>,
    ) -> Result<Vec<JobRecord>, StoreError>;
    /// Cancel a queued/running job.
    async fn cancel_job(&self, job_id: &str, now: i64) -> Result<bool, StoreError>;
    /// Atomically claim the oldest claimable job.
    async fn claim_next_job(
        &self,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<JobClaim>, StoreError>;
    /// Complete a claimed job (fencing-guarded).
    async fn complete_job(
        &self,
        claim: &JobClaim,
        owner: &str,
        now: i64,
    ) -> Result<bool, StoreError>;
    /// Fail a claimed job (fencing-guarded).
    async fn fail_job(&self, claim: &JobClaim, owner: &str, now: i64) -> Result<bool, StoreError>;
    /// Keyset-paginated job list for cursors.
    async fn list_jobs_keyset(
        &self,
        limit: usize,
        state: Option<&str>,
        op: Option<&str>,
        after: Option<(i64, String)>,
    ) -> Result<Vec<JobRecord>, StoreError>;
    /// Tail job events after a seq cursor (SSE).
    async fn list_job_events(
        &self,
        job_id: &str,
        after_seq: i64,
        limit: usize,
    ) -> Result<Vec<JobEventRecord>, StoreError>;
    /// Append a durable job event.
    async fn record_event(
        &self,
        job_id: &str,
        kind: &str,
        payload: &str,
        now: i64,
    ) -> Result<(), StoreError>;
    /// Legacy interval schedule create-or-replace (S1 surface).
    async fn create_schedule(
        &self,
        id: &str,
        op: &str,
        spec: &str,
        every_seconds: i64,
        next_due: i64,
    ) -> Result<(), StoreError>;
    /// Acquire/renew the scheduler lease.
    async fn acquire_scheduler_lease(
        &self,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<i64>, StoreError>;
    /// Fire due interval schedules (legacy path; cron rows via nyx-jobs).
    async fn fire_due_schedules(
        &self,
        owner: &str,
        fencing_token: i64,
        max_per_schedule: usize,
        now: i64,
    ) -> Result<usize, StoreError>;
    /// Full v4 schedule insert.
    async fn create_schedule_full(&self, rec: &ScheduleRecord) -> Result<(), StoreError>;
    /// Fetch one schedule.
    async fn get_schedule(&self, id: &str) -> Result<Option<ScheduleRecord>, StoreError>;
    /// List all schedules.
    async fn list_schedules(&self) -> Result<Vec<ScheduleRecord>, StoreError>;
    /// Enabled schedules due by `now`.
    async fn list_due_schedules(&self, now: i64) -> Result<Vec<ScheduleRecord>, StoreError>;
    /// Advance a schedule's next due.
    async fn update_schedule_next_due(&self, id: &str, next_due: i64) -> Result<bool, StoreError>;
    /// Delete a schedule.
    async fn delete_schedule(&self, id: &str) -> Result<bool, StoreError>;
    /// Insert a monitor.
    async fn create_monitor(&self, rec: &MonitorRecord) -> Result<(), StoreError>;
    /// List monitors.
    async fn list_monitors(&self) -> Result<Vec<MonitorRecord>, StoreError>;
    /// Append a diff event.
    async fn append_diff(&self, rec: &DiffRecord) -> Result<(), StoreError>;
    /// Keyset page of a monitor's diffs.
    async fn list_diffs_page(
        &self,
        monitor_id: &str,
        after: Option<(i64, String)>,
        limit: usize,
    ) -> Result<Vec<DiffRecord>, StoreError>;
    /// List a monitor's diffs.
    async fn list_diffs(
        &self,
        monitor_id: &str,
        limit: usize,
    ) -> Result<Vec<DiffRecord>, StoreError>;
    /// Insert a webhook registration.
    async fn create_webhook(&self, rec: &WebhookRecord) -> Result<(), StoreError>;
    /// List webhook registrations.
    async fn list_webhooks(&self) -> Result<Vec<WebhookRecord>, StoreError>;
    /// Delete a webhook registration.
    async fn delete_webhook(&self, id: &str) -> Result<bool, StoreError>;
    /// Create-if-absent dataset entity; returns its id.
    async fn create_dataset(&self, id: &str, name: &str, now: i64) -> Result<String, StoreError>;
    /// Ensure a dataset entity exists under `name` (conventional
    /// `ds_<name>` id) and return its id. Idempotent on both
    /// backends via `create_dataset` (INSERT OR IGNORE /
    /// ON CONFLICT DO NOTHING + select-by-name). Direct-personality
    /// crawls call this before their first append; the JobService
    /// submit/tick paths already create the entity themselves.
    async fn ensure_dataset(&self, name: &str, now: i64) -> Result<String, StoreError> {
        self.create_dataset(&format!("ds_{name}"), name, now).await
    }
    /// Fetch a dataset entity by name.
    async fn get_dataset_by_id(&self, id: &str) -> Result<Option<DatasetRecord>, StoreError>;
    async fn get_dataset_by_name(&self, name: &str) -> Result<Option<DatasetRecord>, StoreError>;
    /// List dataset entities.
    async fn list_datasets(&self) -> Result<Vec<DatasetRecord>, StoreError>;
    /// Append a dataset version (sequence computed in-statement).
    async fn create_dataset_version(
        &self,
        rec: &DatasetVersionRecord,
    ) -> Result<DatasetVersionRecord, StoreError>;
    /// Append a dataset item with payload.
    async fn append_dataset_item_with_payload(
        &self,
        job_id: &str,
        dataset: &str,
        url_key: &str,
        snapshot_id: &str,
        payload: Option<&str>,
        now: i64,
    ) -> Result<bool, StoreError>;
    /// Item count for a dataset name.
    async fn dataset_item_count(&self, dataset: &str) -> Result<i64, StoreError>;
    /// Keyset page of dataset items.
    async fn list_dataset_items_page(
        &self,
        dataset: &str,
        after: Option<(i64, i64, String)>,
        limit: usize,
    ) -> Result<Vec<DatasetItemRecord>, StoreError>;
    /// Corpus-scoped items page (§6): None caller = unscoped
    /// (owner/operator); Some(pid) filters to that principal's jobs.
    async fn list_dataset_items_page_scoped(
        &self,
        caller: Option<&str>,
        dataset: &str,
        after: Option<(i64, i64, String)>,
        limit: usize,
    ) -> Result<Vec<DatasetItemRecord>, StoreError>;
    /// Fetch one monitor.
    async fn get_monitor(&self, id: &str) -> Result<Option<MonitorRecord>, StoreError>;
    /// Stamp a monitor check outcome.
    async fn update_monitor_checked(
        &self,
        id: &str,
        checked_at: i64,
        last_error: Option<&str>,
    ) -> Result<bool, StoreError>;
    /// Latest page baseline for a URL.
    async fn latest_page_by_url(&self, url: &str) -> Result<Option<PageBaseline>, StoreError>;
    /// Upsert a page baseline row.
    #[allow(clippy::too_many_arguments)]
    async fn upsert_page_baseline(
        &self,
        job_id: &str,
        url: &str,
        final_url: &str,
        status: i64,
        snapshot_id: &str,
        simhash: u64,
        now: i64,
    ) -> Result<(), StoreError>;
    /// Insert a delivery row.
    async fn create_delivery(&self, rec: &DeliveryRecord) -> Result<(), StoreError>;
    /// Update a delivery row.
    async fn update_delivery(
        &self,
        id: &str,
        attempts: i64,
        last_status: i64,
        delivered_at: Option<i64>,
    ) -> Result<bool, StoreError>;
    /// List deliveries for a webhook.
    async fn list_deliveries(
        &self,
        webhook_id: &str,
        limit: usize,
    ) -> Result<Vec<DeliveryRecord>, StoreError>;
    /// Retention sweep for old deliveries.
    async fn delete_old_deliveries(&self, before: i64) -> Result<u64, StoreError>;
    /// Insert/replace a recipe.
    async fn create_recipe(&self, rec: &RecipeRecord) -> Result<(), StoreError>;
    /// Fetch a recipe.
    async fn get_recipe(&self, id: &str) -> Result<Option<RecipeRecord>, StoreError>;
    /// Insert (or replace) a versioned recipe artefact (v9;
    /// allowlist-validated before the write).
    async fn create_recipe_version(&self, rec: &RecipeVersionRecord) -> Result<(), StoreError>;
    /// Fetch one recipe artefact version by `(id, version)`.
    async fn get_recipe_version(
        &self,
        id: &str,
        version: i64,
    ) -> Result<Option<RecipeVersionRecord>, StoreError>;
    /// Fetch the highest-version recipe artefact for `id`.
    async fn latest_recipe_version(
        &self,
        id: &str,
    ) -> Result<Option<RecipeVersionRecord>, StoreError>;
    /// List all recipe artefact versions, ordered `(id, version)`.
    async fn list_recipe_versions(&self) -> Result<Vec<RecipeVersionRecord>, StoreError>;
    /// Recent snapshots newest-first (MCP resources).
    /// Latest page URL for a snapshot.
    async fn page_url_by_snapshot(&self, snapshot_id: &str) -> Result<Option<String>, StoreError>;
    /// Caller-scoped URL resolution (pages rows, then the
    /// caller's sync-scrape origins; schema v11, P4R-1).
    async fn snapshot_url_scoped(
        &self,
        caller: Option<&str>,
        snapshot_id: &str,
    ) -> Result<Option<String>, StoreError>;
    async fn list_recent_snapshots(&self, limit: usize) -> Result<Vec<SnapshotRecord>, StoreError>;
    /// Corpus-scoped recent snapshots + visibility (§6; see SQLite
    /// inherent docs for the exact rules).
    async fn list_recent_snapshots_scoped(
        &self,
        caller: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SnapshotRecord>, StoreError>;
    async fn snapshot_visible_to(
        &self,
        caller: Option<&str>,
        snapshot_id: &str,
    ) -> Result<bool, StoreError>;
    /// Snapshot metadata by id.
    async fn get_snapshot(&self, snapshot_id: &str) -> Result<Option<SnapshotRecord>, StoreError>;
    /// List a dataset's versions.
    async fn list_dataset_versions(
        &self,
        dataset_id: &str,
    ) -> Result<Vec<DatasetVersionRecord>, StoreError>;
    // --- Crawl hot path (Batch 5 trait completion) ---
    /// Write blob bytes only (no snapshot row); returns the snapshot id.
    /// Bytes land before any referencing DB transaction (orphan blob,
    /// never a dangling row).
    async fn put_blob(&self, bytes: &[u8], now: i64) -> Result<String, StoreError>;
    /// Store blob bytes + snapshot row (dedup on content hash).
    async fn put_snapshot(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError>;
    /// Store blob bytes + snapshot row, recording a sync-scrape
    /// origin (creating principal + requested URL, schema v11)
    /// when both are supplied (P4R-1).
    async fn put_snapshot_with_origin(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        principal_id: Option<&str>,
        url: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError>;
    /// Blob bytes by snapshot id (`None` when absent).
    async fn get_snapshot_body(&self, snapshot_id: &str) -> Result<Option<Vec<u8>>, StoreError>;
    /// Enqueue URLs for a job at `depth`; returns newly inserted count.
    async fn enqueue_frontier(
        &self,
        job_id: &str,
        urls: &[String],
        depth: i64,
        now: i64,
    ) -> Result<usize, StoreError>;
    /// Claim the next frontier URL (lease/fencing guarded).
    async fn claim_frontier(
        &self,
        job_id: &str,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<FrontierClaim>, StoreError>;
    /// Claim up to `n` frontier URLs in one transaction.
    async fn claim_frontier_batch(
        &self,
        job_id: &str,
        owner: &str,
        n: usize,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Vec<FrontierClaim>, StoreError>;
    /// Release a claim back to `queued` (fencing-guarded).
    async fn release_frontier(
        &self,
        claim: &FrontierClaim,
        owner: &str,
        now: i64,
    ) -> Result<bool, StoreError>;
    /// Record a frontier outcome without page-completion bundling.
    async fn complete_frontier(
        &self,
        claim: &FrontierClaim,
        owner: &str,
        outcome: &FrontierOutcome,
        now: i64,
    ) -> Result<bool, StoreError>;
    /// Complete one claimed page atomically (frontier + pages +
    /// snapshot row + dataset append + event + folded links).
    async fn complete_page(
        &self,
        input: &CompletePage<'_>,
    ) -> Result<CompletePageResult, StoreError>;
    /// Frontier row counts per state for one job.
    async fn frontier_counts(&self, job_id: &str) -> Result<FrontierCounts, StoreError>;
    /// Append one dataset item without payload.
    async fn append_dataset_item(
        &self,
        job_id: &str,
        dataset: &str,
        url_key: &str,
        snapshot_id: &str,
        now: i64,
    ) -> Result<bool, StoreError>;
    /// Append many job events in one transaction.
    async fn record_events_batch(
        &self,
        job_id: &str,
        events: &[(String, String)],
        now: i64,
    ) -> Result<usize, StoreError>;
    /// All page URLs for a job, sorted ascending.
    async fn sorted_page_urls(&self, job_id: &str) -> Result<Vec<String>, StoreError>;
    /// All dataset URL keys for (job, dataset), sorted ascending.
    async fn sorted_dataset_urls(
        &self,
        job_id: &str,
        dataset: &str,
    ) -> Result<Vec<String>, StoreError>;
    /// Per-error-kind page counts for a job.
    async fn page_failure_counts(&self, job_id: &str) -> Result<Vec<(String, i64)>, StoreError>;
    /// Snapshot-row/blob integrity sweep (missing-blob count).
    async fn health(&self) -> Result<StoreHealth, StoreError>;
    /// Subject erasure: delete `pages`/`dataset_items`/`frontier` rows
    /// for the given URLs (one transaction), then delete `snapshots`
    /// rows left unreferenced by any surviving page/item and return
    /// their ids as orphan candidates for blob-layer cleanup.
    async fn purge_urls(&self, urls: &[String]) -> Result<PurgeOutcome, StoreError>;
    /// All snapshot blob relpaths (`ab/cd/<hex>`) for GC sweeps.
    async fn list_snapshot_relpaths(&self) -> Result<Vec<String>, StoreError>;
}

/// Browser-session storage surface (schema v7, Phase 3 Batch 1).
#[async_trait::async_trait]
pub trait SessionStore: Send + Sync {
    /// Insert a session row.
    async fn create_session(&self, rec: &SessionRecord) -> Result<(), StoreError>;
    /// Fetch a session, optionally scoped to its owning principal
    /// (cross-principal reads return `None` — not-found semantics).
    async fn get_session_scoped(
        &self,
        session_id: &str,
        principal_id: Option<&str>,
    ) -> Result<Option<SessionRecord>, StoreError>;
    /// Live (non-closed, non-failed) sessions for a principal.
    async fn list_live_sessions(
        &self,
        principal_id: &str,
    ) -> Result<Vec<SessionRecord>, StoreError>;
    /// Update lifecycle state (stamps `closed_at` when terminal).
    async fn set_session_state(
        &self,
        session_id: &str,
        state: &str,
        now: i64,
    ) -> Result<bool, StoreError>;
    /// Touch activity + usage counters + current URL.
    async fn touch_session(
        &self,
        session_id: &str,
        now: i64,
        pages_delta: i64,
        actions_delta: i64,
        current_url: Option<&str>,
    ) -> Result<(), StoreError>;
    /// Issue (or replace) an attenuated per-session grant.
    async fn issue_session_grant(&self, rec: &SessionGrantRecord) -> Result<(), StoreError>;
    /// Live grants for a session at `now` (unrevoked, unexpired).
    async fn list_session_grants(
        &self,
        session_id: &str,
        now: i64,
    ) -> Result<Vec<SessionGrantRecord>, StoreError>;
    /// Revoke one grant (or all when `scope` is None); returns rows hit.
    async fn revoke_session_grant(
        &self,
        session_id: &str,
        scope: Option<&str>,
        now: i64,
    ) -> Result<u64, StoreError>;
    /// Append one ActionLog row (atomic per-session seq); returns seq.
    #[allow(clippy::too_many_arguments)]
    async fn append_action_log(
        &self,
        session_id: &str,
        action: &str,
        payload_json: &str,
        args_hash: &str,
        result_json: &str,
        grant_scopes_used: &[String],
        actor_principal_id: &str,
        now: i64,
    ) -> Result<i64, StoreError>;
    /// Full ActionLog for a session in seq order.
    async fn list_action_log(&self, session_id: &str) -> Result<Vec<ActionLogRecord>, StoreError>;
    /// Snapshot insert carrying mandatory session+principal attribution
    /// (R9). Session-created snapshots MUST go through this path.
    async fn put_snapshot_attributed(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        session_id: &str,
        principal_id: &str,
        now: i64,
    ) -> Result<String, StoreError>;
}

/// Vault/profile storage surface (schema v8, Phase 3 Batch 2).
/// Everything here is sealed bytes + metadata at the store layer:
/// plaintext secrets and plaintext profile state never enter a row
/// (the `nyx-vault` crate owns sealing; this trait owns persistence).
#[async_trait::async_trait]
pub trait VaultStore: Send + Sync {
    /// The vault header JSON (singleton row), when initialised.
    async fn get_vault_header(&self) -> Result<Option<String>, StoreError>;
    /// Insert or replace the vault header (initialise / rotate).
    async fn put_vault_header(&self, header_json: &str, now: i64) -> Result<(), StoreError>;
    /// Insert or replace one sealed secret.
    async fn put_vault_secret(&self, rec: &VaultSecretRecord) -> Result<(), StoreError>;
    /// Fetch one sealed secret by reference.
    async fn get_vault_secret(
        &self,
        alias: &str,
        key_name: &str,
    ) -> Result<Option<VaultSecretRecord>, StoreError>;
    /// List sealed secrets (metadata + sealed bytes; callers describe,
    /// never expose values — there are none here to expose).
    async fn list_vault_secrets(&self) -> Result<Vec<VaultSecretRecord>, StoreError>;
    /// Delete one sealed secret; false when it did not exist.
    async fn delete_vault_secret(&self, alias: &str, key_name: &str) -> Result<bool, StoreError>;
    /// Insert a profile row.
    async fn create_profile(&self, rec: &ProfileRecord) -> Result<(), StoreError>;
    /// Fetch a profile by id or unique name (session create names
    /// profiles; `None` = unknown — callers deny without an oracle).
    async fn get_profile(&self, id_or_name: &str) -> Result<Option<ProfileRecord>, StoreError>;
    /// List profiles (describe surface).
    async fn list_profiles(&self) -> Result<Vec<ProfileRecord>, StoreError>;
    /// Replace a profile's sealed state, bumping `snapshot_version`;
    /// returns the new version (0 when the profile does not exist).
    async fn put_profile_state(
        &self,
        profile_id: &str,
        sealed_state: &[u8],
        now: i64,
    ) -> Result<i64, StoreError>;
    /// Grant a principal ACL access to mount a profile (idempotent).
    async fn grant_profile_principal(
        &self,
        profile_id: &str,
        principal_id: &str,
    ) -> Result<(), StoreError>;
    /// Principal ids ACL-granted on a profile.
    async fn profile_principals(&self, profile_id: &str) -> Result<Vec<String>, StoreError>;
}

/// Identity storage surface (principals/keys/audit/usage).
#[async_trait::async_trait]
pub trait AuthStore: Send + Sync {
    /// Insert a principal row.
    async fn create_principal(&self, rec: &PrincipalRecord) -> Result<(), StoreError>;
    /// Fetch by id.
    async fn get_principal(&self, id: &str) -> Result<Option<PrincipalRecord>, StoreError>;
    /// Fetch by unique name.
    async fn get_principal_by_name(
        &self,
        name: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError>;
    /// List non-revoked principals.
    async fn list_principals(&self) -> Result<Vec<PrincipalRecord>, StoreError>;
    /// Find by API-key lookup hash.
    async fn find_principal_by_key_lookup(
        &self,
        lookup_hash: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError>;
    /// Revoke a principal.
    async fn revoke_principal(&self, id: &str, now: i64) -> Result<bool, StoreError>;
    /// Append an audit row; returns its id.
    async fn append_audit(
        &self,
        principal_id: &str,
        action: &str,
        target: &str,
        decision: &str,
        detail_json: &str,
        now: i64,
    ) -> Result<i64, StoreError>;
    /// List audit rows newest-first.
    async fn list_audit(&self, limit: usize) -> Result<Vec<AuditRecord>, StoreError>;
    /// Add usage counters for (principal, day).
    async fn increment_usage(
        &self,
        principal_id: &str,
        day: &str,
        pages: i64,
        requests: i64,
    ) -> Result<(), StoreError>;
    /// Usage counters for (principal, day).
    async fn get_usage(&self, principal_id: &str, day: &str) -> Result<UsageRecord, StoreError>;
    /// Atomically hold usage against today's caps (None cap =
    /// unlimited): records `pages`/`requests` only when the new
    /// totals fit every capped dimension. True iff held; false =
    /// over budget, nothing recorded.
    async fn try_reserve_usage(
        &self,
        principal_id: &str,
        day: &str,
        pages: i64,
        requests: i64,
        max_pages: Option<i64>,
        max_requests: Option<i64>,
    ) -> Result<bool, StoreError>;
    /// Atomically hold LLM usage (calls + estimated tokens)
    /// against today's LLM caps. True iff held; false = over
    /// budget, nothing recorded (Batch 4).
    async fn try_reserve_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls: i64,
        tokens: i64,
        max_calls: Option<i64>,
        max_tokens: Option<i64>,
    ) -> Result<bool, StoreError>;
    /// Adjust LLM counters (settle/release deltas, may be negative).
    async fn adjust_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls_delta: i64,
        tokens_delta: i64,
    ) -> Result<(), StoreError>;
    /// Append one `llm_usage` ledger row; returns its id.
    async fn record_llm_usage(&self, rec: &LlmUsageRecordRow) -> Result<i64, StoreError>;
    /// Newest-first `llm_usage` rows for a principal.
    async fn list_llm_usage(
        &self,
        principal_id: &str,
        limit: usize,
    ) -> Result<Vec<LlmUsageRecordRow>, StoreError>;
}

#[async_trait::async_trait]
impl StateStore for SqliteStore {
    async fn init_schema(&self) -> Result<(), StoreError> {
        SqliteStore::init_schema(self).await
    }
    async fn enqueue_job(
        &self,
        job_id: &str,
        op: &str,
        spec: &str,
        idempotency_key: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        SqliteStore::enqueue_job(self, job_id, op, spec, idempotency_key, now).await
    }
    #[allow(clippy::too_many_arguments)]
    async fn enqueue_job_for_principal(
        &self,
        job_id: &str,
        op: &str,
        spec: &str,
        idempotency_key: Option<&str>,
        submitted_by: Option<&str>,
        dataset: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        SqliteStore::enqueue_job_for_principal(
            self,
            job_id,
            op,
            spec,
            idempotency_key,
            submitted_by,
            dataset,
            now,
        )
        .await
    }
    async fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, StoreError> {
        SqliteStore::get_job(self, job_id).await
    }
    async fn list_jobs(
        &self,
        limit: usize,
        state: Option<&str>,
    ) -> Result<Vec<JobRecord>, StoreError> {
        SqliteStore::list_jobs(self, limit, state).await
    }
    async fn cancel_job(&self, job_id: &str, now: i64) -> Result<bool, StoreError> {
        SqliteStore::cancel_job(self, job_id, now).await
    }
    async fn claim_next_job(
        &self,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<JobClaim>, StoreError> {
        SqliteStore::claim_next_job(self, owner, lease_ttl_secs, now).await
    }
    async fn complete_job(
        &self,
        claim: &JobClaim,
        owner: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        SqliteStore::complete_job(self, claim, owner, now).await
    }
    async fn fail_job(&self, claim: &JobClaim, owner: &str, now: i64) -> Result<bool, StoreError> {
        SqliteStore::fail_job(self, claim, owner, now).await
    }
    async fn list_jobs_keyset(
        &self,
        limit: usize,
        state: Option<&str>,
        op: Option<&str>,
        after: Option<(i64, String)>,
    ) -> Result<Vec<JobRecord>, StoreError> {
        SqliteStore::list_jobs_keyset(self, limit, state, op, after).await
    }
    async fn list_job_events(
        &self,
        job_id: &str,
        after_seq: i64,
        limit: usize,
    ) -> Result<Vec<JobEventRecord>, StoreError> {
        SqliteStore::list_job_events(self, job_id, after_seq, limit).await
    }
    async fn record_event(
        &self,
        job_id: &str,
        kind: &str,
        payload: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        SqliteStore::record_event(self, job_id, kind, payload, now).await
    }
    async fn create_schedule(
        &self,
        id: &str,
        op: &str,
        spec: &str,
        every_seconds: i64,
        next_due: i64,
    ) -> Result<(), StoreError> {
        SqliteStore::create_schedule(self, id, op, spec, every_seconds, next_due).await
    }
    async fn acquire_scheduler_lease(
        &self,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<i64>, StoreError> {
        SqliteStore::acquire_scheduler_lease(self, owner, lease_ttl_secs, now).await
    }
    async fn fire_due_schedules(
        &self,
        owner: &str,
        fencing_token: i64,
        max_per_schedule: usize,
        now: i64,
    ) -> Result<usize, StoreError> {
        SqliteStore::fire_due_schedules(self, owner, fencing_token, max_per_schedule, now).await
    }
    async fn create_schedule_full(&self, rec: &ScheduleRecord) -> Result<(), StoreError> {
        SqliteStore::create_schedule_full(self, rec).await
    }
    async fn get_schedule(&self, id: &str) -> Result<Option<ScheduleRecord>, StoreError> {
        SqliteStore::get_schedule(self, id).await
    }
    async fn list_schedules(&self) -> Result<Vec<ScheduleRecord>, StoreError> {
        SqliteStore::list_schedules(self).await
    }
    async fn list_due_schedules(&self, now: i64) -> Result<Vec<ScheduleRecord>, StoreError> {
        SqliteStore::list_due_schedules(self, now).await
    }
    async fn update_schedule_next_due(&self, id: &str, next_due: i64) -> Result<bool, StoreError> {
        SqliteStore::update_schedule_next_due(self, id, next_due).await
    }
    async fn delete_schedule(&self, id: &str) -> Result<bool, StoreError> {
        SqliteStore::delete_schedule(self, id).await
    }
    async fn create_monitor(&self, rec: &MonitorRecord) -> Result<(), StoreError> {
        SqliteStore::create_monitor(self, rec).await
    }
    async fn list_monitors(&self) -> Result<Vec<MonitorRecord>, StoreError> {
        SqliteStore::list_monitors(self).await
    }
    async fn append_diff(&self, rec: &DiffRecord) -> Result<(), StoreError> {
        SqliteStore::append_diff(self, rec).await
    }
    async fn list_diffs_page(
        &self,
        monitor_id: &str,
        after: Option<(i64, String)>,
        limit: usize,
    ) -> Result<Vec<DiffRecord>, StoreError> {
        SqliteStore::list_diffs_page(self, monitor_id, after, limit).await
    }
    async fn list_diffs(
        &self,
        monitor_id: &str,
        limit: usize,
    ) -> Result<Vec<DiffRecord>, StoreError> {
        SqliteStore::list_diffs(self, monitor_id, limit).await
    }
    async fn create_webhook(&self, rec: &WebhookRecord) -> Result<(), StoreError> {
        SqliteStore::create_webhook(self, rec).await
    }
    async fn list_webhooks(&self) -> Result<Vec<WebhookRecord>, StoreError> {
        SqliteStore::list_webhooks(self).await
    }
    async fn delete_webhook(&self, id: &str) -> Result<bool, StoreError> {
        SqliteStore::delete_webhook(self, id).await
    }
    async fn create_dataset(&self, id: &str, name: &str, now: i64) -> Result<String, StoreError> {
        SqliteStore::create_dataset(self, id, name, now).await
    }
    async fn get_dataset_by_id(&self, id: &str) -> Result<Option<DatasetRecord>, StoreError> {
        SqliteStore::get_dataset_by_id(self, id).await
    }
    async fn get_dataset_by_name(&self, name: &str) -> Result<Option<DatasetRecord>, StoreError> {
        SqliteStore::get_dataset_by_name(self, name).await
    }
    async fn list_datasets(&self) -> Result<Vec<DatasetRecord>, StoreError> {
        SqliteStore::list_datasets(self).await
    }
    async fn create_dataset_version(
        &self,
        rec: &DatasetVersionRecord,
    ) -> Result<DatasetVersionRecord, StoreError> {
        SqliteStore::create_dataset_version(self, rec).await
    }
    async fn append_dataset_item_with_payload(
        &self,
        job_id: &str,
        dataset: &str,
        url_key: &str,
        snapshot_id: &str,
        payload: Option<&str>,
        now: i64,
    ) -> Result<bool, StoreError> {
        SqliteStore::append_dataset_item_with_payload(
            self,
            job_id,
            dataset,
            url_key,
            snapshot_id,
            payload,
            now,
        )
        .await
    }
    async fn dataset_item_count(&self, dataset: &str) -> Result<i64, StoreError> {
        SqliteStore::dataset_item_count(self, dataset).await
    }
    async fn list_dataset_items_page(
        &self,
        dataset: &str,
        after: Option<(i64, i64, String)>,
        limit: usize,
    ) -> Result<Vec<DatasetItemRecord>, StoreError> {
        SqliteStore::list_dataset_items_page(self, dataset, after, limit).await
    }
    async fn list_dataset_items_page_scoped(
        &self,
        caller: Option<&str>,
        dataset: &str,
        after: Option<(i64, i64, String)>,
        limit: usize,
    ) -> Result<Vec<DatasetItemRecord>, StoreError> {
        SqliteStore::list_dataset_items_page_scoped(self, caller, dataset, after, limit).await
    }
    async fn get_monitor(&self, id: &str) -> Result<Option<MonitorRecord>, StoreError> {
        SqliteStore::get_monitor(self, id).await
    }
    async fn update_monitor_checked(
        &self,
        id: &str,
        checked_at: i64,
        last_error: Option<&str>,
    ) -> Result<bool, StoreError> {
        SqliteStore::update_monitor_checked(self, id, checked_at, last_error).await
    }
    async fn latest_page_by_url(&self, url: &str) -> Result<Option<PageBaseline>, StoreError> {
        SqliteStore::latest_page_by_url(self, url).await
    }
    async fn upsert_page_baseline(
        &self,
        job_id: &str,
        url: &str,
        final_url: &str,
        status: i64,
        snapshot_id: &str,
        simhash: u64,
        now: i64,
    ) -> Result<(), StoreError> {
        SqliteStore::upsert_page_baseline(
            self,
            job_id,
            url,
            final_url,
            status,
            snapshot_id,
            simhash,
            now,
        )
        .await
    }
    async fn create_delivery(&self, rec: &DeliveryRecord) -> Result<(), StoreError> {
        SqliteStore::create_delivery(self, rec).await
    }
    async fn update_delivery(
        &self,
        id: &str,
        attempts: i64,
        last_status: i64,
        delivered_at: Option<i64>,
    ) -> Result<bool, StoreError> {
        SqliteStore::update_delivery(self, id, attempts, last_status, delivered_at).await
    }
    async fn list_deliveries(
        &self,
        webhook_id: &str,
        limit: usize,
    ) -> Result<Vec<DeliveryRecord>, StoreError> {
        SqliteStore::list_deliveries(self, webhook_id, limit).await
    }
    async fn delete_old_deliveries(&self, before: i64) -> Result<u64, StoreError> {
        SqliteStore::delete_old_deliveries(self, before).await
    }
    async fn create_recipe(&self, rec: &RecipeRecord) -> Result<(), StoreError> {
        SqliteStore::create_recipe(self, rec).await
    }
    async fn get_recipe(&self, id: &str) -> Result<Option<RecipeRecord>, StoreError> {
        SqliteStore::get_recipe(self, id).await
    }
    async fn create_recipe_version(&self, rec: &RecipeVersionRecord) -> Result<(), StoreError> {
        SqliteStore::create_recipe_version(self, rec).await
    }
    async fn get_recipe_version(
        &self,
        id: &str,
        version: i64,
    ) -> Result<Option<RecipeVersionRecord>, StoreError> {
        SqliteStore::get_recipe_version(self, id, version).await
    }
    async fn latest_recipe_version(
        &self,
        id: &str,
    ) -> Result<Option<RecipeVersionRecord>, StoreError> {
        SqliteStore::latest_recipe_version(self, id).await
    }
    async fn list_recipe_versions(&self) -> Result<Vec<RecipeVersionRecord>, StoreError> {
        SqliteStore::list_recipe_versions(self).await
    }
    async fn page_url_by_snapshot(&self, snapshot_id: &str) -> Result<Option<String>, StoreError> {
        SqliteStore::page_url_by_snapshot(self, snapshot_id).await
    }
    async fn snapshot_url_scoped(
        &self,
        caller: Option<&str>,
        snapshot_id: &str,
    ) -> Result<Option<String>, StoreError> {
        SqliteStore::snapshot_url_scoped(self, caller, snapshot_id).await
    }
    async fn list_recent_snapshots(&self, limit: usize) -> Result<Vec<SnapshotRecord>, StoreError> {
        SqliteStore::list_recent_snapshots(self, limit).await
    }
    async fn list_recent_snapshots_scoped(
        &self,
        caller: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SnapshotRecord>, StoreError> {
        SqliteStore::list_recent_snapshots_scoped(self, caller, limit).await
    }
    async fn snapshot_visible_to(
        &self,
        caller: Option<&str>,
        snapshot_id: &str,
    ) -> Result<bool, StoreError> {
        SqliteStore::snapshot_visible_to(self, caller, snapshot_id).await
    }
    async fn get_snapshot(&self, snapshot_id: &str) -> Result<Option<SnapshotRecord>, StoreError> {
        SqliteStore::get_snapshot(self, snapshot_id).await
    }
    async fn list_dataset_versions(
        &self,
        dataset_id: &str,
    ) -> Result<Vec<DatasetVersionRecord>, StoreError> {
        SqliteStore::list_dataset_versions(self, dataset_id).await
    }
    async fn put_blob(&self, bytes: &[u8], now: i64) -> Result<String, StoreError> {
        SqliteStore::put_blob(self, bytes, now).await
    }
    async fn put_snapshot(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        SqliteStore::put_snapshot(self, bytes, content_type, now).await
    }
    async fn put_snapshot_with_origin(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        principal_id: Option<&str>,
        url: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        SqliteStore::put_snapshot_with_origin(self, bytes, content_type, principal_id, url, now)
            .await
    }
    async fn get_snapshot_body(&self, snapshot_id: &str) -> Result<Option<Vec<u8>>, StoreError> {
        SqliteStore::get_snapshot_body(self, snapshot_id).await
    }
    async fn enqueue_frontier(
        &self,
        job_id: &str,
        urls: &[String],
        depth: i64,
        now: i64,
    ) -> Result<usize, StoreError> {
        SqliteStore::enqueue_frontier(self, job_id, urls, depth, now).await
    }
    async fn claim_frontier(
        &self,
        job_id: &str,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<FrontierClaim>, StoreError> {
        SqliteStore::claim_frontier(self, job_id, owner, lease_ttl_secs, now).await
    }
    async fn claim_frontier_batch(
        &self,
        job_id: &str,
        owner: &str,
        n: usize,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Vec<FrontierClaim>, StoreError> {
        SqliteStore::claim_frontier_batch(self, job_id, owner, n, lease_ttl_secs, now).await
    }
    async fn release_frontier(
        &self,
        claim: &FrontierClaim,
        owner: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        SqliteStore::release_frontier(self, claim, owner, now).await
    }
    async fn complete_frontier(
        &self,
        claim: &FrontierClaim,
        owner: &str,
        outcome: &FrontierOutcome,
        now: i64,
    ) -> Result<bool, StoreError> {
        SqliteStore::complete_frontier(self, claim, owner, outcome, now).await
    }
    async fn complete_page(
        &self,
        input: &CompletePage<'_>,
    ) -> Result<CompletePageResult, StoreError> {
        SqliteStore::complete_page(self, input).await
    }
    async fn frontier_counts(&self, job_id: &str) -> Result<FrontierCounts, StoreError> {
        SqliteStore::frontier_counts(self, job_id).await
    }
    async fn append_dataset_item(
        &self,
        job_id: &str,
        dataset: &str,
        url_key: &str,
        snapshot_id: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        SqliteStore::append_dataset_item(self, job_id, dataset, url_key, snapshot_id, now).await
    }
    async fn record_events_batch(
        &self,
        job_id: &str,
        events: &[(String, String)],
        now: i64,
    ) -> Result<usize, StoreError> {
        SqliteStore::record_events_batch(self, job_id, events, now).await
    }
    async fn sorted_page_urls(&self, job_id: &str) -> Result<Vec<String>, StoreError> {
        SqliteStore::sorted_page_urls(self, job_id).await
    }
    async fn sorted_dataset_urls(
        &self,
        job_id: &str,
        dataset: &str,
    ) -> Result<Vec<String>, StoreError> {
        SqliteStore::sorted_dataset_urls(self, job_id, dataset).await
    }
    async fn page_failure_counts(&self, job_id: &str) -> Result<Vec<(String, i64)>, StoreError> {
        SqliteStore::page_failure_counts(self, job_id).await
    }
    async fn health(&self) -> Result<StoreHealth, StoreError> {
        SqliteStore::health(self).await
    }
    async fn purge_urls(&self, urls: &[String]) -> Result<PurgeOutcome, StoreError> {
        SqliteStore::purge_urls(self, urls).await
    }
    async fn list_snapshot_relpaths(&self) -> Result<Vec<String>, StoreError> {
        SqliteStore::list_snapshot_relpaths(self).await
    }
}

impl SqliteStore {
    /// Vault header singleton read.
    pub async fn get_vault_header(&self) -> Result<Option<String>, StoreError> {
        let row = sqlx::query("SELECT header_json FROM vault_meta WHERE id = 1")
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| r.get::<String, _>("header_json")))
    }

    /// Vault header insert-or-replace (initialise / passphrase rotate).
    pub async fn put_vault_header(&self, header_json: &str, now: i64) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let header = header_json.to_string();
        self.retry_busy(|| async {
            sqlx::query(
                "INSERT INTO vault_meta(id, header_json, updated_at) VALUES(1, ?1, ?2) \
                 ON CONFLICT(id) DO UPDATE SET header_json = excluded.header_json, \
                 updated_at = excluded.updated_at",
            )
            .bind(&header)
            .bind(now)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await?;
        Ok(())
    }

    /// Sealed-secret insert-or-replace by (alias, key_name).
    pub async fn put_vault_secret(&self, rec: &VaultSecretRecord) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let rec = rec.clone();
        self.retry_busy(|| async {
            let origins_json = serde_json::to_string(&rec.origins).unwrap_or_else(|_| "[]".into());
            sqlx::query(
                "INSERT INTO vault_secrets(alias, key_name, owner_principal_id, \
                 origins_json, sealed, fingerprint, created_at, updated_at) \
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
                 ON CONFLICT(alias, key_name) DO UPDATE SET \
                 owner_principal_id = excluded.owner_principal_id, \
                 origins_json = excluded.origins_json, \
                 sealed = excluded.sealed, fingerprint = excluded.fingerprint, \
                 updated_at = excluded.updated_at",
            )
            .bind(&rec.alias)
            .bind(&rec.key_name)
            .bind(&rec.owner_principal_id)
            .bind(&origins_json)
            .bind(&rec.sealed)
            .bind(&rec.fingerprint)
            .bind(rec.created_at)
            .bind(rec.updated_at)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await?;
        Ok(())
    }

    /// Sealed-secret fetch by reference.
    pub async fn get_vault_secret(
        &self,
        alias: &str,
        key_name: &str,
    ) -> Result<Option<VaultSecretRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT alias, key_name, owner_principal_id, origins_json, sealed, \
             fingerprint, created_at, updated_at FROM vault_secrets \
             WHERE alias = ?1 AND key_name = ?2",
        )
        .bind(alias)
        .bind(key_name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| vault_secret_row(&r)))
    }

    /// All sealed secrets, alias/key order.
    pub async fn list_vault_secrets(&self) -> Result<Vec<VaultSecretRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT alias, key_name, owner_principal_id, origins_json, sealed, \
             fingerprint, created_at, updated_at FROM vault_secrets \
             ORDER BY alias ASC, key_name ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(vault_secret_row).collect())
    }

    /// Delete one sealed secret.
    pub async fn delete_vault_secret(
        &self,
        alias: &str,
        key_name: &str,
    ) -> Result<bool, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (alias, key_name) = (alias.to_string(), key_name.to_string());
        let hit = self
            .retry_busy(|| async {
                let res =
                    sqlx::query("DELETE FROM vault_secrets WHERE alias = ?1 AND key_name = ?2")
                        .bind(&alias)
                        .bind(&key_name)
                        .execute(&pool)
                        .await?;
                Ok::<u64, sqlx::Error>(res.rows_affected())
            })
            .await?;
        Ok(hit > 0)
    }

    /// Profile insert.
    pub async fn create_profile(&self, rec: &ProfileRecord) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let rec = rec.clone();
        self.retry_busy(|| async {
            sqlx::query(
                "INSERT INTO profiles(id, name, owner_principal_id, credentialed, \
                 experimental_indexeddb, sealed_state, snapshot_version, created_at, updated_at) \
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )
            .bind(&rec.id)
            .bind(&rec.name)
            .bind(&rec.owner_principal_id)
            .bind(i64::from(rec.credentialed))
            .bind(i64::from(rec.experimental_indexeddb))
            .bind(&rec.sealed_state)
            .bind(rec.snapshot_version)
            .bind(rec.created_at)
            .bind(rec.updated_at)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await?;
        Ok(())
    }

    /// Profile fetch by id or unique name.
    pub async fn get_profile(&self, id_or_name: &str) -> Result<Option<ProfileRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT id, name, owner_principal_id, credentialed, \
             experimental_indexeddb, sealed_state, snapshot_version, created_at, \
             updated_at FROM profiles WHERE id = ?1 OR name = ?1 LIMIT 1",
        )
        .bind(id_or_name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| profile_row(&r)))
    }

    /// All profiles, name order.
    pub async fn list_profiles(&self) -> Result<Vec<ProfileRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, name, owner_principal_id, credentialed, \
             experimental_indexeddb, sealed_state, snapshot_version, created_at, \
             updated_at FROM profiles ORDER BY name ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(profile_row).collect())
    }

    /// Replace sealed profile state; bumps `snapshot_version`.
    pub async fn put_profile_state(
        &self,
        profile_id: &str,
        sealed_state: &[u8],
        now: i64,
    ) -> Result<i64, StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (pid, sealed) = (profile_id.to_string(), sealed_state.to_vec());
        self.retry_busy(|| async {
            sqlx::query(
                "UPDATE profiles SET sealed_state = ?1, \
                 snapshot_version = snapshot_version + 1, updated_at = ?2 \
                 WHERE id = ?3",
            )
            .bind(&sealed)
            .bind(now)
            .bind(&pid)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await?;
        let row = sqlx::query_scalar("SELECT snapshot_version FROM profiles WHERE id = ?1")
            .bind(profile_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.unwrap_or(0))
    }

    /// Idempotent profile ACL grant.
    pub async fn grant_profile_principal(
        &self,
        profile_id: &str,
        principal_id: &str,
    ) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (pid, principal) = (profile_id.to_string(), principal_id.to_string());
        self.retry_busy(|| async {
            sqlx::query(
                "INSERT OR IGNORE INTO profile_principals(profile_id, principal_id) \
                 VALUES(?1, ?2)",
            )
            .bind(&pid)
            .bind(&principal)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
        })
        .await?;
        Ok(())
    }

    /// Profile ACL principal ids.
    pub async fn profile_principals(&self, profile_id: &str) -> Result<Vec<String>, StoreError> {
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT principal_id FROM profile_principals WHERE profile_id = ?1 \
             ORDER BY principal_id ASC",
        )
        .bind(profile_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }
}

#[async_trait::async_trait]
impl VaultStore for SqliteStore {
    async fn get_vault_header(&self) -> Result<Option<String>, StoreError> {
        SqliteStore::get_vault_header(self).await
    }
    async fn put_vault_header(&self, header_json: &str, now: i64) -> Result<(), StoreError> {
        SqliteStore::put_vault_header(self, header_json, now).await
    }
    async fn put_vault_secret(&self, rec: &VaultSecretRecord) -> Result<(), StoreError> {
        SqliteStore::put_vault_secret(self, rec).await
    }
    async fn get_vault_secret(
        &self,
        alias: &str,
        key_name: &str,
    ) -> Result<Option<VaultSecretRecord>, StoreError> {
        SqliteStore::get_vault_secret(self, alias, key_name).await
    }
    async fn list_vault_secrets(&self) -> Result<Vec<VaultSecretRecord>, StoreError> {
        SqliteStore::list_vault_secrets(self).await
    }
    async fn delete_vault_secret(&self, alias: &str, key_name: &str) -> Result<bool, StoreError> {
        SqliteStore::delete_vault_secret(self, alias, key_name).await
    }
    async fn create_profile(&self, rec: &ProfileRecord) -> Result<(), StoreError> {
        SqliteStore::create_profile(self, rec).await
    }
    async fn get_profile(&self, id_or_name: &str) -> Result<Option<ProfileRecord>, StoreError> {
        SqliteStore::get_profile(self, id_or_name).await
    }
    async fn list_profiles(&self) -> Result<Vec<ProfileRecord>, StoreError> {
        SqliteStore::list_profiles(self).await
    }
    async fn put_profile_state(
        &self,
        profile_id: &str,
        sealed_state: &[u8],
        now: i64,
    ) -> Result<i64, StoreError> {
        SqliteStore::put_profile_state(self, profile_id, sealed_state, now).await
    }
    async fn grant_profile_principal(
        &self,
        profile_id: &str,
        principal_id: &str,
    ) -> Result<(), StoreError> {
        SqliteStore::grant_profile_principal(self, profile_id, principal_id).await
    }
    async fn profile_principals(&self, profile_id: &str) -> Result<Vec<String>, StoreError> {
        SqliteStore::profile_principals(self, profile_id).await
    }
}

#[async_trait::async_trait]
#[async_trait::async_trait]
impl SessionStore for SqliteStore {
    async fn create_session(&self, rec: &SessionRecord) -> Result<(), StoreError> {
        SqliteStore::create_session(self, rec).await
    }
    async fn get_session_scoped(
        &self,
        session_id: &str,
        principal_id: Option<&str>,
    ) -> Result<Option<SessionRecord>, StoreError> {
        SqliteStore::get_session(self, session_id, principal_id).await
    }
    async fn list_live_sessions(
        &self,
        principal_id: &str,
    ) -> Result<Vec<SessionRecord>, StoreError> {
        SqliteStore::list_live_sessions(self, principal_id).await
    }
    async fn set_session_state(
        &self,
        session_id: &str,
        state: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        SqliteStore::set_session_state(self, session_id, state, now).await
    }
    async fn touch_session(
        &self,
        session_id: &str,
        now: i64,
        pages_delta: i64,
        actions_delta: i64,
        current_url: Option<&str>,
    ) -> Result<(), StoreError> {
        SqliteStore::touch_session(
            self,
            session_id,
            now,
            pages_delta,
            actions_delta,
            current_url,
        )
        .await
    }
    async fn issue_session_grant(&self, rec: &SessionGrantRecord) -> Result<(), StoreError> {
        SqliteStore::issue_session_grant(self, rec).await
    }
    async fn list_session_grants(
        &self,
        session_id: &str,
        now: i64,
    ) -> Result<Vec<SessionGrantRecord>, StoreError> {
        SqliteStore::list_session_grants(self, session_id, now).await
    }
    async fn revoke_session_grant(
        &self,
        session_id: &str,
        scope: Option<&str>,
        now: i64,
    ) -> Result<u64, StoreError> {
        SqliteStore::revoke_session_grant(self, session_id, scope, now).await
    }
    #[allow(clippy::too_many_arguments)]
    async fn append_action_log(
        &self,
        session_id: &str,
        action: &str,
        payload_json: &str,
        args_hash: &str,
        result_json: &str,
        grant_scopes_used: &[String],
        actor_principal_id: &str,
        now: i64,
    ) -> Result<i64, StoreError> {
        SqliteStore::append_action_log(
            self,
            session_id,
            action,
            payload_json,
            args_hash,
            result_json,
            grant_scopes_used,
            actor_principal_id,
            now,
        )
        .await
    }
    async fn list_action_log(&self, session_id: &str) -> Result<Vec<ActionLogRecord>, StoreError> {
        SqliteStore::list_action_log(self, session_id).await
    }
    async fn put_snapshot_attributed(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        session_id: &str,
        principal_id: &str,
        now: i64,
    ) -> Result<String, StoreError> {
        SqliteStore::put_snapshot_attributed(
            self,
            bytes,
            content_type,
            session_id,
            principal_id,
            now,
        )
        .await
    }
}

#[async_trait::async_trait]
impl AuthStore for SqliteStore {
    async fn create_principal(&self, rec: &PrincipalRecord) -> Result<(), StoreError> {
        SqliteStore::create_principal(self, rec).await
    }
    async fn get_principal(&self, id: &str) -> Result<Option<PrincipalRecord>, StoreError> {
        SqliteStore::get_principal(self, id).await
    }
    async fn get_principal_by_name(
        &self,
        name: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError> {
        SqliteStore::get_principal_by_name(self, name).await
    }
    async fn list_principals(&self) -> Result<Vec<PrincipalRecord>, StoreError> {
        SqliteStore::list_principals(self).await
    }
    async fn find_principal_by_key_lookup(
        &self,
        lookup_hash: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError> {
        SqliteStore::find_principal_by_key_lookup(self, lookup_hash).await
    }
    async fn revoke_principal(&self, id: &str, now: i64) -> Result<bool, StoreError> {
        SqliteStore::revoke_principal(self, id, now).await
    }
    async fn append_audit(
        &self,
        principal_id: &str,
        action: &str,
        target: &str,
        decision: &str,
        detail_json: &str,
        now: i64,
    ) -> Result<i64, StoreError> {
        SqliteStore::append_audit(
            self,
            principal_id,
            action,
            target,
            decision,
            detail_json,
            now,
        )
        .await
    }
    async fn list_audit(&self, limit: usize) -> Result<Vec<AuditRecord>, StoreError> {
        SqliteStore::list_audit(self, limit).await
    }
    async fn increment_usage(
        &self,
        principal_id: &str,
        day: &str,
        pages: i64,
        requests: i64,
    ) -> Result<(), StoreError> {
        SqliteStore::increment_usage(self, principal_id, day, pages, requests).await
    }
    async fn get_usage(&self, principal_id: &str, day: &str) -> Result<UsageRecord, StoreError> {
        SqliteStore::get_usage(self, principal_id, day).await
    }
    async fn try_reserve_usage(
        &self,
        principal_id: &str,
        day: &str,
        pages: i64,
        requests: i64,
        max_pages: Option<i64>,
        max_requests: Option<i64>,
    ) -> Result<bool, StoreError> {
        SqliteStore::try_reserve_usage(
            self,
            principal_id,
            day,
            pages,
            requests,
            max_pages,
            max_requests,
        )
        .await
    }
    async fn try_reserve_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls: i64,
        tokens: i64,
        max_calls: Option<i64>,
        max_tokens: Option<i64>,
    ) -> Result<bool, StoreError> {
        SqliteStore::try_reserve_llm_usage(
            self,
            principal_id,
            day,
            calls,
            tokens,
            max_calls,
            max_tokens,
        )
        .await
    }
    async fn adjust_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls_delta: i64,
        tokens_delta: i64,
    ) -> Result<(), StoreError> {
        SqliteStore::adjust_llm_usage(self, principal_id, day, calls_delta, tokens_delta).await
    }
    async fn record_llm_usage(&self, rec: &LlmUsageRecordRow) -> Result<i64, StoreError> {
        SqliteStore::record_llm_usage(self, rec).await
    }
    async fn list_llm_usage(
        &self,
        principal_id: &str,
        limit: usize,
    ) -> Result<Vec<LlmUsageRecordRow>, StoreError> {
        SqliteStore::list_llm_usage(self, principal_id, limit).await
    }
}

#[async_trait::async_trait]
impl BlobStore for SqliteStore {
    async fn put(&self, content_type: Option<&str>, bytes: &[u8]) -> Result<String, StoreError> {
        self.blobs.put(content_type, bytes).await
    }

    async fn get(&self, snapshot_id: &str) -> Result<Option<Vec<u8>>, StoreError> {
        self.blobs.get(snapshot_id).await
    }

    async fn exists(&self, snapshot_id: &str) -> Result<bool, StoreError> {
        self.blobs.exists(snapshot_id).await
    }
}

/// Either state backend, delegating per call (Batch 5). Pairing rule:
/// the blob bytes for rows in this store must live in the blob backend
/// constructed alongside it (`connect_backend`); for SQLite the paired
/// handle is the store's internal local blob store, for Postgres the
/// `AnyBlobStore` handed to `PgStore::connect`.
#[derive(Clone)]
pub enum AnyStore {
    /// SQLite backend.
    Sqlite(SqliteStore),
    /// Postgres backend.
    Postgres(PgStore),
}

impl AnyStore {
    /// Backend kind label (`"sqlite"` / `"postgres"`) for `doctor`.
    pub fn backend_kind(&self) -> &'static str {
        match self {
            AnyStore::Sqlite(_) => "sqlite",
            AnyStore::Postgres(_) => "postgres",
        }
    }

    /// Connectivity check for `doctor` (SQLite integrity / PG `SELECT 1`).
    pub async fn ping(&self) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                let integrity = s.integrity_check().await?;
                if integrity == "ok" {
                    Ok(())
                } else {
                    Err(StoreError::Blob(format!("integrity_check: {integrity}")))
                }
            }
            AnyStore::Postgres(p) => p.ping().await,
        }
    }
}

#[async_trait::async_trait]
impl StateStore for AnyStore {
    async fn init_schema(&self) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::init_schema(s).await,
            AnyStore::Postgres(p) => StateStore::init_schema(p).await,
        }
    }
    async fn enqueue_job(
        &self,
        job_id: &str,
        op: &str,
        spec: &str,
        idempotency_key: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::enqueue_job(s, job_id, op, spec, idempotency_key, now).await
            }
            AnyStore::Postgres(p) => {
                StateStore::enqueue_job(p, job_id, op, spec, idempotency_key, now).await
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    async fn enqueue_job_for_principal(
        &self,
        job_id: &str,
        op: &str,
        spec: &str,
        idempotency_key: Option<&str>,
        submitted_by: Option<&str>,
        dataset: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::enqueue_job_for_principal(
                    s,
                    job_id,
                    op,
                    spec,
                    idempotency_key,
                    submitted_by,
                    dataset,
                    now,
                )
                .await
            }
            AnyStore::Postgres(p) => {
                StateStore::enqueue_job_for_principal(
                    p,
                    job_id,
                    op,
                    spec,
                    idempotency_key,
                    submitted_by,
                    dataset,
                    now,
                )
                .await
            }
        }
    }
    async fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::get_job(s, job_id).await,
            AnyStore::Postgres(p) => StateStore::get_job(p, job_id).await,
        }
    }
    async fn list_jobs(
        &self,
        limit: usize,
        state: Option<&str>,
    ) -> Result<Vec<JobRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_jobs(s, limit, state).await,
            AnyStore::Postgres(p) => StateStore::list_jobs(p, limit, state).await,
        }
    }
    async fn cancel_job(&self, job_id: &str, now: i64) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::cancel_job(s, job_id, now).await,
            AnyStore::Postgres(p) => StateStore::cancel_job(p, job_id, now).await,
        }
    }
    async fn claim_next_job(
        &self,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<JobClaim>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::claim_next_job(s, owner, lease_ttl_secs, now).await,
            AnyStore::Postgres(p) => {
                StateStore::claim_next_job(p, owner, lease_ttl_secs, now).await
            }
        }
    }
    async fn complete_job(
        &self,
        claim: &JobClaim,
        owner: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::complete_job(s, claim, owner, now).await,
            AnyStore::Postgres(p) => StateStore::complete_job(p, claim, owner, now).await,
        }
    }
    async fn fail_job(&self, claim: &JobClaim, owner: &str, now: i64) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::fail_job(s, claim, owner, now).await,
            AnyStore::Postgres(p) => StateStore::fail_job(p, claim, owner, now).await,
        }
    }
    async fn list_jobs_keyset(
        &self,
        limit: usize,
        state: Option<&str>,
        op: Option<&str>,
        after: Option<(i64, String)>,
    ) -> Result<Vec<JobRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_jobs_keyset(s, limit, state, op, after).await,
            AnyStore::Postgres(p) => StateStore::list_jobs_keyset(p, limit, state, op, after).await,
        }
    }
    async fn list_job_events(
        &self,
        job_id: &str,
        after_seq: i64,
        limit: usize,
    ) -> Result<Vec<JobEventRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_job_events(s, job_id, after_seq, limit).await,
            AnyStore::Postgres(p) => StateStore::list_job_events(p, job_id, after_seq, limit).await,
        }
    }
    async fn record_event(
        &self,
        job_id: &str,
        kind: &str,
        payload: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::record_event(s, job_id, kind, payload, now).await,
            AnyStore::Postgres(p) => StateStore::record_event(p, job_id, kind, payload, now).await,
        }
    }
    async fn create_schedule(
        &self,
        id: &str,
        op: &str,
        spec: &str,
        every_seconds: i64,
        next_due: i64,
    ) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::create_schedule(s, id, op, spec, every_seconds, next_due).await
            }
            AnyStore::Postgres(p) => {
                StateStore::create_schedule(p, id, op, spec, every_seconds, next_due).await
            }
        }
    }
    async fn acquire_scheduler_lease(
        &self,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<i64>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::acquire_scheduler_lease(s, owner, lease_ttl_secs, now).await
            }
            AnyStore::Postgres(p) => {
                StateStore::acquire_scheduler_lease(p, owner, lease_ttl_secs, now).await
            }
        }
    }
    async fn fire_due_schedules(
        &self,
        owner: &str,
        fencing_token: i64,
        max_per_schedule: usize,
        now: i64,
    ) -> Result<usize, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::fire_due_schedules(s, owner, fencing_token, max_per_schedule, now).await
            }
            AnyStore::Postgres(p) => {
                StateStore::fire_due_schedules(p, owner, fencing_token, max_per_schedule, now).await
            }
        }
    }
    async fn create_schedule_full(&self, rec: &ScheduleRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::create_schedule_full(s, rec).await,
            AnyStore::Postgres(p) => StateStore::create_schedule_full(p, rec).await,
        }
    }
    async fn get_schedule(&self, id: &str) -> Result<Option<ScheduleRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::get_schedule(s, id).await,
            AnyStore::Postgres(p) => StateStore::get_schedule(p, id).await,
        }
    }
    async fn list_schedules(&self) -> Result<Vec<ScheduleRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_schedules(s).await,
            AnyStore::Postgres(p) => StateStore::list_schedules(p).await,
        }
    }
    async fn list_due_schedules(&self, now: i64) -> Result<Vec<ScheduleRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_due_schedules(s, now).await,
            AnyStore::Postgres(p) => StateStore::list_due_schedules(p, now).await,
        }
    }
    async fn update_schedule_next_due(&self, id: &str, next_due: i64) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::update_schedule_next_due(s, id, next_due).await,
            AnyStore::Postgres(p) => StateStore::update_schedule_next_due(p, id, next_due).await,
        }
    }
    async fn delete_schedule(&self, id: &str) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::delete_schedule(s, id).await,
            AnyStore::Postgres(p) => StateStore::delete_schedule(p, id).await,
        }
    }
    async fn create_monitor(&self, rec: &MonitorRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::create_monitor(s, rec).await,
            AnyStore::Postgres(p) => StateStore::create_monitor(p, rec).await,
        }
    }
    async fn list_monitors(&self) -> Result<Vec<MonitorRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_monitors(s).await,
            AnyStore::Postgres(p) => StateStore::list_monitors(p).await,
        }
    }
    async fn append_diff(&self, rec: &DiffRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::append_diff(s, rec).await,
            AnyStore::Postgres(p) => StateStore::append_diff(p, rec).await,
        }
    }
    async fn list_diffs_page(
        &self,
        monitor_id: &str,
        after: Option<(i64, String)>,
        limit: usize,
    ) -> Result<Vec<DiffRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_diffs_page(s, monitor_id, after, limit).await,
            AnyStore::Postgres(p) => StateStore::list_diffs_page(p, monitor_id, after, limit).await,
        }
    }
    async fn list_diffs(
        &self,
        monitor_id: &str,
        limit: usize,
    ) -> Result<Vec<DiffRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_diffs(s, monitor_id, limit).await,
            AnyStore::Postgres(p) => StateStore::list_diffs(p, monitor_id, limit).await,
        }
    }
    async fn create_webhook(&self, rec: &WebhookRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::create_webhook(s, rec).await,
            AnyStore::Postgres(p) => StateStore::create_webhook(p, rec).await,
        }
    }
    async fn list_webhooks(&self) -> Result<Vec<WebhookRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_webhooks(s).await,
            AnyStore::Postgres(p) => StateStore::list_webhooks(p).await,
        }
    }
    async fn delete_webhook(&self, id: &str) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::delete_webhook(s, id).await,
            AnyStore::Postgres(p) => StateStore::delete_webhook(p, id).await,
        }
    }
    async fn create_dataset(&self, id: &str, name: &str, now: i64) -> Result<String, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::create_dataset(s, id, name, now).await,
            AnyStore::Postgres(p) => StateStore::create_dataset(p, id, name, now).await,
        }
    }
    async fn get_dataset_by_id(&self, id: &str) -> Result<Option<DatasetRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::get_dataset_by_id(s, id).await,
            AnyStore::Postgres(p) => StateStore::get_dataset_by_id(p, id).await,
        }
    }
    async fn get_dataset_by_name(&self, name: &str) -> Result<Option<DatasetRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::get_dataset_by_name(s, name).await,
            AnyStore::Postgres(p) => StateStore::get_dataset_by_name(p, name).await,
        }
    }
    async fn list_datasets(&self) -> Result<Vec<DatasetRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_datasets(s).await,
            AnyStore::Postgres(p) => StateStore::list_datasets(p).await,
        }
    }
    async fn create_dataset_version(
        &self,
        rec: &DatasetVersionRecord,
    ) -> Result<DatasetVersionRecord, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::create_dataset_version(s, rec).await,
            AnyStore::Postgres(p) => StateStore::create_dataset_version(p, rec).await,
        }
    }
    async fn append_dataset_item_with_payload(
        &self,
        job_id: &str,
        dataset: &str,
        url_key: &str,
        snapshot_id: &str,
        payload: Option<&str>,
        now: i64,
    ) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::append_dataset_item_with_payload(
                    s,
                    job_id,
                    dataset,
                    url_key,
                    snapshot_id,
                    payload,
                    now,
                )
                .await
            }
            AnyStore::Postgres(p) => {
                StateStore::append_dataset_item_with_payload(
                    p,
                    job_id,
                    dataset,
                    url_key,
                    snapshot_id,
                    payload,
                    now,
                )
                .await
            }
        }
    }
    async fn dataset_item_count(&self, dataset: &str) -> Result<i64, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::dataset_item_count(s, dataset).await,
            AnyStore::Postgres(p) => StateStore::dataset_item_count(p, dataset).await,
        }
    }
    async fn list_dataset_items_page(
        &self,
        dataset: &str,
        after: Option<(i64, i64, String)>,
        limit: usize,
    ) -> Result<Vec<DatasetItemRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::list_dataset_items_page(s, dataset, after, limit).await
            }
            AnyStore::Postgres(p) => {
                StateStore::list_dataset_items_page(p, dataset, after, limit).await
            }
        }
    }
    async fn list_dataset_items_page_scoped(
        &self,
        caller: Option<&str>,
        dataset: &str,
        after: Option<(i64, i64, String)>,
        limit: usize,
    ) -> Result<Vec<DatasetItemRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::list_dataset_items_page_scoped(s, caller, dataset, after, limit).await
            }
            AnyStore::Postgres(p) => {
                StateStore::list_dataset_items_page_scoped(p, caller, dataset, after, limit).await
            }
        }
    }
    async fn get_monitor(&self, id: &str) -> Result<Option<MonitorRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::get_monitor(s, id).await,
            AnyStore::Postgres(p) => StateStore::get_monitor(p, id).await,
        }
    }
    async fn update_monitor_checked(
        &self,
        id: &str,
        checked_at: i64,
        last_error: Option<&str>,
    ) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::update_monitor_checked(s, id, checked_at, last_error).await
            }
            AnyStore::Postgres(p) => {
                StateStore::update_monitor_checked(p, id, checked_at, last_error).await
            }
        }
    }
    async fn latest_page_by_url(&self, url: &str) -> Result<Option<PageBaseline>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::latest_page_by_url(s, url).await,
            AnyStore::Postgres(p) => StateStore::latest_page_by_url(p, url).await,
        }
    }
    #[allow(clippy::too_many_arguments)]
    async fn upsert_page_baseline(
        &self,
        job_id: &str,
        url: &str,
        final_url: &str,
        status: i64,
        snapshot_id: &str,
        simhash: u64,
        now: i64,
    ) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::upsert_page_baseline(
                    s,
                    job_id,
                    url,
                    final_url,
                    status,
                    snapshot_id,
                    simhash,
                    now,
                )
                .await
            }
            AnyStore::Postgres(p) => {
                StateStore::upsert_page_baseline(
                    p,
                    job_id,
                    url,
                    final_url,
                    status,
                    snapshot_id,
                    simhash,
                    now,
                )
                .await
            }
        }
    }
    async fn create_delivery(&self, rec: &DeliveryRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::create_delivery(s, rec).await,
            AnyStore::Postgres(p) => StateStore::create_delivery(p, rec).await,
        }
    }
    async fn update_delivery(
        &self,
        id: &str,
        attempts: i64,
        last_status: i64,
        delivered_at: Option<i64>,
    ) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::update_delivery(s, id, attempts, last_status, delivered_at).await
            }
            AnyStore::Postgres(p) => {
                StateStore::update_delivery(p, id, attempts, last_status, delivered_at).await
            }
        }
    }
    async fn list_deliveries(
        &self,
        webhook_id: &str,
        limit: usize,
    ) -> Result<Vec<DeliveryRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_deliveries(s, webhook_id, limit).await,
            AnyStore::Postgres(p) => StateStore::list_deliveries(p, webhook_id, limit).await,
        }
    }
    async fn delete_old_deliveries(&self, before: i64) -> Result<u64, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::delete_old_deliveries(s, before).await,
            AnyStore::Postgres(p) => StateStore::delete_old_deliveries(p, before).await,
        }
    }
    async fn create_recipe(&self, rec: &RecipeRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::create_recipe(s, rec).await,
            AnyStore::Postgres(p) => StateStore::create_recipe(p, rec).await,
        }
    }
    async fn get_recipe(&self, id: &str) -> Result<Option<RecipeRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::get_recipe(s, id).await,
            AnyStore::Postgres(p) => StateStore::get_recipe(p, id).await,
        }
    }
    async fn create_recipe_version(&self, rec: &RecipeVersionRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::create_recipe_version(s, rec).await,
            AnyStore::Postgres(p) => StateStore::create_recipe_version(p, rec).await,
        }
    }
    async fn get_recipe_version(
        &self,
        id: &str,
        version: i64,
    ) -> Result<Option<RecipeVersionRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::get_recipe_version(s, id, version).await,
            AnyStore::Postgres(p) => StateStore::get_recipe_version(p, id, version).await,
        }
    }
    async fn latest_recipe_version(
        &self,
        id: &str,
    ) -> Result<Option<RecipeVersionRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::latest_recipe_version(s, id).await,
            AnyStore::Postgres(p) => StateStore::latest_recipe_version(p, id).await,
        }
    }
    async fn list_recipe_versions(&self) -> Result<Vec<RecipeVersionRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_recipe_versions(s).await,
            AnyStore::Postgres(p) => StateStore::list_recipe_versions(p).await,
        }
    }
    async fn page_url_by_snapshot(&self, snapshot_id: &str) -> Result<Option<String>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::page_url_by_snapshot(s, snapshot_id).await,
            AnyStore::Postgres(p) => StateStore::page_url_by_snapshot(p, snapshot_id).await,
        }
    }
    async fn snapshot_url_scoped(
        &self,
        caller: Option<&str>,
        snapshot_id: &str,
    ) -> Result<Option<String>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::snapshot_url_scoped(s, caller, snapshot_id).await,
            AnyStore::Postgres(p) => StateStore::snapshot_url_scoped(p, caller, snapshot_id).await,
        }
    }
    async fn list_recent_snapshots(&self, limit: usize) -> Result<Vec<SnapshotRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_recent_snapshots(s, limit).await,
            AnyStore::Postgres(p) => StateStore::list_recent_snapshots(p, limit).await,
        }
    }
    async fn list_recent_snapshots_scoped(
        &self,
        caller: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SnapshotRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_recent_snapshots_scoped(s, caller, limit).await,
            AnyStore::Postgres(p) => {
                StateStore::list_recent_snapshots_scoped(p, caller, limit).await
            }
        }
    }
    async fn snapshot_visible_to(
        &self,
        caller: Option<&str>,
        snapshot_id: &str,
    ) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::snapshot_visible_to(s, caller, snapshot_id).await,
            AnyStore::Postgres(p) => StateStore::snapshot_visible_to(p, caller, snapshot_id).await,
        }
    }
    async fn get_snapshot(&self, snapshot_id: &str) -> Result<Option<SnapshotRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::get_snapshot(s, snapshot_id).await,
            AnyStore::Postgres(p) => StateStore::get_snapshot(p, snapshot_id).await,
        }
    }
    async fn list_dataset_versions(
        &self,
        dataset_id: &str,
    ) -> Result<Vec<DatasetVersionRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_dataset_versions(s, dataset_id).await,
            AnyStore::Postgres(p) => StateStore::list_dataset_versions(p, dataset_id).await,
        }
    }
    async fn put_blob(&self, bytes: &[u8], now: i64) -> Result<String, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::put_blob(s, bytes, now).await,
            AnyStore::Postgres(p) => StateStore::put_blob(p, bytes, now).await,
        }
    }
    async fn put_snapshot(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::put_snapshot(s, bytes, content_type, now).await,
            AnyStore::Postgres(p) => StateStore::put_snapshot(p, bytes, content_type, now).await,
        }
    }
    async fn put_snapshot_with_origin(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        principal_id: Option<&str>,
        url: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::put_snapshot_with_origin(s, bytes, content_type, principal_id, url, now)
                    .await
            }
            AnyStore::Postgres(p) => {
                StateStore::put_snapshot_with_origin(p, bytes, content_type, principal_id, url, now)
                    .await
            }
        }
    }
    async fn get_snapshot_body(&self, snapshot_id: &str) -> Result<Option<Vec<u8>>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::get_snapshot_body(s, snapshot_id).await,
            AnyStore::Postgres(p) => StateStore::get_snapshot_body(p, snapshot_id).await,
        }
    }
    async fn enqueue_frontier(
        &self,
        job_id: &str,
        urls: &[String],
        depth: i64,
        now: i64,
    ) -> Result<usize, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::enqueue_frontier(s, job_id, urls, depth, now).await,
            AnyStore::Postgres(p) => {
                StateStore::enqueue_frontier(p, job_id, urls, depth, now).await
            }
        }
    }
    async fn claim_frontier(
        &self,
        job_id: &str,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<FrontierClaim>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::claim_frontier(s, job_id, owner, lease_ttl_secs, now).await
            }
            AnyStore::Postgres(p) => {
                StateStore::claim_frontier(p, job_id, owner, lease_ttl_secs, now).await
            }
        }
    }
    async fn claim_frontier_batch(
        &self,
        job_id: &str,
        owner: &str,
        n: usize,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Vec<FrontierClaim>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::claim_frontier_batch(s, job_id, owner, n, lease_ttl_secs, now).await
            }
            AnyStore::Postgres(p) => {
                StateStore::claim_frontier_batch(p, job_id, owner, n, lease_ttl_secs, now).await
            }
        }
    }
    async fn release_frontier(
        &self,
        claim: &FrontierClaim,
        owner: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::release_frontier(s, claim, owner, now).await,
            AnyStore::Postgres(p) => StateStore::release_frontier(p, claim, owner, now).await,
        }
    }
    async fn complete_frontier(
        &self,
        claim: &FrontierClaim,
        owner: &str,
        outcome: &FrontierOutcome,
        now: i64,
    ) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::complete_frontier(s, claim, owner, outcome, now).await
            }
            AnyStore::Postgres(p) => {
                StateStore::complete_frontier(p, claim, owner, outcome, now).await
            }
        }
    }
    async fn complete_page(
        &self,
        input: &CompletePage<'_>,
    ) -> Result<CompletePageResult, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::complete_page(s, input).await,
            AnyStore::Postgres(p) => StateStore::complete_page(p, input).await,
        }
    }
    async fn frontier_counts(&self, job_id: &str) -> Result<FrontierCounts, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::frontier_counts(s, job_id).await,
            AnyStore::Postgres(p) => StateStore::frontier_counts(p, job_id).await,
        }
    }
    async fn append_dataset_item(
        &self,
        job_id: &str,
        dataset: &str,
        url_key: &str,
        snapshot_id: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                StateStore::append_dataset_item(s, job_id, dataset, url_key, snapshot_id, now).await
            }
            AnyStore::Postgres(p) => {
                StateStore::append_dataset_item(p, job_id, dataset, url_key, snapshot_id, now).await
            }
        }
    }
    async fn record_events_batch(
        &self,
        job_id: &str,
        events: &[(String, String)],
        now: i64,
    ) -> Result<usize, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::record_events_batch(s, job_id, events, now).await,
            AnyStore::Postgres(p) => StateStore::record_events_batch(p, job_id, events, now).await,
        }
    }
    async fn sorted_page_urls(&self, job_id: &str) -> Result<Vec<String>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::sorted_page_urls(s, job_id).await,
            AnyStore::Postgres(p) => StateStore::sorted_page_urls(p, job_id).await,
        }
    }
    async fn sorted_dataset_urls(
        &self,
        job_id: &str,
        dataset: &str,
    ) -> Result<Vec<String>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::sorted_dataset_urls(s, job_id, dataset).await,
            AnyStore::Postgres(p) => StateStore::sorted_dataset_urls(p, job_id, dataset).await,
        }
    }
    async fn page_failure_counts(&self, job_id: &str) -> Result<Vec<(String, i64)>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::page_failure_counts(s, job_id).await,
            AnyStore::Postgres(p) => StateStore::page_failure_counts(p, job_id).await,
        }
    }
    async fn health(&self) -> Result<StoreHealth, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::health(s).await,
            AnyStore::Postgres(p) => StateStore::health(p).await,
        }
    }
    async fn purge_urls(&self, urls: &[String]) -> Result<PurgeOutcome, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::purge_urls(s, urls).await,
            AnyStore::Postgres(p) => StateStore::purge_urls(p, urls).await,
        }
    }
    async fn list_snapshot_relpaths(&self) -> Result<Vec<String>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => StateStore::list_snapshot_relpaths(s).await,
            AnyStore::Postgres(p) => StateStore::list_snapshot_relpaths(p).await,
        }
    }
}

#[async_trait::async_trait]
impl SessionStore for AnyStore {
    async fn create_session(&self, rec: &SessionRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => SessionStore::create_session(s, rec).await,
            AnyStore::Postgres(p) => SessionStore::create_session(p, rec).await,
        }
    }
    async fn get_session_scoped(
        &self,
        session_id: &str,
        principal_id: Option<&str>,
    ) -> Result<Option<SessionRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                SessionStore::get_session_scoped(s, session_id, principal_id).await
            }
            AnyStore::Postgres(p) => {
                SessionStore::get_session_scoped(p, session_id, principal_id).await
            }
        }
    }
    async fn list_live_sessions(
        &self,
        principal_id: &str,
    ) -> Result<Vec<SessionRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => SessionStore::list_live_sessions(s, principal_id).await,
            AnyStore::Postgres(p) => SessionStore::list_live_sessions(p, principal_id).await,
        }
    }
    async fn set_session_state(
        &self,
        session_id: &str,
        state: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => SessionStore::set_session_state(s, session_id, state, now).await,
            AnyStore::Postgres(p) => {
                SessionStore::set_session_state(p, session_id, state, now).await
            }
        }
    }
    async fn touch_session(
        &self,
        session_id: &str,
        now: i64,
        pages_delta: i64,
        actions_delta: i64,
        current_url: Option<&str>,
    ) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                SessionStore::touch_session(
                    s,
                    session_id,
                    now,
                    pages_delta,
                    actions_delta,
                    current_url,
                )
                .await
            }
            AnyStore::Postgres(p) => {
                SessionStore::touch_session(
                    p,
                    session_id,
                    now,
                    pages_delta,
                    actions_delta,
                    current_url,
                )
                .await
            }
        }
    }
    async fn issue_session_grant(&self, rec: &SessionGrantRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => SessionStore::issue_session_grant(s, rec).await,
            AnyStore::Postgres(p) => SessionStore::issue_session_grant(p, rec).await,
        }
    }
    async fn list_session_grants(
        &self,
        session_id: &str,
        now: i64,
    ) -> Result<Vec<SessionGrantRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => SessionStore::list_session_grants(s, session_id, now).await,
            AnyStore::Postgres(p) => SessionStore::list_session_grants(p, session_id, now).await,
        }
    }
    async fn revoke_session_grant(
        &self,
        session_id: &str,
        scope: Option<&str>,
        now: i64,
    ) -> Result<u64, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                SessionStore::revoke_session_grant(s, session_id, scope, now).await
            }
            AnyStore::Postgres(p) => {
                SessionStore::revoke_session_grant(p, session_id, scope, now).await
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    async fn append_action_log(
        &self,
        session_id: &str,
        action: &str,
        payload_json: &str,
        args_hash: &str,
        result_json: &str,
        grant_scopes_used: &[String],
        actor_principal_id: &str,
        now: i64,
    ) -> Result<i64, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                SessionStore::append_action_log(
                    s,
                    session_id,
                    action,
                    payload_json,
                    args_hash,
                    result_json,
                    grant_scopes_used,
                    actor_principal_id,
                    now,
                )
                .await
            }
            AnyStore::Postgres(p) => {
                SessionStore::append_action_log(
                    p,
                    session_id,
                    action,
                    payload_json,
                    args_hash,
                    result_json,
                    grant_scopes_used,
                    actor_principal_id,
                    now,
                )
                .await
            }
        }
    }
    async fn list_action_log(&self, session_id: &str) -> Result<Vec<ActionLogRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => SessionStore::list_action_log(s, session_id).await,
            AnyStore::Postgres(p) => SessionStore::list_action_log(p, session_id).await,
        }
    }
    async fn put_snapshot_attributed(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        session_id: &str,
        principal_id: &str,
        now: i64,
    ) -> Result<String, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                SessionStore::put_snapshot_attributed(
                    s,
                    bytes,
                    content_type,
                    session_id,
                    principal_id,
                    now,
                )
                .await
            }
            AnyStore::Postgres(p) => {
                SessionStore::put_snapshot_attributed(
                    p,
                    bytes,
                    content_type,
                    session_id,
                    principal_id,
                    now,
                )
                .await
            }
        }
    }
}

#[async_trait::async_trait]
impl VaultStore for AnyStore {
    async fn get_vault_header(&self) -> Result<Option<String>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => VaultStore::get_vault_header(s).await,
            AnyStore::Postgres(p) => VaultStore::get_vault_header(p).await,
        }
    }
    async fn put_vault_header(&self, header_json: &str, now: i64) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => VaultStore::put_vault_header(s, header_json, now).await,
            AnyStore::Postgres(p) => VaultStore::put_vault_header(p, header_json, now).await,
        }
    }
    async fn put_vault_secret(&self, rec: &VaultSecretRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => VaultStore::put_vault_secret(s, rec).await,
            AnyStore::Postgres(p) => VaultStore::put_vault_secret(p, rec).await,
        }
    }
    async fn get_vault_secret(
        &self,
        alias: &str,
        key_name: &str,
    ) -> Result<Option<VaultSecretRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => VaultStore::get_vault_secret(s, alias, key_name).await,
            AnyStore::Postgres(p) => VaultStore::get_vault_secret(p, alias, key_name).await,
        }
    }
    async fn list_vault_secrets(&self) -> Result<Vec<VaultSecretRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => VaultStore::list_vault_secrets(s).await,
            AnyStore::Postgres(p) => VaultStore::list_vault_secrets(p).await,
        }
    }
    async fn delete_vault_secret(&self, alias: &str, key_name: &str) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => VaultStore::delete_vault_secret(s, alias, key_name).await,
            AnyStore::Postgres(p) => VaultStore::delete_vault_secret(p, alias, key_name).await,
        }
    }
    async fn create_profile(&self, rec: &ProfileRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => VaultStore::create_profile(s, rec).await,
            AnyStore::Postgres(p) => VaultStore::create_profile(p, rec).await,
        }
    }
    async fn get_profile(&self, id_or_name: &str) -> Result<Option<ProfileRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => VaultStore::get_profile(s, id_or_name).await,
            AnyStore::Postgres(p) => VaultStore::get_profile(p, id_or_name).await,
        }
    }
    async fn list_profiles(&self) -> Result<Vec<ProfileRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => VaultStore::list_profiles(s).await,
            AnyStore::Postgres(p) => VaultStore::list_profiles(p).await,
        }
    }
    async fn put_profile_state(
        &self,
        profile_id: &str,
        sealed_state: &[u8],
        now: i64,
    ) -> Result<i64, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                VaultStore::put_profile_state(s, profile_id, sealed_state, now).await
            }
            AnyStore::Postgres(p) => {
                VaultStore::put_profile_state(p, profile_id, sealed_state, now).await
            }
        }
    }
    async fn grant_profile_principal(
        &self,
        profile_id: &str,
        principal_id: &str,
    ) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                VaultStore::grant_profile_principal(s, profile_id, principal_id).await
            }
            AnyStore::Postgres(p) => {
                VaultStore::grant_profile_principal(p, profile_id, principal_id).await
            }
        }
    }
    async fn profile_principals(&self, profile_id: &str) -> Result<Vec<String>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => VaultStore::profile_principals(s, profile_id).await,
            AnyStore::Postgres(p) => VaultStore::profile_principals(p, profile_id).await,
        }
    }
}

#[async_trait::async_trait]
impl AuthStore for AnyStore {
    async fn create_principal(&self, rec: &PrincipalRecord) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => AuthStore::create_principal(s, rec).await,
            AnyStore::Postgres(p) => AuthStore::create_principal(p, rec).await,
        }
    }
    async fn get_principal(&self, id: &str) -> Result<Option<PrincipalRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => AuthStore::get_principal(s, id).await,
            AnyStore::Postgres(p) => AuthStore::get_principal(p, id).await,
        }
    }
    async fn get_principal_by_name(
        &self,
        name: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => AuthStore::get_principal_by_name(s, name).await,
            AnyStore::Postgres(p) => AuthStore::get_principal_by_name(p, name).await,
        }
    }
    async fn list_principals(&self) -> Result<Vec<PrincipalRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => AuthStore::list_principals(s).await,
            AnyStore::Postgres(p) => AuthStore::list_principals(p).await,
        }
    }
    async fn find_principal_by_key_lookup(
        &self,
        lookup_hash: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => AuthStore::find_principal_by_key_lookup(s, lookup_hash).await,
            AnyStore::Postgres(p) => AuthStore::find_principal_by_key_lookup(p, lookup_hash).await,
        }
    }
    async fn revoke_principal(&self, id: &str, now: i64) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => AuthStore::revoke_principal(s, id, now).await,
            AnyStore::Postgres(p) => AuthStore::revoke_principal(p, id, now).await,
        }
    }
    async fn append_audit(
        &self,
        principal_id: &str,
        action: &str,
        target: &str,
        decision: &str,
        detail_json: &str,
        now: i64,
    ) -> Result<i64, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                AuthStore::append_audit(s, principal_id, action, target, decision, detail_json, now)
                    .await
            }
            AnyStore::Postgres(p) => {
                AuthStore::append_audit(p, principal_id, action, target, decision, detail_json, now)
                    .await
            }
        }
    }
    async fn list_audit(&self, limit: usize) -> Result<Vec<AuditRecord>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => AuthStore::list_audit(s, limit).await,
            AnyStore::Postgres(p) => AuthStore::list_audit(p, limit).await,
        }
    }
    async fn increment_usage(
        &self,
        principal_id: &str,
        day: &str,
        pages: i64,
        requests: i64,
    ) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                AuthStore::increment_usage(s, principal_id, day, pages, requests).await
            }
            AnyStore::Postgres(p) => {
                AuthStore::increment_usage(p, principal_id, day, pages, requests).await
            }
        }
    }
    async fn get_usage(&self, principal_id: &str, day: &str) -> Result<UsageRecord, StoreError> {
        match self {
            AnyStore::Sqlite(s) => AuthStore::get_usage(s, principal_id, day).await,
            AnyStore::Postgres(p) => AuthStore::get_usage(p, principal_id, day).await,
        }
    }
    async fn try_reserve_usage(
        &self,
        principal_id: &str,
        day: &str,
        pages: i64,
        requests: i64,
        max_pages: Option<i64>,
        max_requests: Option<i64>,
    ) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                AuthStore::try_reserve_usage(
                    s,
                    principal_id,
                    day,
                    pages,
                    requests,
                    max_pages,
                    max_requests,
                )
                .await
            }
            AnyStore::Postgres(p) => {
                AuthStore::try_reserve_usage(
                    p,
                    principal_id,
                    day,
                    pages,
                    requests,
                    max_pages,
                    max_requests,
                )
                .await
            }
        }
    }
    async fn try_reserve_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls: i64,
        tokens: i64,
        max_calls: Option<i64>,
        max_tokens: Option<i64>,
    ) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                AuthStore::try_reserve_llm_usage(
                    s,
                    principal_id,
                    day,
                    calls,
                    tokens,
                    max_calls,
                    max_tokens,
                )
                .await
            }
            AnyStore::Postgres(p) => {
                AuthStore::try_reserve_llm_usage(
                    p,
                    principal_id,
                    day,
                    calls,
                    tokens,
                    max_calls,
                    max_tokens,
                )
                .await
            }
        }
    }
    async fn adjust_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls_delta: i64,
        tokens_delta: i64,
    ) -> Result<(), StoreError> {
        match self {
            AnyStore::Sqlite(s) => {
                AuthStore::adjust_llm_usage(s, principal_id, day, calls_delta, tokens_delta).await
            }
            AnyStore::Postgres(p) => {
                AuthStore::adjust_llm_usage(p, principal_id, day, calls_delta, tokens_delta).await
            }
        }
    }
    async fn record_llm_usage(&self, rec: &LlmUsageRecordRow) -> Result<i64, StoreError> {
        match self {
            AnyStore::Sqlite(s) => AuthStore::record_llm_usage(s, rec).await,
            AnyStore::Postgres(p) => AuthStore::record_llm_usage(p, rec).await,
        }
    }
    async fn list_llm_usage(
        &self,
        principal_id: &str,
        limit: usize,
    ) -> Result<Vec<LlmUsageRecordRow>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => AuthStore::list_llm_usage(s, principal_id, limit).await,
            AnyStore::Postgres(p) => AuthStore::list_llm_usage(p, principal_id, limit).await,
        }
    }
}

#[async_trait::async_trait]
impl BlobStore for AnyStore {
    async fn put(&self, content_type: Option<&str>, bytes: &[u8]) -> Result<String, StoreError> {
        match self {
            AnyStore::Sqlite(s) => BlobStore::put(s, content_type, bytes).await,
            AnyStore::Postgres(p) => BlobStore::put(p, content_type, bytes).await,
        }
    }

    async fn get(&self, snapshot_id: &str) -> Result<Option<Vec<u8>>, StoreError> {
        match self {
            AnyStore::Sqlite(s) => BlobStore::get(s, snapshot_id).await,
            AnyStore::Postgres(p) => BlobStore::get(p, snapshot_id).await,
        }
    }

    async fn exists(&self, snapshot_id: &str) -> Result<bool, StoreError> {
        match self {
            AnyStore::Sqlite(s) => BlobStore::exists(s, snapshot_id).await,
            AnyStore::Postgres(p) => BlobStore::exists(p, snapshot_id).await,
        }
    }
}
