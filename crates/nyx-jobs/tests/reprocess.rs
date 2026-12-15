//! Batch 3 P0 reprocess tests: versioned output, determinism,
//! llm-strategy rejection, missing-snapshot accounting.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use nyx_auth::PrincipalService;
use nyx_iface::{Budget, CreatePrincipalRequest, PrincipalKind};
use nyx_jobs::{JobOutcome, JobService, WorkerConfig};
use nyx_store::Store;

const T0: i64 = 1_782_000_000;

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-rep-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup(db: &Path) {
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

fn page(title: &str) -> Vec<u8> {
    format!(
        "<html><head><title>{title}</title></head><body><main><h1>{title}</h1><p>body words here</p></main></body></html>"
    )
    .into_bytes()
}

async fn setup() -> (Arc<Store>, JobService<Store>, nyx_iface::Principal, PathBuf) {
    let db = temp_db("run");
    let store = Arc::new(Store::connect(&db).await.unwrap());
    store.init_schema().await.unwrap();
    let auth = Arc::new(PrincipalService::new(Arc::clone(&store)));
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    let created = auth
        .create_principal(
            &CreatePrincipalRequest {
                name: "reprocessor".into(),
                kind: PrincipalKind::Agent,
                scopes: vec!["job".into(), "dataset:reprocess".into()],
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    let agent = auth.authenticate(&created.api_key, T0).await.unwrap();
    let jobs = JobService::new(Arc::clone(&store), auth);
    // Source dataset "docs": two real snapshots + one missing blob row.
    store
        .enqueue_job("job_src", "crawl", "{}", None, T0)
        .await
        .unwrap();
    store.create_dataset("ds_docs", "docs", T0).await.unwrap();
    for (i, title) in ["Alpha", "Beta"].iter().enumerate() {
        let snap = store
            .put_snapshot(&page(title), Some("text/html"), T0 + i as i64)
            .await
            .unwrap();
        store
            .append_dataset_item_with_payload(
                "job_src",
                "docs",
                &format!("https://example.com/{title}"),
                &snap,
                None,
                T0 + i as i64,
            )
            .await
            .unwrap();
    }
    store
        .append_dataset_item_with_payload(
            "job_src",
            "docs",
            "https://example.com/gone",
            &format!("sha256:{}", "0".repeat(64)),
            None,
            T0 + 9,
        )
        .await
        .unwrap();
    (store, jobs, agent, db)
}

fn schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {"title": {"type": "string", "x-css": "h1"}}
    })
}

async fn run_reprocess(
    jobs: &JobService<Store>,
    agent: &nyx_iface::Principal,
    strategy: &str,
) -> nyx_jobs::ExecutedJob {
    let status = jobs
        .submit(
            "dataset.reprocess",
            serde_json::json!({"dataset": "docs", "schema": schema(), "strategy": strategy}),
            None,
            agent,
            Some("docs"),
            T0,
        )
        .await
        .unwrap();
    // Drain the older seed crawl job first (oldest-claim order).
    for _ in 0..10 {
        let e = jobs
            .run_worker_once("worker-1", &WorkerConfig::default(), T0)
            .await
            .unwrap()
            .expect("claimed");
        if e.job_id == status.id {
            return e;
        }
    }
    panic!("reprocess job {} never claimed", status.id)
}

#[tokio::test]
async fn reprocess_versions_determinism_and_missing() {
    let (store, jobs, agent, db) = setup().await;

    let first = run_reprocess(&jobs, &agent, "css").await;
    match &first.outcome {
        JobOutcome::Completed { dataset_items, .. } => assert_eq!(*dataset_items, 2),
        other => panic!("expected completed, got {other:?}"),
    }
    let versions = store.list_dataset_versions("ds_docs").await.unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].version_seq, 1);
    assert!(versions[0]
        .coverage_json
        .contains("\"snapshots_missing\":1"));
    let out_items = store
        .list_dataset_items_page("docs@v1", None, 10)
        .await
        .unwrap();
    assert_eq!(out_items.len(), 2);
    let mut titles: Vec<String> = out_items.iter().filter_map(|i| i.payload.clone()).collect();
    titles.sort();
    assert!(
        titles[0].contains("Alpha") && titles[1].contains("Beta"),
        "{titles:?}"
    );

    // Second run over the same inputs: identical payload set.
    let second = run_reprocess(&jobs, &agent, "css").await;
    assert!(matches!(second.outcome, JobOutcome::Completed { .. }));
    let out2 = store
        .list_dataset_items_page("docs@v2", None, 10)
        .await
        .unwrap();
    let mut titles2: Vec<String> = out2.iter().filter_map(|i| i.payload.clone()).collect();
    titles2.sort();
    assert_eq!(titles, titles2, "reprocess must be deterministic");
    assert_eq!(
        store.list_dataset_versions("ds_docs").await.unwrap().len(),
        2
    );
    cleanup(&db);
}

#[tokio::test]
async fn llm_strategy_rejected_for_reprocess() {
    let (_store, jobs, agent, db) = setup().await;
    let executed = run_reprocess(&jobs, &agent, "llm:openai").await;
    assert_eq!(
        executed.outcome,
        JobOutcome::Failed {
            error_kind: "schema_invalid".into()
        }
    );
    cleanup(&db);
}
