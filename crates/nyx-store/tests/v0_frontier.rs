//! nyx-store v0 (Phase 1 batch 1): versioned schema, blob store,
//! durable frontier claim/complete semantics (S1 patterns reused).

use std::path::{Path, PathBuf};

use nyx_store::{FrontierOutcome, Store};
use sqlx::Row as _;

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
    assert_eq!(versions, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]); // v7 Batch 1 sessions; v8: Batch 2 vault/profiles; v9: Batch 3 recipes; v10: Batch 4 llm_usage; v11: Phase 4 sync-scrape origins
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

#[tokio::test]
async fn seq_counter_backfills_from_existing_rows() {
    // Simulate a v2 database: rows with seqs exist, counters absent.
    let db = temp_db("seqbackfill");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store
        .enqueue_job("job9", "crawl", "{}", None, T0)
        .await
        .unwrap();
    for (i, seq) in [(0usize, 3i64), (1, 7)] {
        sqlx::query(
            "INSERT INTO dataset_items(job_id, dataset, url_key, snapshot_id, seq, created_at) \
             VALUES('job9', 'ds', ?1, '', ?2, ?3)",
        )
        .bind(format!("https://example.com/{i}"))
        .bind(seq)
        .bind(T0)
        .execute(store.pool())
        .await
        .unwrap();
    }
    // Roll the counters+migration away, then re-init (v3 upgrade path).
    sqlx::query("DELETE FROM seq_counters WHERE scope = 'dataset:job9'")
        .execute(store.pool())
        .await
        .unwrap();
    sqlx::query("DELETE FROM schema_migrations WHERE version = 3")
        .execute(store.pool())
        .await
        .unwrap();
    store.init_schema().await.unwrap();
    // Next allocation must continue past the pre-existing MAX(seq)=7.
    assert!(store
        .append_dataset_item("job9", "ds", "https://example.com/new", "", T0 + 1)
        .await
        .unwrap());
    let seq: i64 =
        sqlx::query_scalar("SELECT seq FROM dataset_items WHERE job_id = 'job9' AND url_key = 'https://example.com/new'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(seq, 8, "backfilled counter must allocate MAX(seq)+1");
    cleanup_db(&db);
}

#[tokio::test]
async fn claim_query_plan_uses_claim_index() {
    let db = temp_db("explain");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    let urls: Vec<String> = (0..50)
        .map(|i| format!("https://example.com/p{i}"))
        .collect();
    store.enqueue_frontier("job1", &urls, 0, T0).await.unwrap();
    let rows = sqlx::query(
        "EXPLAIN QUERY PLAN SELECT url FROM frontier \
         WHERE job_id = ?1 \
           AND ((state = 'queued' AND next_attempt_at <= ?2) \
                OR (state = 'fetching' AND (lease_until IS NULL OR lease_until < ?2))) \
         ORDER BY depth ASC, created_at ASC, url ASC LIMIT 1",
    )
    .bind("job1")
    .bind(T0)
    .fetch_all(store.pool())
    .await
    .unwrap();
    let details: Vec<String> = rows.iter().map(|r| r.get::<String, _>("detail")).collect();
    assert!(
        !details
            .iter()
            .any(|d| d.contains("SCAN frontier") && !d.contains("USING INDEX")),
        "claim query must not full-scan frontier, got: {details:?}"
    );
    assert!(
        details
            .iter()
            .any(|d| d.contains("SEARCH") && d.contains("INDEX idx_frontier_claim_order")),
        "claim query must SEARCH via idx_frontier_claim_order (no temp sort), got: {details:?}"
    );
    cleanup_db(&db);
}

#[tokio::test]
async fn complete_page_atomic_and_stale_claim_is_noop() {
    let db = temp_db("completepage");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store
        .enqueue_job("job5", "crawl", "{}", Some("cp-job5"), T0)
        .await
        .unwrap();
    let urls = vec!["https://example.com/x".to_string()];
    store.enqueue_frontier("job5", &urls, 0, T0).await.unwrap();
    let claim = store
        .claim_frontier("job5", "worker-a", 60, T0)
        .await
        .unwrap()
        .expect("claim");

    let blob_id = store.put_blob(b"page-body", T0).await.unwrap();
    let outcome = FrontierOutcome::Success {
        status: 200,
        final_url: "https://example.com/x".to_string(),
        snapshot_id: Some(blob_id.clone()),
        simhash: 42,
    };
    let result = store
        .complete_page(&nyx_store::CompletePage {
            claim: &claim,
            owner: "worker-a",
            outcome: &outcome,
            dataset: Some("ds5"),
            payload: None,
            snapshot: Some(nyx_store::PageSnapshot {
                snapshot_id: &blob_id,
                content_type: Some("text/html"),
                size_bytes: 9,
            }),
            event: Some(("page", "{\"status\":200}")),
            links: &[],
            link_depth: 1,
            now: T0,
        })
        .await
        .unwrap();
    assert!(result.completed && result.dataset_appended);
    assert_eq!(store.dataset_count_for("job5", "ds5").await.unwrap(), 1);
    let pages: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pages WHERE job_id = 'job5'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(pages, 1);
    let snaps: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM snapshots WHERE snapshot_id = ?1")
        .bind(&blob_id)
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(snaps, 1, "snapshot row inserted inside the completion tx");
    let events: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM job_events WHERE job_id = 'job5' AND kind = 'page'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(events, 1);
    let seqs: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT next FROM seq_counters WHERE scope = 'dataset:job5'), \
                (SELECT next FROM seq_counters WHERE scope = 'events:job5')",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(seqs, (1, 1));

    // Replaying with the same (now stale) claim changes nothing.
    let replay = store
        .complete_page(&nyx_store::CompletePage {
            claim: &claim,
            owner: "worker-a",
            outcome: &outcome,
            dataset: Some("ds5"),
            payload: None,
            snapshot: None,
            event: Some(("page", "{}")),
            links: &[],
            link_depth: 1,
            now: T0 + 1,
        })
        .await
        .unwrap();
    assert!(!replay.completed && !replay.dataset_appended);
    assert_eq!(store.dataset_count_for("job5", "ds5").await.unwrap(), 1);
    let events: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM job_events WHERE job_id = 'job5'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(events, 1, "stale completion must not append events");
    cleanup_db(&db);
}

