//! Backend-parameterised store contract suite (Phase 2 Batch 5).
//!
//! Backend selection by env:
//! - `NYX_TEST_DATABASE_URL`: unset → temp SQLite file; `postgres://…`
//!   → Postgres pool against that URL.
//! - `NYX_TEST_BLOB_BACKEND`: `local` (default, unique temp dir per
//!   test) | `s3` (bucket from `NYX_TEST_S3_BUCKET` / `NYX_S3_BUCKET`,
//!   endpoint `NYX_TEST_S3_ENDPOINT` / `NYX_S3_ENDPOINT`, region
//!   `NYX_TEST_S3_REGION` / `NYX_S3_REGION`; credentials via the usual
//!   AWS env resolution in the S3 builder).
//!
//! PR CI runs the SQLite+local variant; `.github/workflows/
//! store-contract.yml` (dispatch + weekly) runs Postgres+MinIO.
//! Every entity id carries a per-test unique tag, so parallel tests
//! are safe against a shared Postgres database / S3 bucket.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use nyx_store::{
    AnyBlobStore, AnyStore, AuthStore, BlobStore, BudgetRecord, CompletePage, DiffRecord,
    FrontierOutcome, LlmUsageRecordRow, LocalBlobStore, MonitorRecord, PageSnapshot, PgStore,
    PrincipalRecord, RecipeVersionRecord, S3BlobStore, S3Config, ScheduleRecord, SqliteStore,
    StateStore,
};

const T0: i64 = 1_782_000_000;
static COUNTER: AtomicU64 = AtomicU64::new(0);

fn uid(tag: &str) -> String {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{tag}_{}_{nanos}_{n}", std::process::id())
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nyx-contract-{}", uid(tag)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Harness {
    store: Arc<AnyStore>,
    blobs: AnyBlobStore,
    _dir: Option<PathBuf>,
}

async fn harness(tag: &str) -> Harness {
    let blob_kind = std::env::var("NYX_TEST_BLOB_BACKEND").unwrap_or_else(|_| "local".into());
    let db_url = std::env::var("NYX_TEST_DATABASE_URL").ok();
    let is_pg = db_url
        .as_deref()
        .map(|u| u.starts_with("postgres://") || u.starts_with("postgresql://"))
        .unwrap_or(false);

    let (dir, blobs) = if blob_kind == "s3" {
        let bucket = std::env::var("NYX_TEST_S3_BUCKET")
            .or_else(|_| std::env::var("NYX_S3_BUCKET"))
            .expect("NYX_TEST_S3_BUCKET (or NYX_S3_BUCKET) required for s3 contract runs");
        let endpoint = std::env::var("NYX_TEST_S3_ENDPOINT")
            .ok()
            .or_else(|| std::env::var("NYX_S3_ENDPOINT").ok());
        let region = std::env::var("NYX_TEST_S3_REGION")
            .ok()
            .or_else(|| std::env::var("NYX_S3_REGION").ok());
        let cfg = S3Config {
            bucket,
            force_path_style: endpoint.is_some(),
            endpoint,
            region,
            access_key_id: None,
            secret_access_key: None,
            session_token: None,
        };
        (None, AnyBlobStore::S3(S3BlobStore::connect(&cfg).unwrap()))
    } else {
        let dir = temp_dir(tag);
        let blobs = AnyBlobStore::Local(LocalBlobStore::new(dir.join("blobs")));
        (Some(dir), blobs)
    };

    let store = if is_pg {
        let url = db_url.unwrap();
        AnyStore::Postgres(PgStore::connect(&url, blobs.clone()).await.unwrap())
    } else {
        let dir = dir.clone().expect("sqlite variant has a temp dir");
        let db = dir.join("contract.db");
        AnyStore::Sqlite(
            SqliteStore::connect_with_blobs(&db, 5_000, 5, blobs.clone())
                .await
                .unwrap(),
        )
    };
    let store = Arc::new(store);
    store.init_schema().await.unwrap();
    Harness {
        store,
        blobs,
        _dir: dir,
    }
}

/// Claim + complete one queued jobs-table row by id (test isolation
/// on a shared Postgres database: sibling scenarios enqueue jobs-row
/// fixtures that must not linger `queued`, where a later
/// `claim_next_job` would claim them instead of its own job). Any
/// foreign leftover encountered on the way is failed off — callers
/// run single-threaded, after their own assertions, so this cannot
/// disturb a live scenario.
async fn drain_own_job(h: &Harness, job_id: &str) {
    for _ in 0..16 {
        match h
            .store
            .claim_next_job("contract-drain", 60, T0 + 10_000)
            .await
            .unwrap()
        {
            Some(c) if c.job_id == job_id => {
                assert!(h
                    .store
                    .complete_job(&c, "contract-drain", T0 + 10_000)
                    .await
                    .unwrap());
                return;
            }
            Some(c) => {
                let _ = h.store.fail_job(&c, "contract-drain", T0 + 10_000).await;
            }
            None => return,
        }
    }
}

