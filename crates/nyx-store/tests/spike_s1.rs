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
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use nyx_store::{Store, StoreError};
use sqlx::Connection as _;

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

    sqlx::query("ROLLBACK").execute(&mut holder).await.unwrap();
    drop(holder);
    impatient
        .enqueue_job("job-blocked", "crawl", "{}", None, T0)
        .await
        .unwrap();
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
}
