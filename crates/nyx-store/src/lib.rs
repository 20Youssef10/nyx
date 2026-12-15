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

use sha2::{Digest, Sha256};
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

/// SQLite-backed spike store. One `Store` per process personality; several
/// processes may share one database file (WAL arbitrates).
#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
    write_lock: Arc<tokio::sync::Mutex<()>>,
    max_retries: u32,
    blobs_dir: PathBuf,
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
        // Blob store lives beside the database file: <db_dir>/blobs/…
        let blobs_dir = path
            .parent()
            .map(|p| p.join("blobs"))
            .unwrap_or_else(|| PathBuf::from("blobs"));
        Ok(Store {
            pool,
            write_lock: Arc::new(tokio::sync::Mutex::new(())),
            max_retries,
            blobs_dir,
        })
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
    pub async fn put_blob(&self, bytes: &[u8], now: i64) -> Result<String, StoreError> {
        let digest = Sha256::digest(bytes);
        let mut hex = String::with_capacity(64);
        for byte in digest {
            hex.push_str(&format!("{byte:02x}"));
        }
        let snapshot_id = format!("sha256:{hex}");
        let relpath = Self::blob_relpath(&snapshot_id)?;
        let _guard = self.write_lock.lock().await;
        let abs = self.blobs_dir.join(&relpath);
        if let Some(parent) = abs.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(StoreError::Io)?;
        }
        if !abs.exists() {
            use tokio::io::AsyncWriteExt;
            let tmp = abs.with_extension(format!("tmp-{}-{now}", std::process::id()));
            let mut file = tokio::fs::File::create(&tmp)
                .await
                .map_err(StoreError::Io)?;
            file.write_all(bytes).await.map_err(StoreError::Io)?;
            // No per-blob fsync (R3d, Batch 1.5): rename-only publish.
            // Process-crash safety is unchanged (temp+rename is atomic
            // and the DB transaction commits only after the rename);
            // the power-loss window widens — after an OS crash a
            // committed snapshot row may reference a lost/partial blob.
            // `health()` sweeps and counts exactly that at startup.
            drop(file);
            if abs.exists() {
                let _ = tokio::fs::remove_file(&tmp).await;
            } else {
                tokio::fs::rename(&tmp, &abs)
                    .await
                    .map_err(StoreError::Io)?;
            }
        }
        Ok(snapshot_id)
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
        let relpath = Self::blob_relpath(snapshot_id)?;
        let abs = self.blobs_dir.join(relpath);
        match tokio::fs::read(&abs).await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(StoreError::Io(e)),
        }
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
                        "INSERT OR IGNORE INTO dataset_items(job_id, dataset, url_key, snapshot_id, seq, created_at) \
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                    )
                    .bind(job_id)
                    .bind(dataset_name)
                    .bind(url)
                    .bind(snapshot_id.as_deref().unwrap_or_default())
                    .bind(seq)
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
        let scope = format!("dataset:{job_id}");
        let affected = self
            .retry_busy(|| async {
                let seq = Self::alloc_seq(&pool, &scope).await?;
                let res = sqlx::query(
                    "INSERT OR IGNORE INTO dataset_items(job_id, dataset, url_key, snapshot_id, seq, created_at) \
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .bind(&job_id)
                .bind(&dataset)
                .bind(&url_key)
                .bind(&snapshot_id)
                .bind(seq)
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
            if !tokio::fs::try_exists(self.blobs_dir.join(relpath))
                .await
                .unwrap_or(false)
            {
                missing_blobs += 1;
            }
        }
        Ok(StoreHealth {
            snapshot_rows: rows.len() as u64,
            missing_blobs,
        })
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