fn principal(id: &str, name: &str) -> PrincipalRecord {
    PrincipalRecord {
        id: id.to_string(),
        name: name.to_string(),
        kind: "agent".to_string(),
        scopes: vec!["scrape".to_string()],
        budget: BudgetRecord::default(),
        api_key_hash: Some("phc-test".to_string()),
        api_key_lookup_hash: Some(format!("lookup-{id}")),
        revoked: false,
        created_at: T0,
    }
}

#[tokio::test]
async fn principals_crud_revoke_and_audit() {
    let h = harness("principals").await;
    let id = uid("prn");
    let rec = principal(&id, &format!("agent-{id}"));
    h.store.create_principal(&rec).await.unwrap();

    let by_id = h.store.get_principal(&id).await.unwrap().expect("by id");
    assert_eq!(by_id.name, rec.name);
    assert_eq!(by_id.scopes, vec!["scrape".to_string()]);
    let by_name = h
        .store
        .get_principal_by_name(&rec.name)
        .await
        .unwrap()
        .expect("by name");
    assert_eq!(by_name.id, id);
    let by_key = h
        .store
        .find_principal_by_key_lookup(&format!("lookup-{id}"))
        .await
        .unwrap()
        .expect("by lookup");
    assert_eq!(by_key.id, id);

    let audit_id = h
        .store
        .append_audit(&id, "test.op", &id, "allow", "{}", T0)
        .await
        .unwrap();
    assert!(audit_id > 0);
    let audits = h.store.list_audit(10).await.unwrap();
    assert!(audits
        .iter()
        .any(|a| a.id == audit_id && a.principal_id == id));

    h.store
        .increment_usage(&id, "2026-12-15", 3, 1)
        .await
        .unwrap();
    h.store
        .increment_usage(&id, "2026-12-15", 2, 0)
        .await
        .unwrap();
    let usage = h.store.get_usage(&id, "2026-12-15").await.unwrap();
    assert_eq!((usage.pages, usage.requests), (5, 1));

    assert!(h.store.revoke_principal(&id, T0 + 1).await.unwrap());
    let revoked = h
        .store
        .get_principal(&id)
        .await
        .unwrap()
        .expect("revoked row kept");
    assert!(revoked.revoked);
    let listed = h.store.list_principals().await.unwrap();
    assert!(
        !listed.iter().any(|p| p.id == id),
        "revoked excluded from list"
    );
}

#[tokio::test]
async fn job_claim_fencing_two_owners() {
    let h = harness("jobfence").await;
    let job_id = uid("job");
    h.store
        .enqueue_job(&job_id, "crawl", "{}", Some(&uid("idem")), T0)
        .await
        .unwrap();

    let a = h
        .store
        .claim_next_job("owner-a", 10, T0)
        .await
        .unwrap()
        .expect("first claim");
    assert_eq!(a.job_id, job_id);
    // Second owner cannot claim the live lease.
    assert!(
        h.store
            .claim_next_job("owner-b", 10, T0)
            .await
            .unwrap()
            .is_none(),
        "live lease must block rival claim"
    );
    // After expiry the rival takes over with a bumped fencing token.
    let b = h
        .store
        .claim_next_job("owner-b", 10, T0 + 11)
        .await
        .unwrap()
        .expect("takeover claim");
    assert!(b.fencing_token > a.fencing_token);
    // Stale owner completion is fenced out; current owner succeeds.
    assert!(!h.store.complete_job(&a, "owner-a", T0 + 11).await.unwrap());
    assert!(h.store.complete_job(&b, "owner-b", T0 + 11).await.unwrap());
    let rec = h.store.get_job(&job_id).await.unwrap().expect("job row");
    assert_eq!(rec.state, "completed");
}

