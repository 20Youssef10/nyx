//! Postgres state backend (Phase 2 Batch 5, WS4).
//!
//! Per-backend SQL lives here (duplication over a dialect shim, per the
//! Batch 0 dialect probe): `$n` placeholders, `ON CONFLICT` with explicit
//! targets, `BIGSERIAL` identity columns, BIGINT counters/timestamps
//! (unix seconds as TEXT-free integers, mirroring the SQLite schema's
//! conventions so record shapes are backend-identical). Flags
//! (`enabled`, `revoked`, `allow_private`) stay BIGINT 0/1 for the same
//! reason. Claims use `SELECT … FOR UPDATE SKIP LOCKED` subqueries (the
//! PG queue pattern) behind the same trait methods; fencing semantics
//! are identical to SQLite (S1 invariant: leases in all backends).
//!
//! `complete_page` runs in one sqlx `Transaction` with fencing checks
//! inside the transaction, mirroring the SQLite single-tx shape.

use std::time::Duration;

use sqlx::postgres::{PgPool, PgPoolOptions, PgRow};
use sqlx::Row;

use crate::blob::{blob_relpath, AnyBlobStore, BlobStore};
use crate::validate_recipe_artefact_json;
use crate::{
    ActionLogRecord, AuditRecord, BudgetRecord, CompletePage, CompletePageResult,
    DatasetItemRecord, DatasetRecord, DatasetVersionRecord, DeliveryRecord, DiffRecord,
    FrontierClaim, FrontierCounts, FrontierOutcome, JobClaim, JobEventRecord, JobRecord,
    LlmUsageRecordRow, MonitorRecord, PageBaseline, PrincipalRecord, ProfileRecord, PurgeOutcome,
    RecipeRecord, RecipeVersionRecord, ScheduleRecord, SessionBudgetRecord, SessionGrantRecord,
    SessionRecord, SnapshotRecord, StateStore, StoreError, StoreHealth, UsageRecord,
    VaultSecretRecord, WebhookRecord, DEFAULT_MAX_RETRIES,
};

/// Default Postgres pool size for `connect` (single-node server mode).
pub const PG_DEFAULT_MAX_CONNECTIONS: u32 = 8;

/// Postgres-backed store paired with a blob backend (bytes may be
/// local or S3; the pairing is by construction in `connect_backend`).
#[derive(Clone)]
pub struct PgStore {
    pool: PgPool,
    blobs: AnyBlobStore,
    max_retries: u32,
}

impl PgStore {
    /// Open a pool for `url` (maximum 8 connections) paired with `blobs`.
    /// Performs no schema writes (see `init_schema` via `StateStore`).
    pub async fn connect(url: &str, blobs: AnyBlobStore) -> Result<Self, StoreError> {
        Self::connect_with(url, blobs, PG_DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_RETRIES).await
    }

    /// Open with explicit pool size + retry budget.
    pub async fn connect_with(
        url: &str,
        blobs: AnyBlobStore,
        max_connections: u32,
        max_retries: u32,
    ) -> Result<Self, StoreError> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .connect(url)
            .await?;
        Ok(PgStore {
            pool,
            blobs,
            max_retries,
        })
    }

    /// The underlying pool (SPIKE/test access).
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Paired blob handle (same backend instance as constructed with).
    pub fn blob_store(&self) -> AnyBlobStore {
        self.blobs.clone()
    }

    /// Connectivity ping (`SELECT 1`, 5s timeout) for `doctor`.
    pub async fn ping(&self) -> Result<(), StoreError> {
        match tokio::time::timeout(
            Duration::from_secs(5),
            sqlx::query_scalar::<sqlx::Postgres, i64>("SELECT 1").fetch_one(&self.pool),
        )
        .await
        {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(e.into()),
            Err(_) => Err(StoreError::Blob("postgres ping timed out".into())),
        }
    }

    /// Bounded retry for transaction bodies (deadlock/serialization
    /// failures map to the same `Busy` surface as SQLite via `is_busy`).
    async fn retry_pg<T, F, Fut>(&self, mut make: F) -> Result<T, StoreError>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T, sqlx::Error>>,
    {
        let mut attempt = 0u32;
        loop {
            match make().await {
                Ok(v) => return Ok(v),
                Err(e) => {
                    if crate::is_busy(&e) && attempt < self.max_retries {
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

    async fn alloc_seq_pool(&self, scope: &str) -> Result<i64, sqlx::Error> {
        let row = sqlx::query(
            "INSERT INTO seq_counters(scope, \"next\") VALUES($1, 1) \
             ON CONFLICT(scope) DO UPDATE SET \"next\" = seq_counters.\"next\" + 1 RETURNING \"next\"",
        )
        .bind(scope)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.get("next"))
    }
}

async fn alloc_seq_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: &str,
) -> Result<i64, sqlx::Error> {
    let row = sqlx::query(
        "INSERT INTO seq_counters(scope, \"next\") VALUES($1, 1) \
         ON CONFLICT(scope) DO UPDATE SET \"next\" = seq_counters.\"next\" + 1 RETURNING \"next\"",
    )
    .bind(scope)
    .fetch_one(&mut **tx)
    .await?;
    Ok(row.get("next"))
}

// --- Schema (v1..v5, PG dialect) ---

const PG_SCHEMA_V1: [&str; 6] = [
    "CREATE TABLE IF NOT EXISTS jobs (
        id TEXT PRIMARY KEY,
        op TEXT NOT NULL,
        state TEXT NOT NULL DEFAULT 'queued',
        spec TEXT NOT NULL DEFAULT '{}',
        idempotency_key TEXT UNIQUE,
        lease_owner TEXT,
        lease_until BIGINT,
        heartbeat_at BIGINT,
        fencing_token BIGINT NOT NULL DEFAULT 0,
        created_at BIGINT NOT NULL,
        updated_at BIGINT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_jobs_claim ON jobs(state, lease_until, created_at)",
    "CREATE TABLE IF NOT EXISTS job_events (
        id BIGSERIAL PRIMARY KEY,
        job_id TEXT NOT NULL REFERENCES jobs(id),
        seq BIGINT NOT NULL,
        kind TEXT NOT NULL,
        payload TEXT NOT NULL DEFAULT '{}',
        created_at BIGINT NOT NULL,
        UNIQUE(job_id, seq)
    )",
    "CREATE TABLE IF NOT EXISTS scheduler_lease (
        id BIGINT PRIMARY KEY CHECK (id = 1),
        owner TEXT NOT NULL,
        lease_until BIGINT NOT NULL,
        fencing_token BIGINT NOT NULL DEFAULT 0,
        updated_at BIGINT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS schedules (
        id TEXT PRIMARY KEY,
        op TEXT NOT NULL,
        spec TEXT NOT NULL DEFAULT '{}',
        every_seconds BIGINT NOT NULL CHECK (every_seconds > 0),
        next_due BIGINT NOT NULL,
        enabled BIGINT NOT NULL DEFAULT 1
    )",
    "CREATE TABLE IF NOT EXISTS dataset_items (
        job_id TEXT NOT NULL REFERENCES jobs(id),
        dataset TEXT NOT NULL,
        url_key TEXT NOT NULL,
        snapshot_id TEXT NOT NULL,
        seq BIGINT NOT NULL,
        created_at BIGINT NOT NULL,
        PRIMARY KEY (job_id, url_key)
    )",
];

const PG_SCHEMA_V2: [&str; 4] = [
    "CREATE TABLE IF NOT EXISTS snapshots (
        snapshot_id TEXT PRIMARY KEY,
        content_type TEXT,
        size_bytes BIGINT NOT NULL,
        blob_relpath TEXT NOT NULL,
        created_at BIGINT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS pages (
        job_id TEXT NOT NULL,
        url TEXT NOT NULL,
        final_url TEXT,
        status BIGINT,
        snapshot_id TEXT,
        simhash BIGINT,
        error_kind TEXT,
        fetched_at BIGINT NOT NULL,
        PRIMARY KEY (job_id, url)
    )",
    "CREATE TABLE IF NOT EXISTS frontier (
        job_id TEXT NOT NULL,
        url TEXT NOT NULL,
        depth BIGINT NOT NULL,
        state TEXT NOT NULL DEFAULT 'queued',
        attempts BIGINT NOT NULL DEFAULT 0,
        lease_owner TEXT,
        lease_until BIGINT,
        fencing_token BIGINT NOT NULL DEFAULT 0,
        next_attempt_at BIGINT NOT NULL,
        created_at BIGINT NOT NULL,
        updated_at BIGINT NOT NULL,
        PRIMARY KEY (job_id, url)
    )",
    "CREATE INDEX IF NOT EXISTS idx_frontier_claim ON frontier(job_id, state, next_attempt_at, created_at)",
];

const PG_SCHEMA_V3: [&str; 3] = [
    "CREATE TABLE IF NOT EXISTS seq_counters (scope TEXT PRIMARY KEY, \"next\" BIGINT NOT NULL)",
    "CREATE INDEX IF NOT EXISTS idx_frontier_claim2 ON frontier(job_id, state, next_attempt_at, lease_until, depth, created_at)",
    "CREATE INDEX IF NOT EXISTS idx_frontier_claim_order ON frontier(job_id, depth, created_at, url, state, next_attempt_at, lease_until)",
];

const PG_SEQ_BACKFILL: [&str; 2] = [
    "INSERT INTO seq_counters(scope, \"next\") \
     SELECT 'dataset:' || job_id, COALESCE(MAX(seq), 0) \
     FROM dataset_items GROUP BY job_id \
     ON CONFLICT(scope) DO UPDATE SET \"next\" = GREATEST(seq_counters.\"next\", EXCLUDED.\"next\")",
    "INSERT INTO seq_counters(scope, \"next\") \
     SELECT 'events:' || job_id, COALESCE(MAX(seq), 0) \
     FROM job_events GROUP BY job_id \
     ON CONFLICT(scope) DO UPDATE SET \"next\" = GREATEST(seq_counters.\"next\", EXCLUDED.\"next\")",
];

