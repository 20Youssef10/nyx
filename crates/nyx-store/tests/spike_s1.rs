//! Spike S1 exit tests (docs/phase1/spike-s1-plan.md):
//! - atomic claims under an 8-way race (exactly-once per job),
//! - scheduler lease: exactly-once firing across two contenders,
//! - bounded SQLITE_BUSY → retryable `Busy`, then recovery,
//! - kill -9 mid-append → restart resumes with zero duplicate items.
//!
//! The race tests run in-process over multiple pools/connections on one
//! DB file; the lease/idempotency guarantees they assert are enforced by
//! the database, so they carry over to the multi-process shape the
//! harness binary exercises in the kill test.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use nyx_store::{
    worst_case_busy_wait_ms, JobClaim, Store, StoreError, DEFAULT_BUSY_TIMEOUT_MS,
    DEFAULT_MAX_RETRIES,
};
use sqlx::Connection as _;

/// Best-effort temp DB cleanup (db + WAL sidecars). Open pools may keep
/// files alive on Windows; ignore failures there.
fn cleanup_db(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("nyx-s1-{tag}-{}-{nanos}.db", std::process::id()));
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    path
}

const T0: i64 = 1_700_000_000;

/// Bounded test-level retry for transient `Busy` under multi-pool
/// contention: the store surfaces `storage_busy` after its internal
/// budget (the production contract); race tests then retry the call,
/// as a real caller would, with a hard cap so a wedged DB fails fast.
async fn claim_retrying_busy(
    store: &Store,
    owner: &str,
    lease_ttl_secs: i64,
    now: i64,
) -> Option<JobClaim> {
    for _ in 0..200 {
        match store.claim_next_job(owner, lease_ttl_secs, now).await {
            Ok(v) => return v,
            Err(StoreError::Busy) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(e) => panic!("claim failed: {e:?}"),
        }
    }
    panic!("claim_next_job stayed Busy after 200 retries");
}

async fn acquire_retrying_busy(
    store: &Store,
    owner: &str,
    lease_ttl_secs: i64,
    now: i64,
) -> Option<i64> {
    for _ in 0..200 {
        match store
            .acquire_scheduler_lease(owner, lease_ttl_secs, now)
            .await
        {
            Ok(v) => return v,
            Err(StoreError::Busy) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(e) => panic!("acquire failed: {e:?}"),
        }
    }
    panic!("acquire_scheduler_lease stayed Busy after 200 retries");
}

async fn fire_retrying_busy(
    store: &Store,
    owner: &str,
    fencing_token: i64,
    max_per_schedule: usize,
    now: i64,
) -> Result<usize, StoreError> {
    for _ in 0..200 {
        match store
            .fire_due_schedules(owner, fencing_token, max_per_schedule, now)
            .await
        {
            Err(StoreError::Busy) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            other => return other,
        }
    }
    panic!("fire_due_schedules stayed Busy after 200 retries");
}

#[tokio::test]
async fn claim_race_is_exactly_once() {
    let db = temp_db("claim");
    let store = Arc::new(Store::connect(&db).await.unwrap());
    store.init_schema().await.unwrap();
    for i in 0..50 {
        store
            .enqueue_job(
                &format!("job-{i}"),
                "crawl",
                "{}",
                Some(&format!("k{i}")),
                T0,
            )
            .await
            .unwrap();
    }

    let mut handles = Vec::new();
    for worker in 0..8 {
        let store = Arc::clone(&store);
        handles.push(tokio::spawn(async move {
            let owner = format!("worker-{worker}");
            let mut claimed = Vec::new();
            while let Some(claim) = store.claim_next_job(&owner, 60, T0).await.unwrap() {
                claimed.push(claim.job_id);
            }
            claimed
        }));
    }
    let mut all = HashSet::new();
    for h in handles {
        for id in h.await.unwrap() {
            assert!(all.insert(id), "job claimed twice");
        }
    }
    assert_eq!(all.len(), 50);
    cleanup_db(&db);
}