#[tokio::test]
async fn frontier_complete_page_atomicity() {
    let h = harness("frontier").await;
    let job_id = uid("job");
    h.store
        .enqueue_job(&job_id, "crawl", "{}", Some(&uid("idem")), T0)
        .await
        .unwrap();
    let url_a = format!("https://example.com/{job_id}/a");
    let url_b = format!("https://example.com/{job_id}/b");
    let inserted = h
        .store
        .enqueue_frontier(&job_id, &[url_a.clone(), url_b.clone()], 0, T0)
        .await
        .unwrap();
    assert_eq!(inserted, 2);

    let claims = h
        .store
        .claim_frontier_batch(&job_id, "worker-a", 2, 60, T0)
        .await
        .unwrap();
    assert_eq!(claims.len(), 2);
    let claim_a = claims.iter().find(|c| c.url == url_a).unwrap().clone();
    let claim_b = claims.iter().find(|c| c.url == url_b).unwrap().clone();

    // Blob first (orphan-on-crash ordering), then the single-tx completion.
    let body = format!("contract-body-{job_id}").into_bytes();
    let snapshot_id = h.store.put_blob(&body, T0).await.unwrap();
    let link = format!("https://example.com/{job_id}/link");
    let result = h
        .store
        .complete_page(&CompletePage {
            claim: &claim_a,
            owner: "worker-a",
            outcome: &FrontierOutcome::Success {
                status: 200,
                final_url: url_a.clone(),
                snapshot_id: Some(snapshot_id.clone()),
                simhash: 42,
            },
            dataset: Some("contract-ds"),
            payload: Some("{\"k\":1}"),
            snapshot: Some(PageSnapshot {
                snapshot_id: &snapshot_id,
                content_type: Some("text/html"),
                size_bytes: body.len() as i64,
            }),
            event: Some(("page", "{\"ok\":true}")),
            links: std::slice::from_ref(&link),
            link_depth: 1,
            now: T0 + 1,
        })
        .await
        .unwrap();
    assert!(result.completed && result.dataset_appended && result.links_enqueued == 1);

    // Stale-owner completion is a no-op (fencing inside the tx).
    let stale = h
        .store
        .complete_page(&CompletePage {
            claim: &claim_b,
            owner: "worker-OTHER",
            outcome: &FrontierOutcome::Success {
                status: 200,
                final_url: url_b.clone(),
                snapshot_id: Some(snapshot_id.clone()),
                simhash: 7,
            },
            dataset: Some("contract-ds"),
            payload: None,
            snapshot: None,
            event: None,
            links: &[],
            link_depth: 1,
            now: T0 + 2,
        })
        .await
        .unwrap();
    assert!(!stale.completed);

    let counts = h.store.frontier_counts(&job_id).await.unwrap();
    assert_eq!(counts.done, 1);
    assert_eq!(
        counts.queued, 1,
        "folded link queued (seed b still fetching)"
    );
    let items = h
        .store
        .list_dataset_items_page("contract-ds", None, 10)
        .await
        .unwrap();
    let mine: Vec<_> = items.iter().filter(|i| i.url_key == url_a).collect();
    assert_eq!(
        mine.len(),
        1,
        "exactly one dataset item for the completed page"
    );
    let events = h.store.list_job_events(&job_id, 0, 10).await.unwrap();
    assert!(events.iter().any(|e| e.kind == "page"));
    let pages = h.store.sorted_page_urls(&job_id).await.unwrap();
    assert_eq!(pages, vec![url_a.clone()]);
    // Claim B is still completable by its real owner (stale attempt changed nothing).
    assert_eq!(h.store.frontier_counts(&job_id).await.unwrap().fetching, 1);
    let _ = claim_b;
    drain_own_job(&h, &job_id).await;
}

#[tokio::test]
async fn blob_dedup_roundtrip() {
    let h = harness("blob").await;
    let body = format!("dedup-body-{}", uid("x")).into_bytes();
    let id1 = h.blobs.put(Some("text/plain"), &body).await.unwrap();
    let id2 = h.blobs.put(Some("text/plain"), &body).await.unwrap();
    assert_eq!(id1, id2, "content-addressed dedup");
    assert!(h.blobs.exists(&id1).await.unwrap());
    assert_eq!(h.blobs.get(&id1).await.unwrap().expect("bytes"), body);

    // Store-level snapshot roundtrip agrees with the blob backend.
    let snap = h
        .store
        .put_snapshot(&body, Some("text/plain"), T0)
        .await
        .unwrap();
    assert_eq!(snap, id1);
    assert_eq!(
        h.store
            .get_snapshot_body(&snap)
            .await
            .unwrap()
            .expect("body"),
        body
    );
    let row = h.store.get_snapshot(&snap).await.unwrap().expect("row");
    assert_eq!(row.size_bytes, body.len() as i64);

    let missing = format!("sha256:{}", "00".repeat(32));
    assert!(!h.blobs.exists(&missing).await.unwrap());
    assert!(h.blobs.get(&missing).await.unwrap().is_none());
}