const PG_SCHEMA_V4: [&str; 13] = [
    "CREATE TABLE IF NOT EXISTS principals (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        kind TEXT NOT NULL,
        scopes_json TEXT NOT NULL DEFAULT '[]',
        budget_json TEXT NOT NULL DEFAULT '{}',
        api_key_hash TEXT,
        api_key_lookup_hash TEXT UNIQUE,
        revoked BIGINT NOT NULL DEFAULT 0,
        created_at BIGINT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS monitors (
        id TEXT PRIMARY KEY,
        targets_json TEXT NOT NULL DEFAULT '[]',
        threshold BIGINT NOT NULL DEFAULT 3,
        webhook_id TEXT,
        enabled BIGINT NOT NULL DEFAULT 1,
        created_at BIGINT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS diffs (
        id TEXT PRIMARY KEY,
        monitor_id TEXT NOT NULL REFERENCES monitors(id),
        url TEXT NOT NULL,
        snapshot_before TEXT NOT NULL,
        snapshot_after TEXT NOT NULL,
        simhash_distance BIGINT NOT NULL,
        created_at BIGINT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_diffs_monitor ON diffs(monitor_id, created_at)",
    "CREATE TABLE IF NOT EXISTS webhooks (
        id TEXT PRIMARY KEY,
        url TEXT NOT NULL,
        events_json TEXT NOT NULL DEFAULT '[]',
        secret_hash TEXT NOT NULL,
        enabled BIGINT NOT NULL DEFAULT 1,
        created_at BIGINT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS audit_log (
        id BIGSERIAL PRIMARY KEY,
        principal_id TEXT NOT NULL,
        action TEXT NOT NULL,
        target TEXT NOT NULL DEFAULT '',
        decision TEXT NOT NULL,
        detail_json TEXT NOT NULL DEFAULT '{}',
        created_at BIGINT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_audit_principal ON audit_log(principal_id, created_at)",
    "CREATE TABLE IF NOT EXISTS usage_daily (
        principal_id TEXT NOT NULL,
        day TEXT NOT NULL,
        pages BIGINT NOT NULL DEFAULT 0,
        requests BIGINT NOT NULL DEFAULT 0,
        PRIMARY KEY (principal_id, day)
    )",
    "CREATE TABLE IF NOT EXISTS datasets (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        created_at BIGINT NOT NULL,
        updated_at BIGINT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS dataset_versions (
        id TEXT PRIMARY KEY,
        dataset_id TEXT NOT NULL REFERENCES datasets(id),
        version_seq BIGINT NOT NULL,
        job_id TEXT,
        recipe_hash TEXT,
        pipeline_version TEXT,
        options_hash TEXT,
        coverage_json TEXT NOT NULL DEFAULT '{}',
        created_at BIGINT NOT NULL,
        UNIQUE(dataset_id, version_seq)
    )",
    "CREATE INDEX IF NOT EXISTS idx_schedules_due ON schedules(enabled, next_due)",
    "CREATE INDEX IF NOT EXISTS idx_jobs_state_created ON jobs(state, created_at)",
    "CREATE INDEX IF NOT EXISTS idx_audit_created ON audit_log(created_at)",
];

const PG_SCHEMA_V5: [&str; 4] = [
    "CREATE TABLE IF NOT EXISTS deliveries (
        id TEXT PRIMARY KEY,
        webhook_id TEXT NOT NULL REFERENCES webhooks(id),
        event TEXT NOT NULL,
        payload_json TEXT NOT NULL,
        attempts BIGINT NOT NULL DEFAULT 0,
        last_status BIGINT NOT NULL DEFAULT 0,
        created_at BIGINT NOT NULL,
        delivered_at BIGINT
    )",
    "CREATE INDEX IF NOT EXISTS idx_deliveries_webhook ON deliveries(webhook_id, created_at)",
    "CREATE TABLE IF NOT EXISTS recipes (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        schema_json TEXT NOT NULL,
        created_at BIGINT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_deliveries_created ON deliveries(created_at)",
];

const PG_SCHEMA_V7: [&str; 9] = [
    "CREATE TABLE IF NOT EXISTS sessions (
        id TEXT PRIMARY KEY,
        principal_id TEXT NOT NULL,
        state TEXT NOT NULL DEFAULT 'active',
        engine TEXT NOT NULL DEFAULT 'chromium',
        profile_id TEXT,
        budget_json TEXT NOT NULL DEFAULT '{}',
        idle_ttl_s BIGINT NOT NULL DEFAULT 600,
        hard_ttl_s BIGINT NOT NULL DEFAULT 7200,
        created_at BIGINT NOT NULL,
        last_active_at BIGINT NOT NULL,
        closed_at BIGINT,
        pages_used BIGINT NOT NULL DEFAULT 0,
        actions_run BIGINT NOT NULL DEFAULT 0,
        current_url TEXT
    )",
    "CREATE INDEX IF NOT EXISTS idx_sessions_principal ON sessions(principal_id, state, created_at)",
    "CREATE TABLE IF NOT EXISTS session_grants (
        session_id TEXT NOT NULL REFERENCES sessions(id),
        principal_id TEXT NOT NULL,
        scope TEXT NOT NULL,
        constraint_json TEXT NOT NULL DEFAULT '{}',
        issued_at BIGINT NOT NULL,
        expires_at BIGINT NOT NULL DEFAULT 0,
        revoked_at BIGINT,
        PRIMARY KEY (session_id, scope)
    )",
    "CREATE INDEX IF NOT EXISTS idx_session_grants_principal ON session_grants(principal_id, scope)",
    "CREATE TABLE IF NOT EXISTS action_log (
        session_id TEXT NOT NULL REFERENCES sessions(id),
        seq BIGINT NOT NULL,
        action TEXT NOT NULL,
        payload_json TEXT NOT NULL DEFAULT '{}',
        args_hash TEXT NOT NULL,
        result_json TEXT NOT NULL DEFAULT '{}',
        grant_scopes_json TEXT NOT NULL DEFAULT '[]',
        actor_principal_id TEXT NOT NULL,
        created_at BIGINT NOT NULL,
        PRIMARY KEY (session_id, seq)
    )",
    "CREATE INDEX IF NOT EXISTS idx_action_log_session ON action_log(session_id, seq)",
    "CREATE INDEX IF NOT EXISTS idx_snapshots_session ON snapshots(session_id)",
    "CREATE INDEX IF NOT EXISTS idx_snapshots_principal ON snapshots(principal_id)",
    "CREATE INDEX IF NOT EXISTS idx_snapshots_created ON snapshots(created_at DESC)",
];

const PG_SCHEMA_V8: [&str; 6] = [
    "CREATE TABLE IF NOT EXISTS vault_meta (
        id BIGINT PRIMARY KEY CHECK (id = 1),
        header_json TEXT NOT NULL,
        updated_at BIGINT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS vault_secrets (
        alias TEXT NOT NULL,
        key_name TEXT NOT NULL,
        owner_principal_id TEXT NOT NULL,
        origins_json TEXT NOT NULL DEFAULT '[]',
        sealed BYTEA NOT NULL,
        fingerprint TEXT NOT NULL,
        created_at BIGINT NOT NULL,
        updated_at BIGINT NOT NULL,
        PRIMARY KEY (alias, key_name)
    )",
    "CREATE INDEX IF NOT EXISTS idx_vault_secrets_owner ON vault_secrets(owner_principal_id)",
    "CREATE TABLE IF NOT EXISTS profiles (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        owner_principal_id TEXT NOT NULL,
        credentialed BIGINT NOT NULL DEFAULT 0,
        experimental_indexeddb BIGINT NOT NULL DEFAULT 0,
        sealed_state BYTEA,
        snapshot_version BIGINT NOT NULL DEFAULT 0,
        created_at BIGINT NOT NULL,
        updated_at BIGINT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS profile_principals (
        profile_id TEXT NOT NULL REFERENCES profiles(id),
        principal_id TEXT NOT NULL,
        PRIMARY KEY (profile_id, principal_id)
    )",
    "CREATE INDEX IF NOT EXISTS idx_profile_principals_principal ON profile_principals(principal_id)",
];

const PG_SCHEMA_V9: [&str; 2] = [
    "CREATE TABLE IF NOT EXISTS recipe_versions (
        id TEXT NOT NULL,
        version BIGINT NOT NULL,
        recipe_hash TEXT NOT NULL,
        artefact_json TEXT NOT NULL,
        provenance_json TEXT NOT NULL DEFAULT '{}',
        created_at BIGINT NOT NULL,
        PRIMARY KEY (id, version)
    )",
    "CREATE INDEX IF NOT EXISTS idx_recipe_versions_id ON recipe_versions(id, version)",
];

/// v10 (Phase 3 Batch 4): `llm_usage` ledger + LLM counters.
const PG_SCHEMA_V10: [&str; 5] = [
    "CREATE TABLE IF NOT EXISTS usage_daily (
        principal_id TEXT NOT NULL,
        day TEXT NOT NULL,
        pages BIGINT NOT NULL DEFAULT 0,
        requests BIGINT NOT NULL DEFAULT 0,
        PRIMARY KEY (principal_id, day)
    )",
    "CREATE TABLE IF NOT EXISTS llm_usage (
        id BIGSERIAL PRIMARY KEY,
        principal_id TEXT NOT NULL,
        op TEXT NOT NULL,
        provider TEXT NOT NULL,
        model TEXT NOT NULL,
        prompt_tokens BIGINT,
        completion_tokens BIGINT,
        total_tokens BIGINT,
        reported BIGINT NOT NULL DEFAULT 0,
        estimated_tokens BIGINT NOT NULL DEFAULT 0,
        created_at BIGINT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_llm_usage_principal_day ON llm_usage(principal_id, created_at)",
    "ALTER TABLE usage_daily ADD COLUMN IF NOT EXISTS llm_calls BIGINT NOT NULL DEFAULT 0",
    "ALTER TABLE usage_daily ADD COLUMN IF NOT EXISTS llm_tokens BIGINT NOT NULL DEFAULT 0",
];

/// v11 (Phase 4 Batch 0, P4R-1): sync-scrape origins (see lib.rs).
const PG_SCHEMA_V11: [&str; 3] = [
    "CREATE TABLE IF NOT EXISTS snapshot_origins (
        snapshot_id TEXT NOT NULL,
        principal_id TEXT NOT NULL,
        url TEXT NOT NULL,
        created_at BIGINT NOT NULL,
        PRIMARY KEY (principal_id, snapshot_id, url)
    )",
    "CREATE INDEX IF NOT EXISTS idx_snapshot_origins_snapshot ON snapshot_origins(snapshot_id, created_at)",
    "CREATE INDEX IF NOT EXISTS idx_snapshot_origins_principal ON snapshot_origins(principal_id, created_at)",
];

const PG_V7_ALTERS: [&str; 2] = [
    "ALTER TABLE snapshots ADD COLUMN IF NOT EXISTS session_id TEXT",
    "ALTER TABLE snapshots ADD COLUMN IF NOT EXISTS principal_id TEXT",
];

const PG_V5_ALTERS: [&str; 6] = [
    "ALTER TABLE dataset_items ADD COLUMN IF NOT EXISTS payload TEXT",
    "ALTER TABLE monitors ADD COLUMN IF NOT EXISTS check_interval_secs BIGINT NOT NULL DEFAULT 3600",
    "ALTER TABLE monitors ADD COLUMN IF NOT EXISTS last_checked_at BIGINT",
    "ALTER TABLE monitors ADD COLUMN IF NOT EXISTS last_error TEXT",
    "ALTER TABLE webhooks ADD COLUMN IF NOT EXISTS secret TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE webhooks ADD COLUMN IF NOT EXISTS allow_private BIGINT NOT NULL DEFAULT 0",
];