/// Production busy-budget numbers recorded in spike-s1-plan.md:
/// 6 attempts × 5s busy timeout + 775ms backoffs = 30,775ms worst case.
#[test]
fn production_busy_budget_is_recorded() {
    assert_eq!(DEFAULT_BUSY_TIMEOUT_MS, 5_000);
    assert_eq!(DEFAULT_MAX_RETRIES, 5);
    assert_eq!(worst_case_busy_wait_ms(5_000, 5), 30_775);
    // Small-case sanity: 3 attempts × 50ms + (25+50)ms backoff.
    assert_eq!(worst_case_busy_wait_ms(50, 2), 225);
}

/// QA P0.1a: a stale owner's completion (and failure) after lease
/// takeover is fencing-rejected; the new owner's completion succeeds.
#[tokio::test]
async fn stale_job_fencing_completion_rejected() {
    let db = temp_db("stalejob");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store
        .enqueue_job("job-stale", "crawl", "{}", Some("stale1"), T0)
        .await
        .unwrap();

    let claim_a = store
        .claim_next_job("worker-a", 60, T0)
        .await
        .unwrap()
        .expect("A claims");
    // Lease (until T0+60) expires; B reclaims strictly after expiry.
    let claim_b = store
        .claim_next_job("worker-b", 60, T0 + 61)
        .await
        .unwrap()
        .expect("B reclaims after expiry");
    assert_eq!(claim_b.job_id, claim_a.job_id);
    assert!(claim_b.fencing_token > claim_a.fencing_token);

    // Stale A can neither complete nor fail the job.
    assert!(!store
        .complete_job(&claim_a, "worker-a", T0 + 61)
        .await
        .unwrap());
    assert!(!store.fail_job(&claim_a, "worker-a", T0 + 61).await.unwrap());
    let (state, owner): (String, String) =
        sqlx::query_as("SELECT state, lease_owner FROM jobs WHERE id = 'job-stale'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!((state.as_str(), owner.as_str()), ("running", "worker-b"));

    // Current owner B completes successfully.
    assert!(store
        .complete_job(&claim_b, "worker-b", T0 + 62)
        .await
        .unwrap());
    cleanup_db(&db);
}

/// QA P0.1b: after scheduler takeover, the stale ticker's fire is
/// rejected with LeaseLost and changes nothing.
#[tokio::test]
async fn stale_scheduler_token_fire_rejected() {
    let db = temp_db("stalesched");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store
        .create_schedule("hourly", "crawl", "{}", 10, T0)
        .await
        .unwrap();

    let token_a = store
        .acquire_scheduler_lease("ticker-a", 1_000, T0)
        .await
        .unwrap()
        .expect("A acquires");
    // A's lease (until T0+1000) expires; B takes over with a higher token.
    let token_b = store
        .acquire_scheduler_lease("ticker-b", 1_000, T0 + 2_000)
        .await
        .unwrap()
        .expect("B acquires after expiry");
    assert!(token_b > token_a);

    assert!(matches!(
        store
            .fire_due_schedules("ticker-a", token_a, 100, T0 + 2_000)
            .await,
        Err(StoreError::LeaseLost)
    ));
    let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(jobs, 0);
    let next_due: i64 = sqlx::query_scalar("SELECT next_due FROM schedules WHERE id = 'hourly'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(next_due, T0);
    cleanup_db(&db);
}

/// QA P0.6 (multi-Store): 8 tasks, each with its OWN Store (own pool and
/// write lock) released together by a barrier — the claim guarantee must
/// come from the database, not the in-process mutex.
#[tokio::test]
async fn claim_race_multi_store_is_exactly_once() {
    let db = temp_db("claimmulti");
    let setup = Store::connect(&db).await.unwrap();
    setup.init_schema().await.unwrap();
    for i in 0..50 {
        setup
            .enqueue_job(
                &format!("job-{i}"),
                "crawl",
                "{}",
                Some(&format!("k{i}")),
                T0,
            )
            .await
            .unwrap();
    }

    let barrier = Arc::new(tokio::sync::Barrier::new(8));
    let mut handles = Vec::new();
    for worker in 0..8 {
        let db = db.clone();
        let barrier = Arc::clone(&barrier);
        handles.push(tokio::spawn(async move {
            let store = Store::connect(&db).await.unwrap();
            barrier.wait().await;
            // Tiny deterministic stagger (0–14ms by worker) so lock
            // acquisitions spread enough for SQLite's writer to make
            // progress; the barrier still releases all tasks together
            // and contention/Busy-retry is exercised via the helper.
            tokio::time::sleep(Duration::from_millis(worker as u64 * 2)).await;
            let owner = format!("worker-{worker}");
            let mut claimed = Vec::new();
            while let Some(claim) = claim_retrying_busy(&store, &owner, 60, T0).await {
                claimed.push(claim.job_id);
            }
            claimed
        }));
    }
    let mut all = HashSet::new();
    for h in handles {
        for id in h.await.unwrap() {
            assert!(all.insert(id), "job claimed twice across Stores");
        }
    }
    assert_eq!(all.len(), 50);
    cleanup_db(&db);
}

/// QA P0.3: two tickers on separate Stores race lease acquisition and
/// firing at the same `now` over 60 simulated instants. Exactly one
/// inserts all 60; the loser is LeaseLost; no instant double-fires.
#[tokio::test]
async fn scheduler_race_multi_store_fires_exactly_once() {
    let db = temp_db("schedmulti");
    let setup = Store::connect(&db).await.unwrap();
    setup.init_schema().await.unwrap();
    setup
        .create_schedule("hourly", "crawl", "{}", 10, T0)
        .await
        .unwrap();

    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let mut handles = Vec::new();
    for name in ["ticker-a", "ticker-b"] {
        let db = db.clone();
        let barrier = Arc::clone(&barrier);
        handles.push(tokio::spawn(async move {
            let store = Store::connect(&db).await.unwrap();
            barrier.wait().await;
            let token = acquire_retrying_busy(&store, name, 1_000, T0).await;
            // Both tickers now fire at the same instant; only the lease
            // holder may insert.
            barrier.wait().await;
            let fired = fire_retrying_busy(&store, name, token.unwrap_or(0), 100, T0 + 590).await;
            (token.is_some(), fired)
        }));
    }
    let mut winners = 0;
    let mut fired_ok = Vec::new();
    let mut lease_lost = 0;
    for h in handles {
        let (has_token, fired) = h.await.unwrap();
        if has_token {
            winners += 1;
        }
        match fired {
            Ok(n) => fired_ok.push(n),
            Err(StoreError::LeaseLost) => lease_lost += 1,
            Err(e) => panic!("unexpected fire error: {e:?}"),
        }
    }
    assert_eq!(winners, 1);
    assert_eq!(fired_ok, vec![60]);
    assert_eq!(lease_lost, 1);

    let (jobs, keys): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COUNT(DISTINCT idempotency_key) FROM jobs WHERE op = 'crawl'",
    )
    .fetch_one(setup.pool())
    .await
    .unwrap();
    assert_eq!((jobs, keys), (60, 60));
    assert_eq!(setup.integrity_check().await.unwrap(), "ok");
    cleanup_db(&db);
}

/// QA P0.3 (watermark reset): after firing, manually rewind
/// `next_due` into the past (simulating a crash before the watermark
/// update / a lost advancement). Re-firing must still insert zero jobs —
/// isolating the idempotency-key guarantee from the watermark.
#[tokio::test]
async fn idempotency_isolation_after_watermark_reset() {
    let db = temp_db("idemreset");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store
        .create_schedule("hourly", "crawl", "{}", 10, T0)
        .await
        .unwrap();
    let token = store
        .acquire_scheduler_lease("ticker-a", 1_000, T0)
        .await
        .unwrap()
        .expect("lease held");

    let fired = store
        .fire_due_schedules("ticker-a", token, 100, T0 + 25)
        .await
        .unwrap();
    assert_eq!(fired, 3);

    // Bypass advancement: present the same instants again.
    sqlx::query("UPDATE schedules SET next_due = ?1 WHERE id = 'hourly'")
        .bind(T0)
        .execute(store.pool())
        .await
        .unwrap();
    let refired = store
        .fire_due_schedules("ticker-a", token, 100, T0 + 25)
        .await
        .unwrap();
    assert_eq!(refired, 0, "idempotency keys must block re-insertion");
    let (jobs, keys): (i64, i64) =
        sqlx::query_as("SELECT COUNT(*), COUNT(DISTINCT idempotency_key) FROM jobs")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!((jobs, keys), (3, 3));
    assert_eq!(store.integrity_check().await.unwrap(), "ok");
    cleanup_db(&db);
}

#[tokio::test]
async fn scheduler_fires_exactly_once_under_race() {
    let db = temp_db("sched");
    let a = Store::connect(&db).await.unwrap();
    a.init_schema().await.unwrap();
    a.create_schedule("hourly", "crawl", "{}", 10, T0)
        .await
        .unwrap();
    let b = Store::connect(&db).await.unwrap();

    // A takes the lease; B cannot.
    let token_a = a
        .acquire_scheduler_lease("ticker-a", 1_000, T0)
        .await
        .unwrap();
    assert!(token_a.is_some());
    assert!(b
        .acquire_scheduler_lease("ticker-b", 1_000, T0)
        .await
        .unwrap()
        .is_none());

    // A fires at T0+25: instants T0, T0+10, T0+20 → exactly 3 jobs.
    let fired = a
        .fire_due_schedules("ticker-a", token_a.unwrap(), 100, T0 + 25)
        .await
        .unwrap();
    assert_eq!(fired, 3);

    // B (no lease) cannot fire.
    assert!(matches!(
        b.fire_due_schedules("ticker-b", 1, 100, T0 + 25).await,
        Err(StoreError::LeaseLost)
    ));

    // A's lease expires; B takes over with a higher fencing token and
    // re-firing the same window inserts nothing (idempotency keys).
    sqlx::query("UPDATE scheduler_lease SET lease_until = ?1 WHERE id = 1")
        .bind(T0 - 1)
        .execute(a.pool())
        .await
        .unwrap();
    let token_b = b
        .acquire_scheduler_lease("ticker-b", 1_000, T0 + 25)
        .await
        .unwrap();
    assert!(token_b.unwrap() > token_a.unwrap());
    let refired = b
        .fire_due_schedules("ticker-b", token_b.unwrap(), 100, T0 + 25)
        .await
        .unwrap();
    assert_eq!(refired, 0);

    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs")
        .fetch_one(b.pool())
        .await
        .unwrap();
    assert_eq!(n, 3);
    assert_eq!(a.integrity_check().await.unwrap(), "ok");
    cleanup_db(&db);
}

#[tokio::test]
async fn busy_is_bounded_then_recovers() {
    let db = temp_db("busy");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();

    // Hold an exclusive write lock from a raw connection. Filename-based
    // options (not a `sqlite://{path}` URL string, which breaks on Windows
    // paths with backslashes/colons).
    let holder_opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&db)
        .create_if_missing(true);
    let mut holder = sqlx::SqliteConnection::connect_with(&holder_opts)
        .await
        .unwrap();
    sqlx::query("BEGIN EXCLUSIVE")
        .execute(&mut holder)
        .await
        .unwrap();
    sqlx::query("UPDATE schedules SET enabled = enabled")
        .execute(&mut holder)
        .await
        .unwrap();

    let impatient = Store::connect_with(&db, 50, 2).await.unwrap();
    let started = std::time::Instant::now();
    let err = impatient
        .enqueue_job("job-blocked", "crawl", "{}", None, T0)
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Busy), "got {err:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "retry bound too slow"
    );
    // create_schedule follows the same bounded-retry discipline (QA P0.4).
    assert!(matches!(
        impatient
            .create_schedule("blocked-sched", "crawl", "{}", 10, T0)
            .await,
        Err(StoreError::Busy)
    ));

    sqlx::query("ROLLBACK").execute(&mut holder).await.unwrap();
    drop(holder);
    // The failed calls left no partial rows behind.
    let partial: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE id = 'job-blocked'")
        .fetch_one(impatient.pool())
        .await
        .unwrap();
    assert_eq!(partial, 0);
    impatient
        .enqueue_job("job-blocked", "crawl", "{}", None, T0)
        .await
        .unwrap();
    assert_eq!(impatient.integrity_check().await.unwrap(), "ok");
    cleanup_db(&db);
}