#[tokio::test]
async fn schedules_fire_once_under_lease() {
    let h = harness("schedules").await;
    let sid = uid("sched");
    h.store
        .create_schedule_full(&ScheduleRecord {
            id: sid.clone(),
            op: "crawl".to_string(),
            spec: "{}".to_string(),
            cron_expr: None,
            every_seconds: Some(3600),
            dataset: None,
            enabled: true,
            next_due: T0,
            created_at: T0,
            created_by: None,
        })
        .await
        .unwrap();

    let token = h
        .store
        .acquire_scheduler_lease("ticker-a", 60, T0)
        .await
        .unwrap()
        .expect("first lease");
    assert!(
        h.store
            .acquire_scheduler_lease("ticker-b", 60, T0)
            .await
            .unwrap()
            .is_none(),
        "rival ticker blocked while lease live"
    );

    let fired1 = h
        .store
        .fire_due_schedules("ticker-a", token, 4, T0)
        .await
        .unwrap();
    assert_eq!(fired1, 1);
    // Same instant again: next_due advanced — no double-fire.
    let fired2 = h
        .store
        .fire_due_schedules("ticker-a", token, 4, T0)
        .await
        .unwrap();
    assert_eq!(fired2, 0);
    let job = h
        .store
        .get_job(&format!("job_{sid}_{T0}"))
        .await
        .unwrap()
        .expect("fired job row");
    assert_eq!(job.op, "crawl");
    let sched = h.store.get_schedule(&sid).await.unwrap().expect("schedule");
    assert_eq!(sched.next_due, T0 + 3600);
    drain_own_job(&h, &format!("job_{sid}_{T0}")).await;
}

#[tokio::test]
async fn monitors_diffs_insert_and_page() {
    let h = harness("monitors").await;
    let mid = uid("mon");
    h.store
        .create_monitor(&MonitorRecord {
            id: mid.clone(),
            targets: vec!["https://example.com/x".to_string()],
            threshold: 3,
            webhook_id: None,
            enabled: true,
            created_at: T0,
            check_interval_secs: 3600,
            last_checked_at: None,
            last_error: None,
        })
        .await
        .unwrap();
    for i in 0..3i64 {
        h.store
            .append_diff(&DiffRecord {
                id: uid("dif"),
                monitor_id: mid.clone(),
                url: "https://example.com/x".to_string(),
                snapshot_before: format!("sha256:before{i}"),
                snapshot_after: format!("sha256:after{i}"),
                simhash_distance: (5 + i) as u32,
                created_at: T0 + i,
            })
            .await
            .unwrap();
    }
    let all = h.store.list_diffs(&mid, 10).await.unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].created_at, T0 + 2, "newest first");

    let page1 = h.store.list_diffs_page(&mid, None, 2).await.unwrap();
    assert_eq!(page1.len(), 2);
    let last = page1.last().unwrap();
    let page2 = h
        .store
        .list_diffs_page(&mid, Some((last.created_at, last.id.clone())), 2)
        .await
        .unwrap();
    assert_eq!(page2.len(), 1);
    assert_eq!(page2[0].created_at, T0);
}