fn pg_session_row(r: &PgRow) -> SessionRecord {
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

fn pg_grant_row(r: &PgRow) -> SessionGrantRecord {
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

fn pg_action_log_row(r: &PgRow) -> ActionLogRecord {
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

// --- Row mappers (mirror the SQLite shapes) ---

fn pg_job_row(r: &PgRow) -> JobRecord {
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

fn pg_schedule_row(r: &PgRow) -> ScheduleRecord {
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

fn pg_monitor_row(r: &PgRow) -> MonitorRecord {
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

fn pg_webhook_row(r: &PgRow) -> WebhookRecord {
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

fn pg_dataset_row(r: &PgRow) -> DatasetRecord {
    DatasetRecord {
        id: r.get("id"),
        name: r.get("name"),
        item_count: r.get("item_count"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

fn pg_principal_row(r: &PgRow) -> PrincipalRecord {
    let scopes: Vec<String> =
        serde_json::from_str(&r.get::<String, _>("scopes_json")).unwrap_or_default();
    let budget: BudgetRecord =
        serde_json::from_str(&r.get::<String, _>("budget_json")).unwrap_or_default();
    PrincipalRecord {
        id: r.get("id"),
        name: r.get("name"),
        kind: r.get("kind"),
        scopes,
        budget,
        api_key_hash: r.get("api_key_hash"),
        api_key_lookup_hash: r.get("api_key_lookup_hash"),
        revoked: r.get::<i64, _>("revoked") != 0,
        created_at: r.get("created_at"),
    }
}

const PG_JOB_BY_ID_SQL: &str = "SELECT j.id, j.op, j.state, j.spec, j.submitted_by, j.dataset, \
        j.created_at, j.updated_at, \
        (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'done') AS pages, \
        (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'queued') AS queued, \
        (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'failed') AS errors \
     FROM jobs j WHERE j.id = $1";
const PG_JOB_LIST_SQL: &str = "SELECT j.id, j.op, j.state, j.spec, j.submitted_by, j.dataset, \
        j.created_at, j.updated_at, \
        (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'done') AS pages, \
        (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'queued') AS queued, \
        (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'failed') AS errors \
     FROM jobs j WHERE ($1::TEXT IS NULL OR j.state = $1::TEXT) ORDER BY j.created_at DESC, j.id DESC LIMIT $2";
const PG_JOB_KEYSET_SQL: &str = "SELECT j.id, j.op, j.state, j.spec, j.submitted_by, j.dataset, \
        j.created_at, j.updated_at, \
        (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'done') AS pages, \
        (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'queued') AS queued, \
        (SELECT COUNT(*) FROM frontier f WHERE f.job_id = j.id AND f.state = 'failed') AS errors \
     FROM jobs j WHERE ($1::TEXT IS NULL OR j.state = $1::TEXT) AND ($2::TEXT IS NULL OR j.op = $2::TEXT) AND ($3::BIGINT IS NULL OR (j.created_at < $3::BIGINT OR (j.created_at = $3::BIGINT AND j.id < $4::TEXT))) ORDER BY j.created_at DESC, j.id DESC LIMIT $5";

impl PgStore {
    async fn init_schema_inner(&self) -> Result<(), StoreError> {
        let pool = &self.pool;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS schema_migrations (\
                 version BIGINT PRIMARY KEY, applied_at BIGINT NOT NULL)",
        )
        .execute(pool)
        .await?;
        let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM schema_migrations")
            .fetch_all(pool)
            .await?;
        let mark = |v: i64| async move {
            sqlx::query(
                "INSERT INTO schema_migrations(version, applied_at) VALUES($1, $2) \
                 ON CONFLICT(version) DO NOTHING",
            )
            .bind(v)
            .bind(crate::now_unix())
            .execute(pool)
            .await
            .map(|_| ())
        };
        if !applied.contains(&1) {
            for stmt in PG_SCHEMA_V1 {
                sqlx::query(stmt).execute(pool).await?;
            }
            mark(1).await?;
        }
        if !applied.contains(&2) {
            for stmt in PG_SCHEMA_V2 {
                sqlx::query(stmt).execute(pool).await?;
            }
            mark(2).await?;
        }
        if !applied.contains(&3) {
            for stmt in PG_SCHEMA_V3 {
                sqlx::query(stmt).execute(pool).await?;
            }
            for stmt in PG_SEQ_BACKFILL {
                sqlx::query(stmt).execute(pool).await?;
            }
            mark(3).await?;
        }
        if !applied.contains(&4) {
            let has_cron: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM information_schema.columns \
                 WHERE table_name = 'schedules' AND column_name = 'cron_expr' LIMIT 1",
            )
            .fetch_optional(pool)
            .await?;
            if has_cron.is_none() {
                // Transactional rebuild (PG DDL is transactional): no
                // half-renamed residue on failure/retry.
                let mut tx = pool.begin().await?;
                sqlx::query("DROP TABLE IF EXISTS schedules_v4")
                    .execute(&mut *tx)
                    .await?;
                sqlx::query(
                    "CREATE TABLE schedules_v4 (\
                         id TEXT PRIMARY KEY, op TEXT NOT NULL, \
                         spec TEXT NOT NULL DEFAULT '{}', \
                         cron_expr TEXT, every_seconds BIGINT, \
                         dataset TEXT, next_due BIGINT NOT NULL, \
                         enabled BIGINT NOT NULL DEFAULT 1, \
                         created_at BIGINT NOT NULL DEFAULT 0)",
                )
                .execute(&mut *tx)
                .await?;
                sqlx::query(
                    "INSERT INTO schedules_v4(id, op, spec, every_seconds, next_due, enabled) \
                     SELECT id, op, spec, every_seconds, next_due, enabled FROM schedules",
                )
                .execute(&mut *tx)
                .await?;
                sqlx::query("DROP TABLE schedules")
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("ALTER TABLE schedules_v4 RENAME TO schedules")
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
            }
            for stmt in [
                "ALTER TABLE jobs ADD COLUMN IF NOT EXISTS submitted_by TEXT",
                "ALTER TABLE jobs ADD COLUMN IF NOT EXISTS dataset TEXT",
            ] {
                sqlx::query(stmt).execute(pool).await?;
            }
            for stmt in PG_SCHEMA_V4 {
                sqlx::query(stmt).execute(pool).await?;
            }
            mark(4).await?;
        }
        if !applied.contains(&5) {
            for stmt in PG_V5_ALTERS {
                sqlx::query(stmt).execute(pool).await?;
            }
            for stmt in PG_SCHEMA_V5 {
                sqlx::query(stmt).execute(pool).await?;
            }
            mark(5).await?;
        }
        if !applied.contains(&6) {
            // v6 (Batch 7): schedule creator principal (see lib.rs).
            sqlx::query("ALTER TABLE schedules ADD COLUMN IF NOT EXISTS created_by TEXT")
                .execute(pool)
                .await?;
            mark(6).await?;
        }
        if !applied.contains(&7) {
            // v7 (Phase 3 Batch 1): sessions/grants/action_log +
            // snapshot attribution columns (R9; see lib.rs).
            for stmt in PG_V7_ALTERS {
                sqlx::query(stmt).execute(pool).await?;
            }
            for stmt in PG_SCHEMA_V7 {
                sqlx::query(stmt).execute(pool).await?;
            }
            mark(7).await?;
        }
        if !applied.contains(&8) {
            // v8 (Phase 3 Batch 2): vault header/secrets + profiles.
            for stmt in PG_SCHEMA_V8 {
                sqlx::query(stmt).execute(pool).await?;
            }
            mark(8).await?;
        }
        if !applied.contains(&9) {
            // v9 (Phase 3 Batch 3): versioned recipe artefacts.
            for stmt in PG_SCHEMA_V9 {
                sqlx::query(stmt).execute(pool).await?;
            }
            mark(9).await?;
        }
        if !applied.contains(&10) {
            // v10 (Phase 3 Batch 4): llm_usage ledger + counters.
            for stmt in PG_SCHEMA_V10 {
                sqlx::query(stmt).execute(pool).await?;
            }
            mark(10).await?;
        }
        if !applied.contains(&11) {
            // v11 (Phase 4 Batch 0, P4R-1): sync-scrape origins.
            for stmt in PG_SCHEMA_V11 {
                sqlx::query(stmt).execute(pool).await?;
            }
            mark(11).await?;
        }
        Ok(())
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
        match idempotency_key {
            Some(k) => {
                sqlx::query(
                    "INSERT INTO jobs(id, op, spec, idempotency_key, submitted_by, dataset, created_at, updated_at) \
                     VALUES($1, $2, $3, $4, $5, $6, $7, $7) \
                     ON CONFLICT DO NOTHING",
                )
                .bind(job_id)
                .bind(op)
                .bind(spec)
                .bind(k)
                .bind(submitted_by)
                .bind(dataset)
                .bind(now)
                .execute(&self.pool)
                .await?;
                let row = sqlx::query("SELECT id FROM jobs WHERE idempotency_key = $1")
                    .bind(k)
                    .fetch_one(&self.pool)
                    .await?;
                Ok(row.get("id"))
            }
            None => {
                sqlx::query(
                    "INSERT INTO jobs(id, op, spec, submitted_by, dataset, created_at, updated_at) \
                     VALUES($1, $2, $3, $4, $5, $6, $6)",
                )
                .bind(job_id)
                .bind(op)
                .bind(spec)
                .bind(submitted_by)
                .bind(dataset)
                .bind(now)
                .execute(&self.pool)
                .await?;
                Ok(job_id.to_string())
            }
        }
    }

    async fn finish_job(
        &self,
        claim: &JobClaim,
        owner: &str,
        state: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        let res = sqlx::query(
            "UPDATE jobs SET state = $1, updated_at = $2 \
             WHERE id = $3 AND state = 'running' AND lease_owner = $4 AND fencing_token = $5",
        )
        .bind(state)
        .bind(now)
        .bind(&claim.job_id)
        .bind(owner)
        .bind(claim.fencing_token)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() == 1)
    }
}

const PG_CLAIM_FRONTIER_SQL: &str = "UPDATE frontier SET state = 'fetching', lease_owner = $1, \
     lease_until = $2 + $3, fencing_token = fencing_token + 1, updated_at = $2 \
     WHERE job_id = $4 AND url = ( \
         SELECT url FROM frontier \
         WHERE job_id = $4 \
           AND ((state = 'queued' AND next_attempt_at <= $2) \
                OR (state = 'fetching' AND (lease_until IS NULL OR lease_until < $2))) \
         ORDER BY depth ASC, created_at ASC, url ASC LIMIT 1 FOR UPDATE SKIP LOCKED \
     ) \
     RETURNING url, depth, attempts, fencing_token";

#[async_trait::async_trait]
impl StateStore for PgStore {
    async fn init_schema(&self) -> Result<(), StoreError> {
        self.init_schema_inner().await
    }

    async fn enqueue_job(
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

    async fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, StoreError> {
        let row = sqlx::query(PG_JOB_BY_ID_SQL)
            .bind(job_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| pg_job_row(&r)))
    }

    async fn list_jobs(
        &self,
        limit: usize,
        state: Option<&str>,
    ) -> Result<Vec<JobRecord>, StoreError> {
        let rows = sqlx::query(PG_JOB_LIST_SQL)
            .bind(state)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(pg_job_row).collect())
    }

    async fn cancel_job(&self, job_id: &str, now: i64) -> Result<bool, StoreError> {
        let res = sqlx::query(
            "UPDATE jobs SET state = 'canceled', updated_at = $1 \
             WHERE id = $2 AND state IN ('queued', 'running')",
        )
        .bind(now)
        .bind(job_id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() == 1)
    }

    async fn claim_next_job(
        &self,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<JobClaim>, StoreError> {
        let row = sqlx::query(
            "UPDATE jobs SET state = 'running', lease_owner = $1, \
             lease_until = $2 + $3, heartbeat_at = $2, \
             fencing_token = fencing_token + 1, updated_at = $2 \
             WHERE id = ( \
                 SELECT id FROM jobs \
                 WHERE state = 'queued' \
                    OR (state = 'running' AND (lease_until IS NULL OR lease_until < $2)) \
                 ORDER BY created_at ASC LIMIT 1 FOR UPDATE SKIP LOCKED \
             ) \
             RETURNING id, fencing_token",
        )
        .bind(owner)
        .bind(now)
        .bind(lease_ttl_secs)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| JobClaim {
            job_id: r.get("id"),
            fencing_token: r.get("fencing_token"),
        }))
    }

    async fn complete_job(
        &self,
        claim: &JobClaim,
        owner: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.finish_job(claim, owner, "completed", now).await
    }

    async fn fail_job(&self, claim: &JobClaim, owner: &str, now: i64) -> Result<bool, StoreError> {
        self.finish_job(claim, owner, "failed", now).await
    }

    async fn list_jobs_keyset(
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
        let rows = sqlx::query(PG_JOB_KEYSET_SQL)
            .bind(state)
            .bind(op)
            .bind(after_at)
            .bind(after_id)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(pg_job_row).collect())
    }

    async fn list_job_events(
        &self,
        job_id: &str,
        after_seq: i64,
        limit: usize,
    ) -> Result<Vec<JobEventRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT seq, kind, payload, created_at FROM job_events \
             WHERE job_id = $1 AND seq > $2 ORDER BY seq ASC LIMIT $3",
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

    async fn record_event(
        &self,
        job_id: &str,
        kind: &str,
        payload: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        let seq = self.alloc_seq_pool(&format!("events:{job_id}")).await?;
        sqlx::query(
            "INSERT INTO job_events(job_id, seq, kind, payload, created_at) \
             VALUES($1, $2, $3, $4, $5)",
        )
        .bind(job_id)
        .bind(seq)
        .bind(kind)
        .bind(payload)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn create_schedule(
        &self,
        id: &str,
        op: &str,
        spec: &str,
        every_seconds: i64,
        next_due: i64,
    ) -> Result<(), StoreError> {
        // Mirrors SQLite INSERT OR REPLACE (whole-row replace).
        sqlx::query(
            "INSERT INTO schedules(id, op, spec, every_seconds, next_due, enabled) \
             VALUES($1, $2, $3, $4, $5, 1) \
             ON CONFLICT(id) DO UPDATE SET op = EXCLUDED.op, spec = EXCLUDED.spec, \
                 cron_expr = NULL, every_seconds = EXCLUDED.every_seconds, \
                 dataset = NULL, next_due = EXCLUDED.next_due, \
                 enabled = EXCLUDED.enabled, created_at = 0, created_by = NULL",
        )
        .bind(id)
        .bind(op)
        .bind(spec)
        .bind(every_seconds)
        .bind(next_due)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn acquire_scheduler_lease(
        &self,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<i64>, StoreError> {
        let row = sqlx::query(
            "INSERT INTO scheduler_lease(id, owner, lease_until, fencing_token, updated_at) \
             VALUES(1, $1, $2 + $3, 1, $2) \
             ON CONFLICT(id) DO UPDATE SET \
                 owner = EXCLUDED.owner, \
                 lease_until = EXCLUDED.lease_until, \
                 fencing_token = scheduler_lease.fencing_token + 1, \
                 updated_at = EXCLUDED.updated_at \
             WHERE scheduler_lease.lease_until < $2 OR scheduler_lease.owner = $1 \
             RETURNING fencing_token",
        )
        .bind(owner)
        .bind(now)
        .bind(lease_ttl_secs)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| r.get("fencing_token")))
    }

    async fn fire_due_schedules(
        &self,
        owner: &str,
        fencing_token: i64,
        max_per_schedule: usize,
        now: i64,
    ) -> Result<usize, StoreError> {
        let lease = sqlx::query(
            "SELECT fencing_token, lease_until FROM scheduler_lease WHERE id = 1 AND owner = $1",
        )
        .bind(owner)
        .fetch_optional(&self.pool)
        .await?;
        let held = lease
            .as_ref()
            .map(|r| {
                r.get::<i64, _>("fencing_token") == fencing_token
                    && r.get::<i64, _>("lease_until") >= now
            })
            .unwrap_or(false);
        if !held {
            return Err(StoreError::LeaseLost);
        }
        let rows = sqlx::query(
            "SELECT id, op, spec, every_seconds, next_due FROM schedules \
             WHERE enabled = 1 AND every_seconds IS NOT NULL AND next_due <= $1 ORDER BY next_due ASC",
        )
        .bind(now)
        .fetch_all(&self.pool)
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
                    "INSERT INTO jobs(id, op, spec, idempotency_key, created_at, updated_at) \
                     VALUES($1, $2, $3, $4, $5, $5) \
                     ON CONFLICT DO NOTHING",
                )
                .bind(&job_id)
                .bind(&op)
                .bind(&spec)
                .bind(&key)
                .bind(now)
                .execute(&self.pool)
                .await?;
                inserted += res.rows_affected() as usize;
                due += every;
                fired += 1;
            }
            sqlx::query("UPDATE schedules SET next_due = $1 WHERE id = $2")
                .bind(due)
                .bind(&sid)
                .execute(&self.pool)
                .await?;
        }
        Ok(inserted)
    }

    async fn create_schedule_full(&self, rec: &ScheduleRecord) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO schedules(id, op, spec, cron_expr, every_seconds, dataset, next_due, enabled, created_at, created_by) \
             VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
             ON CONFLICT(id) DO UPDATE SET op = EXCLUDED.op, spec = EXCLUDED.spec, \
                 cron_expr = EXCLUDED.cron_expr, every_seconds = EXCLUDED.every_seconds, \
                 dataset = EXCLUDED.dataset, next_due = EXCLUDED.next_due, \
                 enabled = EXCLUDED.enabled, created_at = EXCLUDED.created_at, \
                 created_by = EXCLUDED.created_by",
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
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_schedule(&self, id: &str) -> Result<Option<ScheduleRecord>, StoreError> {
        let row = sqlx::query("SELECT * FROM schedules WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| pg_schedule_row(&r)))
    }

    async fn list_schedules(&self) -> Result<Vec<ScheduleRecord>, StoreError> {
        let rows = sqlx::query("SELECT * FROM schedules ORDER BY next_due ASC, id ASC")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(pg_schedule_row).collect())
    }

    async fn list_due_schedules(&self, now: i64) -> Result<Vec<ScheduleRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM schedules WHERE enabled = 1 AND next_due <= $1 \
             ORDER BY next_due ASC, id ASC",
        )
        .bind(now)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_schedule_row).collect())
    }

    async fn update_schedule_next_due(&self, id: &str, next_due: i64) -> Result<bool, StoreError> {
        let res = sqlx::query("UPDATE schedules SET next_due = $1 WHERE id = $2")
            .bind(next_due)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() == 1)
    }

    async fn delete_schedule(&self, id: &str) -> Result<bool, StoreError> {
        let res = sqlx::query("DELETE FROM schedules WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() == 1)
    }

    async fn create_monitor(&self, rec: &MonitorRecord) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO monitors(id, targets_json, threshold, webhook_id, enabled, check_interval_secs, last_checked_at, last_error, created_at) \
             VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9) \
             ON CONFLICT(id) DO UPDATE SET targets_json = EXCLUDED.targets_json, \
                 threshold = EXCLUDED.threshold, webhook_id = EXCLUDED.webhook_id, \
                 enabled = EXCLUDED.enabled, check_interval_secs = EXCLUDED.check_interval_secs, \
                 last_checked_at = EXCLUDED.last_checked_at, last_error = EXCLUDED.last_error, \
                 created_at = EXCLUDED.created_at",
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
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_monitors(&self) -> Result<Vec<MonitorRecord>, StoreError> {
        let rows = sqlx::query("SELECT * FROM monitors ORDER BY created_at ASC, id ASC")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(pg_monitor_row).collect())
    }

    async fn get_monitor(&self, id: &str) -> Result<Option<MonitorRecord>, StoreError> {
        let row = sqlx::query("SELECT * FROM monitors WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| pg_monitor_row(&r)))
    }

    async fn update_monitor_checked(
        &self,
        id: &str,
        checked_at: i64,
        last_error: Option<&str>,
    ) -> Result<bool, StoreError> {
        let res =
            sqlx::query("UPDATE monitors SET last_checked_at = $1, last_error = $2 WHERE id = $3")
                .bind(checked_at)
                .bind(last_error)
                .bind(id)
                .execute(&self.pool)
                .await?;
        Ok(res.rows_affected() == 1)
    }

    async fn append_diff(&self, rec: &DiffRecord) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO diffs(id, monitor_id, url, snapshot_before, snapshot_after, simhash_distance, created_at) \
             VALUES($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(&rec.id)
        .bind(&rec.monitor_id)
        .bind(&rec.url)
        .bind(&rec.snapshot_before)
        .bind(&rec.snapshot_after)
        .bind(rec.simhash_distance as i64)
        .bind(rec.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_diffs(
        &self,
        monitor_id: &str,
        limit: usize,
    ) -> Result<Vec<DiffRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM diffs WHERE monitor_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2",
        )
        .bind(monitor_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_diff_row).collect())
    }

    async fn list_diffs_page(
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
             WHERE monitor_id = $1 \
               AND ($2::BIGINT IS NULL OR (created_at, id) < ($2::BIGINT, $3::TEXT)) \
             ORDER BY created_at DESC, id DESC LIMIT $4",
        )
        .bind(monitor_id)
        .bind(a_created)
        .bind(a_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_diff_row).collect())
    }

    async fn create_webhook(&self, rec: &WebhookRecord) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO webhooks(id, url, events_json, secret_hash, secret, allow_private, enabled, created_at) \
             VALUES($1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT(id) DO UPDATE SET url = EXCLUDED.url, \
                 events_json = EXCLUDED.events_json, secret_hash = EXCLUDED.secret_hash, \
                 secret = EXCLUDED.secret, allow_private = EXCLUDED.allow_private, \
                 enabled = EXCLUDED.enabled, created_at = EXCLUDED.created_at",
        )
        .bind(&rec.id)
        .bind(&rec.url)
        .bind(serde_json::to_string(&rec.events).unwrap_or_else(|_| "[]".into()))
        .bind(&rec.secret_hash)
        .bind(&rec.secret)
        .bind(i64::from(rec.allow_private))
        .bind(i64::from(rec.enabled))
        .bind(rec.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_webhooks(&self) -> Result<Vec<WebhookRecord>, StoreError> {
        let rows = sqlx::query("SELECT * FROM webhooks ORDER BY created_at ASC, id ASC")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(pg_webhook_row).collect())
    }

    async fn delete_webhook(&self, id: &str) -> Result<bool, StoreError> {
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM deliveries WHERE webhook_id = $1")
                .bind(id)
                .fetch_one(&self.pool)
                .await?;
        let res = if count > 0 {
            sqlx::query("UPDATE webhooks SET enabled = 0 WHERE id = $1")
                .bind(id)
                .execute(&self.pool)
                .await?
        } else {
            sqlx::query("DELETE FROM webhooks WHERE id = $1")
                .bind(id)
                .execute(&self.pool)
                .await?
        };
        Ok(res.rows_affected() == 1)
    }

    async fn create_dataset(&self, id: &str, name: &str, now: i64) -> Result<String, StoreError> {
        sqlx::query(
            "INSERT INTO datasets(id, name, created_at, updated_at) VALUES($1, $2, $3, $3) \
             ON CONFLICT(name) DO NOTHING",
        )
        .bind(id)
        .bind(name)
        .bind(now)
        .execute(&self.pool)
        .await?;
        let row = sqlx::query("SELECT id FROM datasets WHERE name = $1")
            .bind(name)
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get("id"))
    }

    async fn get_dataset_by_id(&self, id: &str) -> Result<Option<DatasetRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT d.id, d.name, d.created_at, d.updated_at, \
                    (SELECT COUNT(*) FROM dataset_items i WHERE i.dataset = d.name) AS item_count \
             FROM datasets d WHERE d.id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| pg_dataset_row(&r)))
    }

    async fn get_dataset_by_name(&self, name: &str) -> Result<Option<DatasetRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT d.id, d.name, d.created_at, d.updated_at, \
                    (SELECT COUNT(*) FROM dataset_items i WHERE i.dataset = d.name) AS item_count \
             FROM datasets d WHERE d.name = $1",
        )
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| pg_dataset_row(&r)))
    }

    async fn list_datasets(&self) -> Result<Vec<DatasetRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT d.id, d.name, d.created_at, d.updated_at, \
                    (SELECT COUNT(*) FROM dataset_items i WHERE i.dataset = d.name) AS item_count \
             FROM datasets d ORDER BY d.name ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_dataset_row).collect())
    }

    async fn create_dataset_version(
        &self,
        rec: &DatasetVersionRecord,
    ) -> Result<DatasetVersionRecord, StoreError> {
        let seq_row = sqlx::query(
            "INSERT INTO dataset_versions(id, dataset_id, version_seq, job_id, recipe_hash, pipeline_version, options_hash, coverage_json, created_at) \
             VALUES($1, $2, (SELECT COALESCE(MAX(version_seq), 0) + 1 FROM dataset_versions WHERE dataset_id = $2), $3, $4, $5, $6, $7, $8) \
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
        .fetch_one(&self.pool)
        .await?;
        Ok(DatasetVersionRecord {
            version_seq: seq_row.get("version_seq"),
            ..rec.clone()
        })
    }

    async fn list_dataset_versions(
        &self,
        dataset_id: &str,
    ) -> Result<Vec<DatasetVersionRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM dataset_versions WHERE dataset_id = $1 ORDER BY version_seq ASC",
        )
        .bind(dataset_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_version_row).collect())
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
        let seq = self.alloc_seq_pool(&format!("dataset:{job_id}")).await?;
        let res = sqlx::query(
            "INSERT INTO dataset_items(job_id, dataset, url_key, snapshot_id, seq, payload, created_at) \
             VALUES($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT(job_id, url_key) DO NOTHING",
        )
        .bind(job_id)
        .bind(dataset)
        .bind(url_key)
        .bind(snapshot_id)
        .bind(seq)
        .bind(payload)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() == 1)
    }

    async fn dataset_item_count(&self, dataset: &str) -> Result<i64, StoreError> {
        let row = sqlx::query("SELECT COUNT(*) AS n FROM dataset_items WHERE dataset = $1")
            .bind(dataset)
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get("n"))
    }

    async fn list_dataset_items_page(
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
             WHERE dataset = $1 \
               AND ($2::BIGINT IS NULL OR (created_at, seq, url_key) > ($2::BIGINT, $3::BIGINT, $4::TEXT)) \
             ORDER BY created_at ASC, seq ASC, url_key ASC LIMIT $5",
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

    async fn list_dataset_items_page_scoped(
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
             WHERE di.dataset = $1 AND j.submitted_by = $6 \
               AND ($2::BIGINT IS NULL OR (di.created_at, di.seq, di.url_key) > ($2::BIGINT, $3::BIGINT, $4::TEXT)) \
             ORDER BY di.created_at ASC, di.seq ASC, di.url_key ASC LIMIT $5",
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

    async fn latest_page_by_url(&self, url: &str) -> Result<Option<PageBaseline>, StoreError> {
        let row = sqlx::query(
            "SELECT snapshot_id, simhash, final_url, status FROM pages \
             WHERE url = $1 AND snapshot_id IS NOT NULL \
             ORDER BY fetched_at DESC LIMIT 1",
        )
        .bind(url)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| PageBaseline {
            snapshot_id: r.get("snapshot_id"),
            simhash: r.get::<Option<i64>, _>("simhash").unwrap_or(0) as u64,
            final_url: r.get("final_url"),
            status: r.get("status"),
        }))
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
        sqlx::query(
            "INSERT INTO pages(job_id, url, final_url, status, snapshot_id, simhash, fetched_at) \
             VALUES($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT(job_id, url) DO UPDATE SET final_url = EXCLUDED.final_url, \
                 status = EXCLUDED.status, snapshot_id = EXCLUDED.snapshot_id, \
                 simhash = EXCLUDED.simhash, error_kind = NULL, fetched_at = EXCLUDED.fetched_at",
        )
        .bind(job_id)
        .bind(url)
        .bind(final_url)
        .bind(status)
        .bind(snapshot_id)
        .bind(simhash as i64)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn create_delivery(&self, rec: &DeliveryRecord) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO deliveries(id, webhook_id, event, payload_json, attempts, last_status, created_at, delivered_at) \
             VALUES($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(&rec.id)
        .bind(&rec.webhook_id)
        .bind(&rec.event)
        .bind(&rec.payload_json)
        .bind(rec.attempts)
        .bind(rec.last_status)
        .bind(rec.created_at)
        .bind(rec.delivered_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn update_delivery(
        &self,
        id: &str,
        attempts: i64,
        last_status: i64,
        delivered_at: Option<i64>,
    ) -> Result<bool, StoreError> {
        let res = sqlx::query(
            "UPDATE deliveries SET attempts = $1, last_status = $2, delivered_at = $3 WHERE id = $4",
        )
        .bind(attempts)
        .bind(last_status)
        .bind(delivered_at)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() == 1)
    }

    async fn list_deliveries(
        &self,
        webhook_id: &str,
        limit: usize,
    ) -> Result<Vec<DeliveryRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, webhook_id, event, payload_json, attempts, last_status, created_at, delivered_at \
             FROM deliveries WHERE webhook_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2",
        )
        .bind(webhook_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_delivery_row).collect())
    }

    async fn delete_old_deliveries(&self, before: i64) -> Result<u64, StoreError> {
        let res = sqlx::query("DELETE FROM deliveries WHERE created_at < $1")
            .bind(before)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected())
    }

    async fn create_recipe(&self, rec: &RecipeRecord) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO recipes(id, name, schema_json, created_at) VALUES($1, $2, $3, $4) \
             ON CONFLICT(id) DO UPDATE SET name = EXCLUDED.name, \
                 schema_json = EXCLUDED.schema_json, created_at = EXCLUDED.created_at",
        )
        .bind(&rec.id)
        .bind(&rec.name)
        .bind(&rec.schema_json)
        .bind(rec.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_recipe(&self, id: &str) -> Result<Option<RecipeRecord>, StoreError> {
        let row =
            sqlx::query("SELECT id, name, schema_json, created_at FROM recipes WHERE id = $1")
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

    async fn create_recipe_version(&self, rec: &RecipeVersionRecord) -> Result<(), StoreError> {
        validate_recipe_artefact_json(rec)?;
        sqlx::query(
            "INSERT INTO recipe_versions(id, version, recipe_hash, artefact_json, provenance_json, created_at) VALUES($1, $2, $3, $4, $5, $6) \
             ON CONFLICT(id, version) DO UPDATE SET recipe_hash = EXCLUDED.recipe_hash, \
                 artefact_json = EXCLUDED.artefact_json, provenance_json = EXCLUDED.provenance_json, \
                 created_at = EXCLUDED.created_at",
        )
        .bind(&rec.id)
        .bind(rec.version)
        .bind(&rec.recipe_hash)
        .bind(&rec.artefact_json)
        .bind(&rec.provenance_json)
        .bind(rec.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_recipe_version(
        &self,
        id: &str,
        version: i64,
    ) -> Result<Option<RecipeVersionRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT id, version, recipe_hash, artefact_json, provenance_json, created_at FROM recipe_versions WHERE id = $1 AND version = $2",
        )
        .bind(id)
        .bind(version)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| pg_recipe_version_row(&r)))
    }

    async fn latest_recipe_version(
        &self,
        id: &str,
    ) -> Result<Option<RecipeVersionRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT id, version, recipe_hash, artefact_json, provenance_json, created_at FROM recipe_versions WHERE id = $1 ORDER BY version DESC LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| pg_recipe_version_row(&r)))
    }

    async fn list_recipe_versions(&self) -> Result<Vec<RecipeVersionRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, version, recipe_hash, artefact_json, provenance_json, created_at FROM recipe_versions ORDER BY id, version",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_recipe_version_row).collect())
    }

    async fn page_url_by_snapshot(&self, snapshot_id: &str) -> Result<Option<String>, StoreError> {
        let row = sqlx::query_scalar(
            "SELECT url FROM pages WHERE snapshot_id = $1 ORDER BY fetched_at DESC LIMIT 1",
        )
        .bind(snapshot_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    async fn snapshot_url_scoped(
        &self,
        caller: Option<&str>,
        snapshot_id: &str,
    ) -> Result<Option<String>, StoreError> {
        if let Some(pid) = caller {
            let row = sqlx::query_scalar(
                "SELECT url FROM snapshot_origins WHERE snapshot_id = $1 AND principal_id = $2 \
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
                "SELECT url FROM snapshot_origins WHERE snapshot_id = $1 \
                 ORDER BY created_at DESC, url DESC LIMIT 1",
            )
            .bind(snapshot_id)
            .fetch_optional(&self.pool)
            .await?;
            return Ok(row);
        }
        Ok(None)
    }

    async fn list_recent_snapshots(&self, limit: usize) -> Result<Vec<SnapshotRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT snapshot_id, content_type, size_bytes, blob_relpath, created_at, \
             session_id, principal_id FROM snapshots ORDER BY created_at DESC, snapshot_id DESC LIMIT $1",
        )
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_snapshot_row).collect())
    }

    async fn list_recent_snapshots_scoped(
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
                           WHERE p.snapshot_id = s.snapshot_id AND j.submitted_by = $1) \
                OR EXISTS (SELECT 1 FROM dataset_items i JOIN jobs j ON j.id = i.job_id \
                           WHERE i.snapshot_id = s.snapshot_id AND j.submitted_by = $1) \
                OR EXISTS (SELECT 1 FROM snapshot_origins o \
                           WHERE o.snapshot_id = s.snapshot_id AND o.principal_id = $1) \
                OR s.principal_id = $1 \
             ORDER BY s.created_at DESC, s.snapshot_id DESC LIMIT $2",
        )
        .bind(pid)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_snapshot_row).collect())
    }

    async fn snapshot_visible_to(
        &self,
        caller: Option<&str>,
        snapshot_id: &str,
    ) -> Result<bool, StoreError> {
        let row = match caller {
            None => {
                sqlx::query("SELECT EXISTS(SELECT 1 FROM snapshots WHERE snapshot_id = $1) AS v")
                    .bind(snapshot_id)
                    .fetch_one(&self.pool)
                    .await?
            }
            Some(pid) => {
                sqlx::query(
                    "SELECT (EXISTS (SELECT 1 FROM pages p JOIN jobs j ON j.id = p.job_id \
                                     WHERE p.snapshot_id = $1 AND j.submitted_by = $2) \
                     OR EXISTS (SELECT 1 FROM dataset_items i JOIN jobs j ON j.id = i.job_id \
                                WHERE i.snapshot_id = $1 AND j.submitted_by = $2) \
                     OR EXISTS (SELECT 1 FROM snapshot_origins o \
                                WHERE o.snapshot_id = $1 AND o.principal_id = $2) \
                     OR EXISTS (SELECT 1 FROM snapshots s \
                                WHERE s.snapshot_id = $1 AND s.principal_id = $2)) AS v",
                )
                .bind(snapshot_id)
                .bind(pid)
                .fetch_one(&self.pool)
                .await?
            }
        };
        Ok(row.get::<bool, _>("v"))
    }

    async fn get_snapshot(&self, snapshot_id: &str) -> Result<Option<SnapshotRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT snapshot_id, content_type, size_bytes, blob_relpath, created_at, \
             session_id, principal_id FROM snapshots WHERE snapshot_id = $1",
        )
        .bind(snapshot_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| pg_snapshot_row(&r)))
    }

    async fn put_blob(&self, bytes: &[u8], _now: i64) -> Result<String, StoreError> {
        self.blobs.put(None, bytes).await
    }

    async fn put_snapshot(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        // Blob bytes land first (paired blob backend); the row insert
        // follows — crash between leaves an orphan blob, never a
        // dangling row (data-model §4 ordering, as on SQLite).
        let snapshot_id = self.blobs.put(content_type, bytes).await?;
        let relpath = blob_relpath(&snapshot_id)?;
        sqlx::query(
            "INSERT INTO snapshots(snapshot_id, content_type, size_bytes, blob_relpath, created_at) \
             VALUES($1, $2, $3, $4, $5) \
             ON CONFLICT(snapshot_id) DO NOTHING",
        )
        .bind(&snapshot_id)
        .bind(content_type)
        .bind(bytes.len() as i64)
        .bind(&relpath)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(snapshot_id)
    }

    async fn put_snapshot_with_origin(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        principal_id: Option<&str>,
        url: Option<&str>,
        now: i64,
    ) -> Result<String, StoreError> {
        let snapshot_id = self.put_snapshot(bytes, content_type, now).await?;
        if let (Some(pid), Some(url)) = (principal_id, url) {
            sqlx::query(
                "INSERT INTO snapshot_origins(snapshot_id, principal_id, url, created_at) \
                 VALUES($1, $2, $3, $4) \
                 ON CONFLICT(principal_id, snapshot_id, url) DO NOTHING",
            )
            .bind(&snapshot_id)
            .bind(pid)
            .bind(url)
            .bind(now)
            .execute(&self.pool)
            .await?;
        }
        Ok(snapshot_id)
    }

    async fn get_snapshot_body(&self, snapshot_id: &str) -> Result<Option<Vec<u8>>, StoreError> {
        self.blobs.get(snapshot_id).await
    }

    async fn enqueue_frontier(
        &self,
        job_id: &str,
        urls: &[String],
        depth: i64,
        now: i64,
    ) -> Result<usize, StoreError> {
        let mut inserted = 0usize;
        for url in urls {
            let res = sqlx::query(
                "INSERT INTO frontier(job_id, url, depth, state, attempts, next_attempt_at, created_at, updated_at) \
                 VALUES($1, $2, $3, 'queued', 0, $4, $4, $4) \
                 ON CONFLICT(job_id, url) DO NOTHING",
            )
            .bind(job_id)
            .bind(url)
            .bind(depth)
            .bind(now)
            .execute(&self.pool)
            .await?;
            inserted += res.rows_affected() as usize;
        }
        Ok(inserted)
    }

    async fn claim_frontier(
        &self,
        job_id: &str,
        owner: &str,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Option<FrontierClaim>, StoreError> {
        let row = sqlx::query(PG_CLAIM_FRONTIER_SQL)
            .bind(owner)
            .bind(now)
            .bind(lease_ttl_secs)
            .bind(job_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| FrontierClaim {
            job_id: job_id.to_string(),
            url: r.get("url"),
            depth: r.get("depth"),
            attempts: r.get("attempts"),
            fencing_token: r.get("fencing_token"),
        }))
    }

    async fn claim_frontier_batch(
        &self,
        job_id: &str,
        owner: &str,
        n: usize,
        lease_ttl_secs: i64,
        now: i64,
    ) -> Result<Vec<FrontierClaim>, StoreError> {
        self.retry_pg(|| async {
            let mut tx = self.pool.begin().await?;
            let mut claims = Vec::new();
            for _ in 0..n {
                let row = sqlx::query(PG_CLAIM_FRONTIER_SQL)
                    .bind(owner)
                    .bind(now)
                    .bind(lease_ttl_secs)
                    .bind(job_id)
                    .fetch_optional(&mut *tx)
                    .await?;
                match row {
                    Some(r) => claims.push(FrontierClaim {
                        job_id: job_id.to_string(),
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
        })
        .await
    }

    async fn release_frontier(
        &self,
        claim: &FrontierClaim,
        owner: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        let res = sqlx::query(
            "UPDATE frontier SET state = 'queued', lease_owner = NULL, \
             lease_until = NULL, updated_at = $1 \
             WHERE job_id = $2 AND url = $3 AND state = 'fetching' \
               AND lease_owner = $4 AND fencing_token = $5",
        )
        .bind(now)
        .bind(&claim.job_id)
        .bind(&claim.url)
        .bind(owner)
        .bind(claim.fencing_token)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() == 1)
    }

    async fn complete_frontier(
        &self,
        claim: &FrontierClaim,
        owner: &str,
        outcome: &FrontierOutcome,
        now: i64,
    ) -> Result<bool, StoreError> {
        let (job_id, url, token) = (&claim.job_id, &claim.url, claim.fencing_token);
        let touched = sqlx::query(
            "UPDATE frontier SET updated_at = $1 \
             WHERE job_id = $2 AND url = $3 AND state = 'fetching' \
               AND lease_owner = $4 AND fencing_token = $5",
        )
        .bind(now)
        .bind(job_id)
        .bind(url)
        .bind(owner)
        .bind(token)
        .execute(&self.pool)
        .await?;
        if touched.rows_affected() == 0 {
            return Ok(false);
        }
        let affected = match outcome {
            FrontierOutcome::Success {
                status,
                final_url,
                snapshot_id,
                simhash,
            } => {
                sqlx::query(
                    "INSERT INTO pages(job_id, url, final_url, status, snapshot_id, simhash, error_kind, fetched_at) \
                     VALUES($1, $2, $3, $4, $5, $6, NULL, $7) \
                     ON CONFLICT(job_id, url) DO UPDATE SET \
                         final_url = EXCLUDED.final_url, status = EXCLUDED.status, \
                         snapshot_id = EXCLUDED.snapshot_id, simhash = EXCLUDED.simhash, \
                         error_kind = NULL, fetched_at = EXCLUDED.fetched_at",
                )
                .bind(job_id)
                .bind(url)
                .bind(final_url)
                .bind(status)
                .bind(snapshot_id)
                .bind(*simhash as i64)
                .bind(now)
                .execute(&self.pool)
                .await?;
                sqlx::query(
                    "UPDATE frontier SET state = 'done', lease_owner = NULL, \
                     lease_until = NULL, updated_at = $5 \
                     WHERE job_id = $1 AND url = $2 AND state = 'fetching' \
                       AND lease_owner = $3 AND fencing_token = $4",
                )
                .bind(job_id)
                .bind(url)
                .bind(owner)
                .bind(token)
                .bind(now)
                .execute(&self.pool)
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
                     VALUES($1, $2, $2, $3, NULL, NULL, $4, $5) \
                     ON CONFLICT(job_id, url) DO UPDATE SET \
                         final_url = EXCLUDED.final_url, status = EXCLUDED.status, \
                         snapshot_id = EXCLUDED.snapshot_id, simhash = EXCLUDED.simhash, \
                         error_kind = EXCLUDED.error_kind, fetched_at = EXCLUDED.fetched_at",
                )
                .bind(job_id)
                .bind(url)
                .bind(status)
                .bind(error_kind)
                .bind(now)
                .execute(&self.pool)
                .await?;
                let attempts_new = claim.attempts + 1;
                if *retryable && attempts_new < 3 {
                    let backoff = 10i64 << (attempts_new - 1).min(3);
                    sqlx::query(
                        "UPDATE frontier SET state = 'queued', attempts = $5, \
                         next_attempt_at = $6, lease_owner = NULL, lease_until = NULL, \
                         updated_at = $7 \
                         WHERE job_id = $1 AND url = $2 AND state = 'fetching' \
                           AND lease_owner = $3 AND fencing_token = $4",
                    )
                    .bind(job_id)
                    .bind(url)
                    .bind(owner)
                    .bind(token)
                    .bind(attempts_new)
                    .bind(now + backoff)
                    .bind(now)
                    .execute(&self.pool)
                    .await?
                    .rows_affected()
                } else {
                    sqlx::query(
                        "UPDATE frontier SET state = 'failed', attempts = $5, \
                         lease_owner = NULL, lease_until = NULL, updated_at = $6 \
                         WHERE job_id = $1 AND url = $2 AND state = 'fetching' \
                           AND lease_owner = $3 AND fencing_token = $4",
                    )
                    .bind(job_id)
                    .bind(url)
                    .bind(owner)
                    .bind(token)
                    .bind(attempts_new)
                    .bind(now)
                    .execute(&self.pool)
                    .await?
                    .rows_affected()
                }
            }
        };
        Ok(affected == 1)
    }

    async fn complete_page(
        &self,
        input: &CompletePage<'_>,
    ) -> Result<CompletePageResult, StoreError> {
        // Blob bytes must already exist (put_blob before this call).
        let snapshot_relpath = match &input.snapshot {
            Some(snap) => Some(blob_relpath(snap.snapshot_id)?),
            None => None,
        };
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
        self.retry_pg(|| async {
            let mut tx = self.pool.begin().await?;
            let (job_id, url, token) = (&claim.job_id, &claim.url, claim.fencing_token);
            let touched = sqlx::query(
                "UPDATE frontier SET updated_at = $1 \
                 WHERE job_id = $2 AND url = $3 AND state = 'fetching' \
                   AND lease_owner = $4 AND fencing_token = $5",
            )
            .bind(now)
            .bind(job_id)
            .bind(url)
            .bind(&owner)
            .bind(token)
            .execute(&mut *tx)
            .await?;
            if touched.rows_affected() == 0 {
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
                         VALUES($1, $2, $3, $4, $5, $6, NULL, $7) \
                         ON CONFLICT(job_id, url) DO UPDATE SET \
                             final_url = EXCLUDED.final_url, status = EXCLUDED.status, \
                             snapshot_id = EXCLUDED.snapshot_id, simhash = EXCLUDED.simhash, \
                             error_kind = NULL, fetched_at = EXCLUDED.fetched_at",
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
                         lease_until = NULL, updated_at = $5 \
                         WHERE job_id = $1 AND url = $2 AND state = 'fetching' \
                           AND lease_owner = $3 AND fencing_token = $4",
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
                         VALUES($1, $2, $2, $3, NULL, NULL, $4, $5) \
                         ON CONFLICT(job_id, url) DO UPDATE SET \
                             final_url = EXCLUDED.final_url, status = EXCLUDED.status, \
                             snapshot_id = EXCLUDED.snapshot_id, simhash = EXCLUDED.simhash, \
                             error_kind = EXCLUDED.error_kind, fetched_at = EXCLUDED.fetched_at",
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
                            "UPDATE frontier SET state = 'queued', attempts = $5, \
                             next_attempt_at = $6, lease_owner = NULL, lease_until = NULL, \
                             updated_at = $7 \
                             WHERE job_id = $1 AND url = $2 AND state = 'fetching' \
                               AND lease_owner = $3 AND fencing_token = $4",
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
                            "UPDATE frontier SET state = 'failed', attempts = $5, \
                             lease_owner = NULL, lease_until = NULL, updated_at = $6 \
                             WHERE job_id = $1 AND url = $2 AND state = 'fetching' \
                               AND lease_owner = $3 AND fencing_token = $4",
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
            if let (Some((snap_id, content_type, size)), Some(relpath)) =
                (&snapshot, &snapshot_relpath)
            {
                if matches!(outcome, FrontierOutcome::Success { .. }) {
                    sqlx::query(
                        "INSERT INTO snapshots(snapshot_id, content_type, size_bytes, blob_relpath, created_at) \
                         VALUES($1, $2, $3, $4, $5) \
                         ON CONFLICT(snapshot_id) DO NOTHING",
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
            let mut dataset_appended = false;
            if let (Some(dataset_name), FrontierOutcome::Success { snapshot_id, .. }) =
                (&dataset, &outcome)
            {
                let scope = format!("dataset:{job_id}");
                let seq = alloc_seq_tx(&mut tx, &scope).await?;
                let res = sqlx::query(
                    "INSERT INTO dataset_items(job_id, dataset, url_key, snapshot_id, seq, payload, created_at) \
                     VALUES($1, $2, $3, $4, $5, $6, $7) \
                     ON CONFLICT(job_id, url_key) DO NOTHING",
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
            let mut links_enqueued = 0usize;
            if matches!(outcome, FrontierOutcome::Success { .. }) {
                for link_url in &links {
                    let res = sqlx::query(
                        "INSERT INTO frontier(job_id, url, depth, state, attempts, next_attempt_at, created_at, updated_at) \
                         VALUES($1, $2, $3, 'queued', 0, $4, $4, $4) \
                         ON CONFLICT(job_id, url) DO NOTHING",
                    )
                    .bind(job_id)
                    .bind(link_url)
                    .bind(link_depth)
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
                    links_enqueued += res.rows_affected() as usize;
                }
            }
            if let Some((event_kind, event_payload)) = &event {
                let scope = format!("events:{job_id}");
                let seq = alloc_seq_tx(&mut tx, &scope).await?;
                sqlx::query(
                    "INSERT INTO job_events(job_id, seq, kind, payload, created_at) \
                     VALUES($1, $2, $3, $4, $5)",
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
        })
        .await
    }

    async fn frontier_counts(&self, job_id: &str) -> Result<FrontierCounts, StoreError> {
        let rows = sqlx::query(
            "SELECT state, COUNT(*) AS n FROM frontier WHERE job_id = $1 GROUP BY state",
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

    async fn append_dataset_item(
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

    async fn record_events_batch(
        &self,
        job_id: &str,
        events: &[(String, String)],
        now: i64,
    ) -> Result<usize, StoreError> {
        if events.is_empty() {
            return Ok(0);
        }
        self.retry_pg(|| async {
            let mut tx = self.pool.begin().await?;
            let mut inserted = 0usize;
            for (kind, payload) in events {
                let seq = alloc_seq_tx(&mut tx, &format!("events:{job_id}")).await?;
                sqlx::query(
                    "INSERT INTO job_events(job_id, seq, kind, payload, created_at) \
                     VALUES($1, $2, $3, $4, $5)",
                )
                .bind(job_id)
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
        })
        .await
    }

    async fn sorted_page_urls(&self, job_id: &str) -> Result<Vec<String>, StoreError> {
        let rows = sqlx::query("SELECT url FROM pages WHERE job_id = $1 ORDER BY url ASC")
            .bind(job_id)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(|r| r.get::<String, _>("url")).collect())
    }

    async fn sorted_dataset_urls(
        &self,
        job_id: &str,
        dataset: &str,
    ) -> Result<Vec<String>, StoreError> {
        let rows = sqlx::query(
            "SELECT url_key FROM dataset_items \
             WHERE job_id = $1 AND dataset = $2 ORDER BY url_key ASC",
        )
        .bind(job_id)
        .bind(dataset)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(|r| r.get::<String, _>("url_key")).collect())
    }

    async fn page_failure_counts(&self, job_id: &str) -> Result<Vec<(String, i64)>, StoreError> {
        let rows = sqlx::query(
            "SELECT error_kind, COUNT(*) AS n FROM pages \
             WHERE job_id = $1 AND error_kind IS NOT NULL \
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

    async fn health(&self) -> Result<StoreHealth, StoreError> {
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT blob_relpath FROM snapshots ORDER BY snapshot_id")
                .fetch_all(&self.pool)
                .await?;
        let mut missing_blobs = 0u64;
        for relpath in &rows {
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

    async fn purge_urls(&self, urls: &[String]) -> Result<PurgeOutcome, StoreError> {
        if urls.is_empty() {
            return Ok(PurgeOutcome::default());
        }
        self.retry_pg(|| async {
            let mut tx = self.pool.begin().await?;
            let mut outcome = PurgeOutcome::default();
            let mut candidates: Vec<String> = Vec::new();
            for url in urls {
                let page_ids: Vec<String> = sqlx::query_scalar(
                    "SELECT DISTINCT snapshot_id FROM pages WHERE url = $1 AND snapshot_id IS NOT NULL",
                )
                .bind(url)
                .fetch_all(&mut *tx)
                .await?;
                let item_ids: Vec<String> = sqlx::query_scalar(
                    "SELECT DISTINCT snapshot_id FROM dataset_items WHERE url_key = $1",
                )
                .bind(url)
                .fetch_all(&mut *tx)
                .await?;
                for id in page_ids.into_iter().chain(item_ids) {
                    if !candidates.contains(&id) {
                        candidates.push(id);
                    }
                }
                let r1 = sqlx::query("DELETE FROM pages WHERE url = $1")
                    .bind(url)
                    .execute(&mut *tx)
                    .await?;
                outcome.pages += r1.rows_affected();
                let r2 = sqlx::query("DELETE FROM dataset_items WHERE url_key = $1")
                    .bind(url)
                    .execute(&mut *tx)
                    .await?;
                outcome.dataset_items += r2.rows_affected();
                let r3 = sqlx::query("DELETE FROM frontier WHERE url = $1")
                    .bind(url)
                    .execute(&mut *tx)
                    .await?;
                outcome.frontier += r3.rows_affected();
            }
            for snap in candidates {
                let page_refs: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM pages WHERE snapshot_id = $1")
                        .bind(&snap)
                        .fetch_one(&mut *tx)
                        .await?;
                let item_refs: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM dataset_items WHERE snapshot_id = $1",
                )
                .bind(&snap)
                .fetch_one(&mut *tx)
                .await?;
                if page_refs + item_refs == 0 {
                    let r = sqlx::query("DELETE FROM snapshots WHERE snapshot_id = $1")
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
        })
        .await
    }

    async fn list_snapshot_relpaths(&self) -> Result<Vec<String>, StoreError> {
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT blob_relpath FROM snapshots ORDER BY snapshot_id")
                .fetch_all(&self.pool)
                .await?;
        Ok(rows)
    }
}

fn pg_diff_row(r: &PgRow) -> DiffRecord {
    DiffRecord {
        id: r.get("id"),
        monitor_id: r.get("monitor_id"),
        url: r.get("url"),
        snapshot_before: r.get("snapshot_before"),
        snapshot_after: r.get("snapshot_after"),
        simhash_distance: r.get::<i64, _>("simhash_distance") as u32,
        created_at: r.get("created_at"),
    }
}

fn pg_version_row(r: &PgRow) -> DatasetVersionRecord {
    DatasetVersionRecord {
        id: r.get("id"),
        dataset_id: r.get("dataset_id"),
        version_seq: r.get("version_seq"),
        job_id: r.get("job_id"),
        recipe_hash: r.get("recipe_hash"),
        pipeline_version: r.get("pipeline_version"),
        options_hash: r.get("options_hash"),
        coverage_json: r.get("coverage_json"),
        created_at: r.get("created_at"),
    }
}

fn pg_recipe_version_row(r: &PgRow) -> RecipeVersionRecord {
    RecipeVersionRecord {
        id: r.get("id"),
        version: r.get("version"),
        recipe_hash: r.get("recipe_hash"),
        artefact_json: r.get("artefact_json"),
        provenance_json: r.get("provenance_json"),
        created_at: r.get("created_at"),
    }
}

fn pg_delivery_row(r: &PgRow) -> DeliveryRecord {
    DeliveryRecord {
        id: r.get("id"),
        webhook_id: r.get("webhook_id"),
        event: r.get("event"),
        payload_json: r.get("payload_json"),
        attempts: r.get("attempts"),
        last_status: r.get("last_status"),
        created_at: r.get("created_at"),
        delivered_at: r.get("delivered_at"),
    }
}

fn pg_snapshot_row(r: &PgRow) -> SnapshotRecord {
    SnapshotRecord {
        snapshot_id: r.get("snapshot_id"),
        content_type: r.get("content_type"),
        size_bytes: r.get("size_bytes"),
        blob_relpath: r.get("blob_relpath"),
        created_at: r.get("created_at"),
        session_id: r.try_get("session_id").ok().flatten(),
        principal_id: r.try_get("principal_id").ok().flatten(),
    }
}

#[async_trait::async_trait]
impl crate::SessionStore for PgStore {
    async fn create_session(&self, rec: &SessionRecord) -> Result<(), StoreError> {
        let budget_json = serde_json::to_string(&rec.budget).unwrap_or_else(|_| "{}".into());
        sqlx::query(
            "INSERT INTO sessions(id, principal_id, state, engine, profile_id, \
             budget_json, idle_ttl_s, hard_ttl_s, created_at, last_active_at, \
             pages_used, actions_run, current_url) \
             VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
        )
        .bind(&rec.id)
        .bind(&rec.principal_id)
        .bind(&rec.state)
        .bind(&rec.engine)
        .bind(&rec.profile_id)
        .bind(&budget_json)
        .bind(rec.idle_ttl_s)
        .bind(rec.hard_ttl_s)
        .bind(rec.created_at)
        .bind(rec.last_active_at)
        .bind(rec.pages_used)
        .bind(rec.actions_run)
        .bind(&rec.current_url)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_session_scoped(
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
                     FROM sessions WHERE id = $1 AND principal_id = $2",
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
                     FROM sessions WHERE id = $1",
                )
                .bind(session_id)
                .fetch_optional(&self.pool)
                .await?
            }
        };
        Ok(row.map(|r| pg_session_row(&r)))
    }

    async fn list_live_sessions(
        &self,
        principal_id: &str,
    ) -> Result<Vec<SessionRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, principal_id, state, engine, profile_id, budget_json, \
             idle_ttl_s, hard_ttl_s, created_at, last_active_at, closed_at, \
             pages_used, actions_run, current_url \
             FROM sessions WHERE principal_id = $1 AND state NOT IN ('closed','failed') \
             ORDER BY created_at ASC",
        )
        .bind(principal_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_session_row).collect())
    }

    async fn set_session_state(
        &self,
        session_id: &str,
        state: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        let closed_at: Option<i64> = if state == "closed" || state == "failed" {
            Some(now)
        } else {
            None
        };
        let res = sqlx::query(
            "UPDATE sessions SET state = $1, closed_at = COALESCE($2, closed_at) \
             WHERE id = $3 AND state <> 'closed'",
        )
        .bind(state)
        .bind(closed_at)
        .bind(session_id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    async fn touch_session(
        &self,
        session_id: &str,
        now: i64,
        pages_delta: i64,
        actions_delta: i64,
        current_url: Option<&str>,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "UPDATE sessions SET last_active_at = $1, \
             pages_used = pages_used + $2, actions_run = actions_run + $3, \
             current_url = COALESCE($4, current_url) WHERE id = $5",
        )
        .bind(now)
        .bind(pages_delta)
        .bind(actions_delta)
        .bind(current_url)
        .bind(session_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn issue_session_grant(&self, rec: &SessionGrantRecord) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO session_grants(session_id, principal_id, scope, \
             constraint_json, issued_at, expires_at, revoked_at) \
             VALUES($1, $2, $3, $4, $5, $6, NULL) \
             ON CONFLICT(session_id, scope) DO UPDATE SET \
             principal_id = EXCLUDED.principal_id, \
             constraint_json = EXCLUDED.constraint_json, \
             issued_at = EXCLUDED.issued_at, expires_at = EXCLUDED.expires_at, \
             revoked_at = NULL",
        )
        .bind(&rec.session_id)
        .bind(&rec.principal_id)
        .bind(&rec.scope)
        .bind(&rec.constraint_json)
        .bind(rec.issued_at)
        .bind(rec.expires_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_session_grants(
        &self,
        session_id: &str,
        now: i64,
    ) -> Result<Vec<SessionGrantRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT session_id, principal_id, scope, constraint_json, issued_at, \
             expires_at, revoked_at FROM session_grants \
             WHERE session_id = $1 AND revoked_at IS NULL \
             AND (expires_at = 0 OR expires_at > $2)",
        )
        .bind(session_id)
        .bind(now)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_grant_row).collect())
    }

    async fn revoke_session_grant(
        &self,
        session_id: &str,
        scope: Option<&str>,
        now: i64,
    ) -> Result<u64, StoreError> {
        let res = match scope {
            Some(s) => {
                sqlx::query(
                    "UPDATE session_grants SET revoked_at = $1 \
                     WHERE session_id = $2 AND scope = $3 AND revoked_at IS NULL",
                )
                .bind(now)
                .bind(session_id)
                .bind(s)
                .execute(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "UPDATE session_grants SET revoked_at = $1 \
                     WHERE session_id = $2 AND revoked_at IS NULL",
                )
                .bind(now)
                .bind(session_id)
                .execute(&self.pool)
                .await?
            }
        };
        Ok(res.rows_affected())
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
        let scopes_json = serde_json::to_string(grant_scopes_used).unwrap_or_else(|_| "[]".into());
        let mut tx = self.pool.begin().await?;
        let next: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM action_log WHERE session_id = $1 FOR UPDATE",
        )
        .bind(session_id)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO action_log(session_id, seq, action, payload_json, \
             args_hash, result_json, grant_scopes_json, actor_principal_id, created_at) \
             VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(session_id)
        .bind(next)
        .bind(action)
        .bind(payload_json)
        .bind(args_hash)
        .bind(result_json)
        .bind(&scopes_json)
        .bind(actor_principal_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(next)
    }

    async fn list_action_log(&self, session_id: &str) -> Result<Vec<ActionLogRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT session_id, seq, action, payload_json, args_hash, result_json, \
             grant_scopes_json, actor_principal_id, created_at \
             FROM action_log WHERE session_id = $1 ORDER BY seq ASC",
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_action_log_row).collect())
    }

    async fn put_snapshot_attributed(
        &self,
        bytes: &[u8],
        content_type: Option<&str>,
        session_id: &str,
        principal_id: &str,
        now: i64,
    ) -> Result<String, StoreError> {
        let snapshot_id = self.blobs.put(None, bytes).await?;
        let relpath = blob_relpath(&snapshot_id)?;
        sqlx::query(
            "INSERT INTO snapshots(snapshot_id, content_type, size_bytes, blob_relpath, \
             created_at, session_id, principal_id) \
             VALUES($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT(snapshot_id) DO NOTHING",
        )
        .bind(&snapshot_id)
        .bind(content_type)
        .bind(bytes.len() as i64)
        .bind(&relpath)
        .bind(now)
        .bind(session_id)
        .bind(principal_id)
        .execute(&self.pool)
        .await?;
        Ok(snapshot_id)
    }
}

#[async_trait::async_trait]
impl crate::AuthStore for PgStore {
    async fn create_principal(&self, rec: &PrincipalRecord) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO principals(id, name, kind, scopes_json, budget_json, \
             api_key_hash, api_key_lookup_hash, revoked, created_at) \
             VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9)",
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
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_principal(&self, id: &str) -> Result<Option<PrincipalRecord>, StoreError> {
        let row = sqlx::query("SELECT * FROM principals WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| pg_principal_row(&r)))
    }

    async fn get_principal_by_name(
        &self,
        name: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError> {
        let row = sqlx::query("SELECT * FROM principals WHERE name = $1")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| pg_principal_row(&r)))
    }

    async fn list_principals(&self) -> Result<Vec<PrincipalRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM principals WHERE revoked = 0 ORDER BY created_at ASC, id ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_principal_row).collect())
    }

    async fn find_principal_by_key_lookup(
        &self,
        lookup_hash: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError> {
        let row = sqlx::query("SELECT * FROM principals WHERE api_key_lookup_hash = $1")
            .bind(lookup_hash)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| pg_principal_row(&r)))
    }

    async fn revoke_principal(&self, id: &str, _now: i64) -> Result<bool, StoreError> {
        let res = sqlx::query("UPDATE principals SET revoked = 1 WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() == 1)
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
        let row = sqlx::query(
            "INSERT INTO audit_log(principal_id, action, target, decision, detail_json, created_at) \
             VALUES($1, $2, $3, $4, $5, $6) RETURNING id",
        )
        .bind(principal_id)
        .bind(action)
        .bind(target)
        .bind(decision)
        .bind(detail_json)
        .bind(now)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.get("id"))
    }

    async fn list_audit(&self, limit: usize) -> Result<Vec<AuditRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, principal_id, action, target, decision, detail_json, created_at \
             FROM audit_log ORDER BY id DESC LIMIT $1",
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

    async fn increment_usage(
        &self,
        principal_id: &str,
        day: &str,
        pages: i64,
        requests: i64,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO usage_daily(principal_id, day, pages, requests) VALUES($1, $2, $3, $4) \
             ON CONFLICT(principal_id, day) DO UPDATE SET \
               pages = usage_daily.pages + EXCLUDED.pages, \
               requests = usage_daily.requests + EXCLUDED.requests",
        )
        .bind(principal_id)
        .bind(day)
        .bind(pages)
        .bind(requests)
        .execute(&self.pool)
        .await?;
        Ok(())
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
        let res = sqlx::query(
            "INSERT INTO usage_daily(principal_id, day, pages, requests) \
             SELECT $1, $2, $3, $4 \
             WHERE ($5::BIGINT IS NULL OR $3 <= $5) AND ($6::BIGINT IS NULL OR $4 <= $6) \
             ON CONFLICT (principal_id, day) DO UPDATE SET \
               pages = usage_daily.pages + EXCLUDED.pages, \
               requests = usage_daily.requests + EXCLUDED.requests \
             WHERE ($5::BIGINT IS NULL OR usage_daily.pages + EXCLUDED.pages <= $5) \
               AND ($6::BIGINT IS NULL OR usage_daily.requests + EXCLUDED.requests <= $6)",
        )
        .bind(principal_id)
        .bind(day)
        .bind(pages)
        .bind(requests)
        .bind(max_pages)
        .bind(max_requests)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    async fn get_usage(&self, principal_id: &str, day: &str) -> Result<UsageRecord, StoreError> {
        let row = sqlx::query(
            "SELECT principal_id, day, pages, requests, llm_calls, llm_tokens FROM usage_daily \
             WHERE principal_id = $1 AND day = $2",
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

    async fn try_reserve_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls: i64,
        tokens: i64,
        max_calls: Option<i64>,
        max_tokens: Option<i64>,
    ) -> Result<bool, StoreError> {
        let res = sqlx::query(
            "INSERT INTO usage_daily(principal_id, day, pages, requests, llm_calls, llm_tokens) \
             SELECT $1, $2, 0, 0, $3, $4 \
             WHERE ($5::BIGINT IS NULL OR $3 <= $5) AND ($6::BIGINT IS NULL OR $4 <= $6) \
             ON CONFLICT (principal_id, day) DO UPDATE SET \
               llm_calls = usage_daily.llm_calls + EXCLUDED.llm_calls, \
               llm_tokens = usage_daily.llm_tokens + EXCLUDED.llm_tokens \
             WHERE ($5::BIGINT IS NULL OR usage_daily.llm_calls + EXCLUDED.llm_calls <= $5) \
               AND ($6::BIGINT IS NULL OR usage_daily.llm_tokens + EXCLUDED.llm_tokens <= $6)",
        )
        .bind(principal_id)
        .bind(day)
        .bind(calls)
        .bind(tokens)
        .bind(max_calls)
        .bind(max_tokens)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    async fn adjust_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls_delta: i64,
        tokens_delta: i64,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO usage_daily(principal_id, day, pages, requests, llm_calls, llm_tokens) VALUES($1, $2, 0, 0, $3, $4) \
             ON CONFLICT(principal_id, day) DO UPDATE SET \
               llm_calls = usage_daily.llm_calls + EXCLUDED.llm_calls, \
               llm_tokens = usage_daily.llm_tokens + EXCLUDED.llm_tokens",
        )
        .bind(principal_id)
        .bind(day)
        .bind(calls_delta)
        .bind(tokens_delta)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn record_llm_usage(&self, rec: &LlmUsageRecordRow) -> Result<i64, StoreError> {
        let row: (i64,) = sqlx::query_as(
            "INSERT INTO llm_usage(principal_id, op, provider, model, prompt_tokens, \
             completion_tokens, total_tokens, reported, estimated_tokens, created_at) \
             VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING id",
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
        .fetch_one(&self.pool)
        .await?;
        Ok(row.0)
    }

    async fn list_llm_usage(
        &self,
        principal_id: &str,
        limit: usize,
    ) -> Result<Vec<LlmUsageRecordRow>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, principal_id, op, provider, model, prompt_tokens, \
             completion_tokens, total_tokens, reported, estimated_tokens, created_at \
             FROM llm_usage WHERE principal_id = $1 ORDER BY id DESC LIMIT $2",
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
}

#[async_trait::async_trait]
impl BlobStore for PgStore {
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

fn pg_vault_secret_row(r: &PgRow) -> VaultSecretRecord {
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

fn pg_profile_row(r: &PgRow) -> ProfileRecord {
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

#[async_trait::async_trait]
impl crate::VaultStore for PgStore {
    async fn get_vault_header(&self) -> Result<Option<String>, StoreError> {
        let row = sqlx::query("SELECT header_json FROM vault_meta WHERE id = 1")
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| r.get::<String, _>("header_json")))
    }

    async fn put_vault_header(&self, header_json: &str, now: i64) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO vault_meta(id, header_json, updated_at) VALUES(1, $1, $2) \
             ON CONFLICT(id) DO UPDATE SET header_json = EXCLUDED.header_json, \
             updated_at = EXCLUDED.updated_at",
        )
        .bind(header_json)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn put_vault_secret(&self, rec: &VaultSecretRecord) -> Result<(), StoreError> {
        let origins_json = serde_json::to_string(&rec.origins).unwrap_or_else(|_| "[]".into());
        sqlx::query(
            "INSERT INTO vault_secrets(alias, key_name, owner_principal_id, \
             origins_json, sealed, fingerprint, created_at, updated_at) \
             VALUES($1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT(alias, key_name) DO UPDATE SET \
             owner_principal_id = EXCLUDED.owner_principal_id, \
             origins_json = EXCLUDED.origins_json, \
             sealed = EXCLUDED.sealed, fingerprint = EXCLUDED.fingerprint, \
             updated_at = EXCLUDED.updated_at",
        )
        .bind(&rec.alias)
        .bind(&rec.key_name)
        .bind(&rec.owner_principal_id)
        .bind(&origins_json)
        .bind(&rec.sealed)
        .bind(&rec.fingerprint)
        .bind(rec.created_at)
        .bind(rec.updated_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_vault_secret(
        &self,
        alias: &str,
        key_name: &str,
    ) -> Result<Option<VaultSecretRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT alias, key_name, owner_principal_id, origins_json, sealed, \
             fingerprint, created_at, updated_at FROM vault_secrets \
             WHERE alias = $1 AND key_name = $2",
        )
        .bind(alias)
        .bind(key_name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| pg_vault_secret_row(&r)))
    }

    async fn list_vault_secrets(&self) -> Result<Vec<VaultSecretRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT alias, key_name, owner_principal_id, origins_json, sealed, \
             fingerprint, created_at, updated_at FROM vault_secrets \
             ORDER BY alias ASC, key_name ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_vault_secret_row).collect())
    }

    async fn delete_vault_secret(&self, alias: &str, key_name: &str) -> Result<bool, StoreError> {
        let res = sqlx::query("DELETE FROM vault_secrets WHERE alias = $1 AND key_name = $2")
            .bind(alias)
            .bind(key_name)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    async fn create_profile(&self, rec: &ProfileRecord) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO profiles(id, name, owner_principal_id, credentialed, \
             experimental_indexeddb, sealed_state, snapshot_version, created_at, updated_at) \
             VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9)",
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
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_profile(&self, id_or_name: &str) -> Result<Option<ProfileRecord>, StoreError> {
        let row = sqlx::query(
            "SELECT id, name, owner_principal_id, credentialed, \
             experimental_indexeddb, sealed_state, snapshot_version, created_at, \
             updated_at FROM profiles WHERE id = $1 OR name = $1 LIMIT 1",
        )
        .bind(id_or_name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| pg_profile_row(&r)))
    }

    async fn list_profiles(&self) -> Result<Vec<ProfileRecord>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, name, owner_principal_id, credentialed, \
             experimental_indexeddb, sealed_state, snapshot_version, created_at, \
             updated_at FROM profiles ORDER BY name ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(pg_profile_row).collect())
    }

    async fn put_profile_state(
        &self,
        profile_id: &str,
        sealed_state: &[u8],
        now: i64,
    ) -> Result<i64, StoreError> {
        sqlx::query(
            "UPDATE profiles SET sealed_state = $1, \
             snapshot_version = snapshot_version + 1, updated_at = $2 \
             WHERE id = $3",
        )
        .bind(sealed_state)
        .bind(now)
        .bind(profile_id)
        .execute(&self.pool)
        .await?;
        let version: Option<i64> =
            sqlx::query_scalar("SELECT snapshot_version FROM profiles WHERE id = $1")
                .bind(profile_id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(version.unwrap_or(0))
    }

    async fn grant_profile_principal(
        &self,
        profile_id: &str,
        principal_id: &str,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO profile_principals(profile_id, principal_id) VALUES($1, $2) \
             ON CONFLICT(profile_id, principal_id) DO NOTHING",
        )
        .bind(profile_id)
        .bind(principal_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn profile_principals(&self, profile_id: &str) -> Result<Vec<String>, StoreError> {
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT principal_id FROM profile_principals WHERE profile_id = $1 \
             ORDER BY principal_id ASC",
        )
        .bind(profile_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }
}