#[tokio::test]
async fn claim_batch_and_events_batch() {
    let db = temp_db("batch");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store
        .enqueue_job("job7", "crawl", "{}", Some("batch-job7"), T0)
        .await
        .unwrap();
    let urls: Vec<String> = (0..5).map(|i| format!("https://example.com/{i}")).collect();
    store.enqueue_frontier("job7", &urls, 0, T0).await.unwrap();

    // Batch claim: 3 at once in depth order, distinct fencing tokens.
    let claims = store
        .claim_frontier_batch("job7", "worker-a", 3, 60, T0)
        .await
        .unwrap();
    assert_eq!(claims.len(), 3);
    assert_eq!(claims[0].url, "https://example.com/0");
    // Fencing tokens are per-row counters: first claim of each row is 1.
    assert!(claims.iter().all(|c| c.fencing_token == 1));
    // Remainder claimable; batch caps at available rows.
    let rest = store
        .claim_frontier_batch("job7", "worker-b", 10, 60, T0)
        .await
        .unwrap();
    assert_eq!(rest.len(), 2);
    let none = store
        .claim_frontier_batch("job7", "worker-b", 10, 60, T0)
        .await
        .unwrap();
    assert!(none.is_empty());

    // Batched events: consecutive seqs, one call.
    let evts: Vec<(String, String)> = (0..4)
        .map(|i| ("page".to_string(), format!("{{\"i\":{i}}}")))
        .collect();
    assert_eq!(
        store.record_events_batch("job7", &evts, T0).await.unwrap(),
        4
    );
    let seqs: Vec<i64> =
        sqlx::query_scalar("SELECT seq FROM job_events WHERE job_id = 'job7' ORDER BY seq")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(seqs, vec![1, 2, 3, 4]);
    assert_eq!(store.record_events_batch("job7", &[], T0).await.unwrap(), 0);
    cleanup_db(&db);
}