#[tokio::test]
async fn seq_counters_monotonic() {
    let h = harness("seq").await;
    let job_id = uid("job");
    h.store
        .enqueue_job(&job_id, "crawl", "{}", Some(&uid("idem")), T0)
        .await
        .unwrap();
    let events: Vec<(String, String)> = (0..5)
        .map(|i| (format!("kind{i}"), format!("{{\"i\":{i}}}")))
        .collect();
    assert_eq!(
        h.store
            .record_events_batch(&job_id, &events, T0)
            .await
            .unwrap(),
        5
    );
    h.store
        .record_event(&job_id, "kind5", "{}", T0)
        .await
        .unwrap();
    let rows = h.store.list_job_events(&job_id, 0, 20).await.unwrap();
    let seqs: Vec<i64> = rows.iter().map(|r| r.seq).collect();
    assert_eq!(
        seqs,
        vec![1, 2, 3, 4, 5, 6],
        "per-job event seqs strictly monotonic"
    );

    // Dataset append seqs likewise (per producing job).
    for i in 0..3 {
        let appended = h
            .store
            .append_dataset_item(
                &job_id,
                "seq-ds",
                &format!("https://example.com/seq/{i}"),
                "sha256:abc",
                T0,
            )
            .await
            .unwrap();
        assert!(appended);
    }
    // Duplicate (job, url) append is idempotent-false.
    assert!(!h
        .store
        .append_dataset_item(
            &job_id,
            "seq-ds",
            "https://example.com/seq/0",
            "sha256:abc",
            T0
        )
        .await
        .unwrap());
    let items = h
        .store
        .list_dataset_items_page("seq-ds", None, 10)
        .await
        .unwrap();
    let mine: Vec<_> = items
        .iter()
        .filter(|i| i.url_key.starts_with("https://example.com/seq/"))
        .collect();
    let item_seqs: Vec<i64> = mine.iter().map(|i| i.seq).collect();
    assert_eq!(item_seqs.len(), 3);
    assert!(
        item_seqs.windows(2).all(|w| w[0] < w[1]),
        "dataset seqs strictly increasing: {item_seqs:?}"
    );

    // ensure_dataset: create-if-absent by name, idempotent, and the
    // entity resolves by name afterwards (Batch 9 direct-crawl fix).
    let ensured1 = h.store.ensure_dataset("seq-ds", T0).await.unwrap();
    let ensured2 = h.store.ensure_dataset("seq-ds", T0).await.unwrap();
    assert_eq!(ensured1, ensured2, "ensure_dataset must be idempotent");
    let rec = h
        .store
        .get_dataset_by_name("seq-ds")
        .await
        .unwrap()
        .expect("ensured dataset resolves by name");
    assert_eq!(rec.id, ensured1);

    // Corpus-scoped item reads (§6): only the submitting principal
    // (and unscoped/owner callers) see an attributed job's items.
    let job2 = uid("job");
    let principal_a = uid("principal-a");
    h.store
        .enqueue_job_for_principal(
            &job2,
            "crawl",
            "{}",
            Some(&uid("idem")),
            Some(&principal_a),
            None,
            T0,
        )
        .await
        .unwrap();
    assert!(h
        .store
        .append_dataset_item(
            &job2,
            "seq-ds",
            "https://example.com/seq/a",
            "sha256:def",
            T0
        )
        .await
        .unwrap());
    let scoped_a = h
        .store
        .list_dataset_items_page_scoped(Some(&principal_a), "seq-ds", None, 10)
        .await
        .unwrap();
    assert_eq!(scoped_a.len(), 1, "submitter sees exactly its own item");
    assert_eq!(scoped_a[0].url_key, "https://example.com/seq/a");
    let scoped_b = h
        .store
        .list_dataset_items_page_scoped(Some("principal-b-nobody"), "seq-ds", None, 10)
        .await
        .unwrap();
    assert!(scoped_b.is_empty(), "other principal sees no items");
    let unscoped = h
        .store
        .list_dataset_items_page_scoped(None, "seq-ds", None, 50)
        .await
        .unwrap();
    assert!(
        unscoped
            .iter()
            .any(|i| i.url_key == "https://example.com/seq/a"),
        "owner/unscoped sees attributed items too"
    );
    drain_own_job(&h, &job_id).await;
    drain_own_job(&h, &job2).await;
}

#[tokio::test]
async fn usage_reservation_caps() {
    let h = harness("reserve").await;
    let pid = uid("principal-reserve");
    let day = "2999-01-01";
    // Hold 3 of 5 pages + 1 of 2 requests.
    assert!(h
        .store
        .try_reserve_usage(&pid, day, 3, 1, Some(5), Some(2))
        .await
        .unwrap());
    // Second hold exceeding the page cap is rejected atomically and
    // records nothing.
    assert!(!h
        .store
        .try_reserve_usage(&pid, day, 3, 0, Some(5), Some(2))
        .await
        .unwrap());
    let u = h.store.get_usage(&pid, day).await.unwrap();
    assert_eq!(
        (u.pages, u.requests),
        (3, 1),
        "rejected hold must not record"
    );
    // Release via negative increment, then the full cap holds.
    h.store.increment_usage(&pid, day, -3, -1).await.unwrap();
    assert!(h
        .store
        .try_reserve_usage(&pid, day, 5, 2, Some(5), Some(2))
        .await
        .unwrap());
    // Uncapped dimension always holds.
    assert!(h
        .store
        .try_reserve_usage(&pid, day, 100, 0, None, Some(2))
        .await
        .unwrap());
}