/// QA P0.4: the exclusive lock is released mid-retry-budget; the single
/// in-flight enqueue call then succeeds (retry-then-succeed within one
/// call, exactly one row).
#[tokio::test]
async fn busy_recovers_within_single_call() {
    let db = temp_db("busyretry");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    drop(store);

    let holder_opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&db)
        .create_if_missing(true);
    let mut holder = sqlx::SqliteConnection::connect_with(&holder_opts)
        .await
        .unwrap();
    sqlx::query("BEGIN EXCLUSIVE")
        .execute(&mut holder)
        .await
        .unwrap();
    sqlx::query("UPDATE schedules SET enabled = enabled")
        .execute(&mut holder)
        .await
        .unwrap();

    // Budget: 6 attempts × 100ms + ~775ms backoff ≈ 1.4s. Release at
    // ~300ms, well inside the budget on any CI runner.
    let impatient = Store::connect_with(&db, 100, 5).await.unwrap();
    let task = tokio::spawn({
        let store = impatient.clone();
        async move {
            store
                .enqueue_job("job-retry", "crawl", "{}", None, T0)
                .await
        }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    sqlx::query("ROLLBACK").execute(&mut holder).await.unwrap();
    drop(holder);

    let job_id = task.await.unwrap().expect("enqueue recovers after release");
    assert_eq!(job_id, "job-retry");
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE id = 'job-retry'")
        .fetch_one(impatient.pool())
        .await
        .unwrap();
    assert_eq!(rows, 1);
    assert_eq!(impatient.integrity_check().await.unwrap(), "ok");
    cleanup_db(&db);
}

#[tokio::test]
async fn kill9_resume_has_zero_duplicates() {
    let db = temp_db("kill9");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store
        .enqueue_job("job_seed", "seed-items", "{}", Some("kill9-job"), T0)
        .await
        .unwrap();

    let bin = env!("CARGO_BIN_EXE_nyx-s1-harness");
    let spawn_worker = |owner: &str| {
        Command::new(bin)
            .args([
                "worker",
                &db.display().to_string(),
                owner,
                "job_seed",
                "100",
                "1",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn harness worker")
    };

    let mut first = spawn_worker("worker-1");
    // Wait until some items landed, then SIGKILL the worker mid-append.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        if store.dataset_count("job_seed").await.unwrap() >= 10 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "worker made no progress"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    first.kill().expect("kill -9 worker");
    first.wait().expect("reap worker");

    // Restart: waits out the dead worker's 1s lease, resumes from count.
    let mut second = spawn_worker("worker-2");
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    loop {
        if store.dataset_count("job_seed").await.unwrap() >= 100 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "resume made no progress"
        );
        assert!(
            second.try_wait().unwrap().is_none(),
            "resumed worker exited early"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let status = second.wait().expect("wait resumed worker");
    assert!(status.success(), "resumed worker failed: {status}");

    let total: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM dataset_items WHERE job_id = 'job_seed'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    let distinct: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT url_key) FROM dataset_items WHERE job_id = 'job_seed'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(
        (total, distinct),
        (100, 100),
        "kill-9 resume duplicated items"
    );
    assert_eq!(store.integrity_check().await.unwrap(), "ok");
    cleanup_db(&db);
}
