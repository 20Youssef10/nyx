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

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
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
    let mut total = (u64::from(max_retries) + 1) * busy_timeout_ms;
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
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Sqlx(e) => write!(f, "store error: {e}"),
            StoreError::Busy => write!(f, "storage busy: retry budget exhausted"),
            StoreError::LeaseLost => write!(f, "scheduler lease not held by caller"),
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
            let code_busy = db.code().map(|c| c == "5").unwrap_or(false);
            let msg = db.message().to_lowercase();
            code_busy || msg.contains("database is locked") || msg.contains("busy")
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

/// SQLite-backed spike store. One `Store` per process personality; several
/// processes may share one database file (WAL arbitrates).
#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
    write_lock: Arc<tokio::sync::Mutex<()>>,
    max_retries: u32,
}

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

impl Store {
    /// Open (creating if needed) the SQLite database at `path` with WAL,
    /// a 5s busy timeout, and the default bounded retry budget (5).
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
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_millis(busy_timeout_ms))
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await?;
        Ok(Store {
            pool,
            write_lock: Arc::new(tokio::sync::Mutex::new(())),
            max_retries,
        })
    }

    /// The underlying pool (SPIKE/test access: expiry manipulation, counts).
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Create the spike schema if absent. Serialised + busy-retried like
    /// every other write.
    pub async fn init_schema(&self) -> Result<(), StoreError> {
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        self.retry_busy(|| async {
            for stmt in SCHEMA {
                sqlx::query(stmt).execute(&pool).await?;
            }
            Ok::<(), sqlx::Error>(())
        })
        .await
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
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (job_id, op, spec, key) = (
            job_id.to_string(),
            op.to_string(),
            spec.to_string(),
            idempotency_key.map(str::to_string),
        );
        self.retry_busy(|| async {
            match &key {
                Some(k) => {
                    sqlx::query(
                        "INSERT OR IGNORE INTO jobs(id, op, spec, idempotency_key, created_at, updated_at) \
                         VALUES(?1, ?2, ?3, ?4, ?5, ?5)",
                    )
                    .bind(&job_id)
                    .bind(&op)
                    .bind(&spec)
                    .bind(k)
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
                        "INSERT INTO jobs(id, op, spec, created_at, updated_at) VALUES(?1, ?2, ?3, ?4, ?4)",
                    )
                    .bind(&job_id)
                    .bind(&op)
                    .bind(&spec)
                    .bind(now)
                    .execute(&pool)
                    .await?;
                    Ok::<String, sqlx::Error>(job_id.clone())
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
        let _guard = self.write_lock.lock().await;
        let pool = self.pool.clone();
        let (job_id, dataset, url_key, snapshot_id) = (
            job_id.to_string(),
            dataset.to_string(),
            url_key.to_string(),
            snapshot_id.to_string(),
        );
        let affected = self
            .retry_busy(|| async {
                let res = sqlx::query(
                    "INSERT OR IGNORE INTO dataset_items(job_id, dataset, url_key, snapshot_id, seq, created_at) \
                     VALUES(?1, ?2, ?3, ?4, \
                         (SELECT COALESCE(MAX(seq), 0) + 1 FROM dataset_items WHERE job_id = ?1), ?5)",
                )
                .bind(&job_id)
                .bind(&dataset)
                .bind(&url_key)
                .bind(&snapshot_id)
                .bind(now)
                .execute(&pool)
                .await?;
                Ok::<u64, sqlx::Error>(res.rows_affected())
            })
            .await?;
        Ok(affected == 1)
    }

    /// Number of dataset items appended for a job.
    pub async fn dataset_count(&self, job_id: &str) -> Result<i64, StoreError> {
        let row = sqlx::query("SELECT COUNT(*) AS n FROM dataset_items WHERE job_id = ?1")
            .bind(job_id)
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get("n"))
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
        self.retry_busy(|| async {
            sqlx::query(
                "INSERT INTO job_events(job_id, seq, kind, payload, created_at) \
                 VALUES(?1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM job_events WHERE job_id = ?1), ?2, ?3, ?4)",
            )
            .bind(&job_id)
            .bind(&kind)
            .bind(&payload)
            .bind(now)
            .execute(&pool)
            .await?;
            Ok::<(), sqlx::Error>(())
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
                     WHERE enabled = 1 AND next_due <= ?1 ORDER BY next_due ASC",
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