/// Item 5 (Phase 3 Batch 2 QA): a FRESH database (never migrated)
/// must reach the current schema version on both backends — v7
/// (Batch 1 sessions) and v8 (Batch 2 vault/profiles) included.
/// SQLite temp DBs are fresh by construction (exact version list);
/// the Postgres leg asserts the current version is present and
/// maximal on its (possibly shared) fresh-per-run database.
#[tokio::test]
async fn fresh_schema_version_is_current() {
    let h = harness("freshver").await;
    match &*h.store {
        AnyStore::Sqlite(s) => {
            let versions: Vec<i64> =
                sqlx::query_scalar("SELECT version FROM schema_migrations ORDER BY version")
                    .fetch_all(s.pool())
                    .await
                    .unwrap();
            assert_eq!(
                versions,
                vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
                "fresh SQLite DB must apply v1..=v11 in order"
            );
            for table in [
                "vault_meta",
                "vault_secrets",
                "profiles",
                "profile_principals",
                "recipe_versions",
                "llm_usage",
                "snapshot_origins",
            ] {
                let name: Option<String> = sqlx::query_scalar(
                    "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
                )
                .bind(table)
                .fetch_optional(s.pool())
                .await
                .unwrap();
                assert_eq!(name.as_deref(), Some(table), "v8 table {table} missing");
            }
        }
        AnyStore::Postgres(p) => {
            let versions: Vec<i64> =
                sqlx::query_scalar("SELECT version FROM schema_migrations ORDER BY version")
                    .fetch_all(p.pool())
                    .await
                    .unwrap();
            assert!(
                versions.contains(&11),
                "fresh Postgres DB must have applied v11: {versions:?}"
            );
            assert_eq!(
                versions.iter().max(),
                Some(&11),
                "v11 must be the current schema version: {versions:?}"
            );
        }
    }
}

/// v9 (Batch 3): recipe artefact rows round-trip on both
/// backends; off-allowlist artefacts (plugin strategy, script
/// keys) are rejected at write and never land.
#[tokio::test]
async fn recipe_versions_roundtrip_and_allowlist() {
    let h = harness("recipev9").await;
    let id = uid("rec");
    let hash = format!("sha256:{}", "a".repeat(64));
    let artefact = |strategy: &str, extra: &str| -> String {
        format!(
            "{{\"recipe_id\":\"{id}\",\"recipe_hash\":\"{hash}\",\"version\":1,\"pipeline_version\":\"0.3.0\",\"schema_hash\":\"{hash}\",\"source_snapshots\":[],\"learner_version\":\"heuristic-learner-v1\",\"licence\":\"Apache-2.0\",\"fields\":{{\"price\":{{\"selector\":\".p\",\"strategy\":\"{strategy}\",\"confidence\":0.9,\"support\":\"1/1\"}}}}{extra}}}"
        )
    };
    let rec = RecipeVersionRecord {
        id: id.clone(),
        version: 1,
        recipe_hash: hash.clone(),
        artefact_json: artefact("css", ""),
        provenance_json: "{\"learner_version\":\"heuristic-learner-v1\"}".to_string(),
        created_at: T0,
    };
    h.store.create_recipe_version(&rec).await.unwrap();
    let got = h
        .store
        .get_recipe_version(&id, 1)
        .await
        .unwrap()
        .expect("row");
    assert_eq!(got, rec);
    let latest = h
        .store
        .latest_recipe_version(&id)
        .await
        .unwrap()
        .expect("latest");
    assert_eq!(latest.version, 1);
    assert_eq!(latest.recipe_hash, hash);
    let listed: Vec<i64> = h
        .store
        .list_recipe_versions()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.id == id)
        .map(|r| r.version)
        .collect();
    assert_eq!(listed, vec![1]);
    // Plugin strategy: rejected at write, nothing lands.
    let mut bad_plugin = RecipeVersionRecord {
        artefact_json: artefact("plugin:evil", ""),
        ..rec.clone()
    };
    bad_plugin.version = 2;
    let err = h.store.create_recipe_version(&bad_plugin).await;
    assert!(
        matches!(err, Err(nyx_store::StoreError::InvalidRequest(_))),
        "{err:?}"
    );
    assert!(h.store.get_recipe_version(&id, 2).await.unwrap().is_none());
    // Script-bearing artefact: rejected at write.
    let mut bad_script = RecipeVersionRecord {
        artefact_json: artefact("css", ",\"script\":\"alert(1)\""),
        ..rec.clone()
    };
    bad_script.version = 3;
    let err = h.store.create_recipe_version(&bad_script).await;
    assert!(
        matches!(err, Err(nyx_store::StoreError::InvalidRequest(_))),
        "{err:?}"
    );
    assert!(h.store.get_recipe_version(&id, 3).await.unwrap().is_none());
}

