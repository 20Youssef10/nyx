//! nyx-store v0 (Phase 1 batch 1): versioned schema, blob store,
//! durable frontier claim/complete semantics (S1 patterns reused).

use std::path::{Path, PathBuf};

use nyx_store::{FrontierOutcome, Store};

fn temp_db(tag: &str) -> PathBuf {
    // Unique directory per test: the blob store lives at
    // <db_dir>/blobs, so parallel tests must not share a db_dir.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-v0-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup_db(path: &Path) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

const T0: i64 = 1_700_000_000;

#[tokio::test]
async fn schema_versions_apply_in_order_and_idempotently() {
    let db = temp_db("schema");
    let store = Store::connect(&db).await.unwrap();
    // Twice: second init must be a no-op (existing DBs upgrade cleanly).
    store.init_schema().await.unwrap();
    store.init_schema().await.unwrap();
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM schema_migrations ORDER BY version")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(versions, vec![1, 2]);
    for table in ["snapshots", "pages", "frontier"] {
        let name: Option<String> =
            sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1")
                .bind(table)
                .fetch_optional(store.pool())
                .await
                .unwrap();
        assert_eq!(name.as_deref(), Some(table));
    }
    assert_eq!(store.integrity_check().await.unwrap(), "ok");
    cleanup_db(&db);
}

#[tokio::test]
async fn blob_store_dedups_and_roundtrips() {
    let db = temp_db("blobs");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();

    let id1 = store
        .put_snapshot(b"hello blob", Some("text/html"), T0)
        .await
        .unwrap();
    let id2 = store
        .put_snapshot(b"hello blob", Some("text/html"), T0 + 1)
        .await
        .unwrap();
    assert_eq!(id1, id2);
    assert!(id1.starts_with("sha256:"));
    assert_eq!(id1.len(), "sha256:".len() + 64);
    assert_eq!(
        store.get_snapshot_body(&id1).await.unwrap().as_deref(),
        Some(b"hello blob".as_slice())
    );
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM snapshots")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 1, "identical bodies dedup to one row");
    // Unknown (well-formed) id reads as None; malformed ids error.
    let missing = format!("sha256:{}", "0".repeat(64));
    assert_eq!(store.get_snapshot_body(&missing).await.unwrap(), None);
    assert!(store.get_snapshot_body("not-a-snapshot").await.is_err());
    cleanup_db(&db);
}

#[tokio::test]
async fn frontier_claim_complete_retry_and_fencing() {
    let db = temp_db("frontier");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    let urls = vec![
        "https://example.com/a".to_string(),
        "https://example.com/b".to_string(),
    ];
    assert_eq!(
        store.enqueue_frontier("job1", &urls, 0, T0).await.unwrap(),
        2
    );
    // Re-enqueue is ignored (PK on (job_id, url)).
    assert_eq!(
        store.enqueue_frontier("job1", &urls, 0, T0).await.unwrap(),
        0
    );

    let claim_a = store
        .claim_frontier("job1", "worker-a", 60, T0)
        .await
        .unwrap()
        .expect("first claim");
    assert_eq!(claim_a.url, "https://example.com/a");

    // Retryable failure requeues with attempts+1 and a future due time.
    assert!(store
        .complete_frontier(
            &claim_a,
            "worker-a",
            &FrontierOutcome::Failure {
                error_kind: "timeout".to_string(),
                retryable: true,
                status: None,
            },
            T0,
        )
        .await
        .unwrap());
    let counts = store.frontier_counts("job1").await.unwrap();
    assert_eq!(
        (counts.queued, counts.fetching, counts.done, counts.failed),
        (2, 0, 0, 0)
    );
    // Not claimable again until next_attempt_at (T0+10 backoff).
    let claim_b = store
        .claim_frontier("job1", "worker-b", 60, T0)
        .await
        .unwrap()
        .expect("b claims");
    assert_eq!(claim_b.url, "https://example.com/b");
    // At T0+11 the requeued /a is claimable again (attempts = 1).
    let claim_a2 = store
        .claim_frontier("job1", "worker-b", 60, T0 + 11)
        .await
        .unwrap()
        .expect("reclaim after backoff");
    assert_eq!(claim_a2.url, "https://example.com/a");
    assert_eq!(claim_a2.attempts, 1);

    // Stale fencing: worker-a's original claim cannot complete /a now.
    assert!(!store
        .complete_frontier(
            &claim_a,
            "worker-a",
            &FrontierOutcome::Success {
                status: 200,
                final_url: claim_a.url.clone(),
                snapshot_id: None,
                simhash: 42,
            },
            T0 + 11,
        )
        .await
        .unwrap());
    // Current owner completes; pages row upserted.
    assert!(store
        .complete_frontier(
            &claim_a2,
            "worker-b",
            &FrontierOutcome::Success {
                status: 200,
                final_url: claim_a2.url.clone(),
                snapshot_id: None,
                simhash: 42,
            },
            T0 + 12,
        )
        .await
        .unwrap());
    let pages: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pages WHERE job_id = 'job1'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    // /a's retryable failure upserted its pages row; the later success
    // updated that same row (PK job_id+url), so exactly 1 row so far.
    assert_eq!(
        pages, 1,
        "same-URL failure then success share one pages row"
    );

    // Terminal failure: non-retryable lands in `failed` immediately.
    // /b is still under worker-b's first claim (lease until T0+60), so
    // reclaim happens only after expiry at T0+61 (strict <).
    let claim_b2 = store
        .claim_frontier("job1", "worker-b", 60, T0 + 61)
        .await
        .unwrap()
        .expect("reclaim /b after lease expiry");
    assert_eq!(claim_b2.url, "https://example.com/b");
    assert!(claim_b2.fencing_token > claim_b.fencing_token);
    assert!(store
        .complete_frontier(
            &claim_b2,
            "worker-b",
            &FrontierOutcome::Failure {
                error_kind: "ssrf_blocked".to_string(),
                retryable: false,
                status: None,
            },
            T0 + 61,
        )
        .await
        .unwrap());
    let counts = store.frontier_counts("job1").await.unwrap();
    assert_eq!((counts.done, counts.failed, counts.queued), (1, 1, 0));
    // /b's terminal failure upserts the second pages row.
    let pages: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pages WHERE job_id = 'job1'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(pages, 2);
    assert_eq!(store.integrity_check().await.unwrap(), "ok");
    cleanup_db(&db);
}