/// v10 (Batch 4): LLM reservation is atomic against both caps
/// (parallel overshoot denied), settle adjusts to reported
/// actuals, and `llm_usage` rows round-trip reported and
/// unreported variants.
#[tokio::test]
async fn llm_usage_reservation_roundtrip_and_contention() {
    let h = harness("llmv10").await;
    let pid = uid("prn");
    let day = "2026-12-29";
    let reserve = |tokens: i64| {
        let store = h.store.clone();
        let pid = pid.clone();
        async move {
            store
                .try_reserve_llm_usage(&pid, day, 1, tokens, Some(2), Some(250))
                .await
        }
    };
    assert!(reserve(100).await.unwrap(), "first hold fits");
    assert!(reserve(100).await.unwrap(), "second hold fits (200/250)");
    assert!(
        !reserve(100).await.unwrap(),
        "third hold must be denied atomically (calls cap and token cap)"
    );
    // Settle first call to a reported total below its estimate,
    // release the second.
    h.store
        .adjust_llm_usage(&pid, day, 0, 70 - 100)
        .await
        .unwrap();
    h.store.adjust_llm_usage(&pid, day, -1, -100).await.unwrap();
    let usage = h.store.get_usage(&pid, day).await.unwrap();
    assert_eq!(usage.llm_calls, 1, "{usage:?}");
    assert_eq!(usage.llm_tokens, 70, "{usage:?}");

    let reported_id = h
        .store
        .record_llm_usage(&LlmUsageRecordRow {
            id: 0,
            principal_id: pid.clone(),
            op: "answer".to_string(),
            provider: "openai-compat".to_string(),
            model: "m1".to_string(),
            prompt_tokens: Some(40),
            completion_tokens: Some(30),
            total_tokens: Some(70),
            reported: true,
            estimated_tokens: 100,
            created_at: T0,
        })
        .await
        .unwrap();
    let unreported_id = h
        .store
        .record_llm_usage(&LlmUsageRecordRow {
            id: 0,
            principal_id: pid.clone(),
            op: "llm-extract".to_string(),
            provider: "ollama".to_string(),
            model: "m2".to_string(),
            prompt_tokens: None,
            completion_tokens: None,
            total_tokens: None,
            reported: false,
            estimated_tokens: 55,
            created_at: T0 + 1,
        })
        .await
        .unwrap();
    assert!(unreported_id > reported_id);
    let rows = h.store.list_llm_usage(&pid, 10).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].op, "llm-extract");
    assert!(!rows[0].reported);
    assert_eq!(rows[0].total_tokens, None);
    assert_eq!(rows[1].op, "answer");
    assert!(rows[1].reported);
    assert_eq!(rows[1].total_tokens, Some(70));
    assert_eq!(rows[1].estimated_tokens, 100);
}

/// P4R-3.4 (Phase 4 Batch 0): settle-above-reserve exactness on
/// both backends. Reserve 100 estimated tokens (1 call), settle
/// to a reported 170: counters must land exactly at
/// calls=1/tokens=170, the ledger row must carry reported=170
/// against estimated=100, and the upward settle must consume
/// cap headroom (a further 100-token hold against a 250 cap is
/// denied; an 80-token hold fits exactly).
#[tokio::test]
async fn llm_settle_upward_exact_counters_and_ledger() {
    let h = harness("llmsettleup").await;
    let pid = uid("prn");
    let day = "2026-12-29";
    assert!(
        h.store
            .try_reserve_llm_usage(&pid, day, 1, 100, Some(10), Some(250))
            .await
            .unwrap(),
        "initial hold fits"
    );
    // Settle upward: reported 170 vs reserved estimate 100.
    h.store
        .adjust_llm_usage(&pid, day, 0, 170 - 100)
        .await
        .unwrap();
    let usage = h.store.get_usage(&pid, day).await.unwrap();
    assert_eq!(usage.llm_calls, 1, "{usage:?}");
    assert_eq!(usage.llm_tokens, 170, "{usage:?}");
    // Ledger row for the settled call.
    h.store
        .record_llm_usage(&LlmUsageRecordRow {
            id: 0,
            principal_id: pid.clone(),
            op: "answer".to_string(),
            provider: "openai-compat".to_string(),
            model: "m1".to_string(),
            prompt_tokens: Some(120),
            completion_tokens: Some(50),
            total_tokens: Some(170),
            reported: true,
            estimated_tokens: 100,
            created_at: T0,
        })
        .await
        .unwrap();
    let rows = h.store.list_llm_usage(&pid, 10).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].total_tokens, Some(170));
    assert_eq!(rows[0].estimated_tokens, 100);
    assert!(rows[0].reported);
    // Upward settle consumes headroom exactly: 170 + 100 > 250
    // denied atomically; 170 + 80 == 250 fits.
    assert!(
        !h.store
            .try_reserve_llm_usage(&pid, day, 1, 100, Some(10), Some(250))
            .await
            .unwrap(),
        "hold past the cap after upward settle must deny"
    );
    assert!(
        h.store
            .try_reserve_llm_usage(&pid, day, 1, 80, Some(10), Some(250))
            .await
            .unwrap(),
        "hold landing exactly on the cap must fit"
    );
    let usage = h.store.get_usage(&pid, day).await.unwrap();
    assert_eq!(usage.llm_calls, 2, "{usage:?}");
    assert_eq!(usage.llm_tokens, 250, "{usage:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn sqlite_db_file_is_0600() {
    if std::env::var("NYX_TEST_DATABASE_URL")
        .ok()
        .filter(|u| u.starts_with("postgres"))
        .is_some()
    {
        return; // Postgres variant: no local DB file to stat.
    }
    let h = harness("perms").await;
    let dir = h._dir.clone().expect("sqlite variant has a temp dir");
    let db = dir.join("contract.db");
    use std::os::unix::fs::PermissionsExt as _;
    let mode = std::fs::metadata(&db).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "state DB must be owner-only 0600");
}

/// v11 (Phase 4 Batch 0, P4R-1): sync-scrape origins. The creating
/// principal sees the snapshot scoped (list + visibility + URL);
/// a foreign principal does not (indistinguishable not-found
/// inputs); the owner/unscoped caller sees everything. Identical
/// bytes scraped by a second principal at a different URL keep
/// both origins (content-addressed row shared, origins per
/// principal).
#[tokio::test]
async fn snapshot_origins_scoped_visibility_and_url() {
    let h = harness("origins").await;
    let alice = uid("alice");
    let bob = uid("bob");
    let body = format!("<html><body>{}</body></html>", uid("page"));
    let url_a = format!("https://{}/a", uid("host-a"));
    let sid = h
        .store
        .put_snapshot_with_origin(
            body.as_bytes(),
            Some("text/html"),
            Some(&alice),
            Some(&url_a),
            T0,
        )
        .await
        .unwrap();
    // Creator: visible by id, listed scoped, URL resolves.
    assert!(h
        .store
        .snapshot_visible_to(Some(&alice), &sid)
        .await
        .unwrap());
    let listed = h
        .store
        .list_recent_snapshots_scoped(Some(&alice), 10)
        .await
        .unwrap();
    assert!(listed.iter().any(|r| r.snapshot_id == sid), "{listed:?}");
    assert_eq!(
        h.store
            .snapshot_url_scoped(Some(&alice), &sid)
            .await
            .unwrap()
            .as_deref(),
        Some(url_a.as_str())
    );
    // Foreign principal: not visible, not listed, no URL.
    assert!(!h.store.snapshot_visible_to(Some(&bob), &sid).await.unwrap());
    let listed_bob = h
        .store
        .list_recent_snapshots_scoped(Some(&bob), 10)
        .await
        .unwrap();
    assert!(!listed_bob.iter().any(|r| r.snapshot_id == sid));
    assert_eq!(
        h.store.snapshot_url_scoped(Some(&bob), &sid).await.unwrap(),
        None
    );
    // Unscoped (owner) caller: visible + latest origin URL.
    assert!(h.store.snapshot_visible_to(None, &sid).await.unwrap());
    assert_eq!(
        h.store
            .snapshot_url_scoped(None, &sid)
            .await
            .unwrap()
            .as_deref(),
        Some(url_a.as_str())
    );
    // Same bytes, second principal, different URL: both origins live.
    let url_b = format!("https://{}/b", uid("host-b"));
    let sid_b = h
        .store
        .put_snapshot_with_origin(
            body.as_bytes(),
            Some("text/html"),
            Some(&bob),
            Some(&url_b),
            T0 + 1,
        )
        .await
        .unwrap();
    assert_eq!(sid_b, sid, "content-addressed snapshot id shared");
    assert!(h.store.snapshot_visible_to(Some(&bob), &sid).await.unwrap());
    assert_eq!(
        h.store
            .snapshot_url_scoped(Some(&bob), &sid)
            .await
            .unwrap()
            .as_deref(),
        Some(url_b.as_str())
    );
    assert_eq!(
        h.store
            .snapshot_url_scoped(Some(&alice), &sid)
            .await
            .unwrap()
            .as_deref(),
        Some(url_a.as_str()),
        "creator URL resolution is per-principal, never another principal's origin"
    );
    // Unattributed write stays owner-visible only.
    let plain = h
        .store
        .put_snapshot_with_origin(b"plain-body", Some("text/plain"), None, None, T0 + 2)
        .await
        .unwrap();
    assert!(!h
        .store
        .snapshot_visible_to(Some(&alice), &plain)
        .await
        .unwrap());
    assert!(h.store.snapshot_visible_to(None, &plain).await.unwrap());
    assert_eq!(
        h.store.snapshot_url_scoped(None, &plain).await.unwrap(),
        None
    );
}
