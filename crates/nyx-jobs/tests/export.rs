//! Batch 3 export tests: format round-trips + D10 quarantine.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use nyx_auth::PrincipalService;
use nyx_iface::{Budget, CreatePrincipalRequest, PrincipalKind};
use nyx_jobs::export::{execute_export, ExportError};
use nyx_jobs::{JobOutcome, JobService, WorkerConfig};
use nyx_store::Store;

const T0: i64 = 1_782_000_000;

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-export-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup(db: &Path) {
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

async fn seed(store: &Store, dataset: &str, payloads: &[Option<&str>]) {
    store
        .enqueue_job("job_seed", "crawl", "{}", None, T0)
        .await
        .unwrap();
    for (i, payload) in payloads.iter().enumerate() {
        let url = format!("https://example.com/p{i}");
        let snap = format!("sha256:{:0>64}", format!("{i}"));
        store
            .append_dataset_item_with_payload(
                "job_seed",
                dataset,
                &url,
                &snap,
                *payload,
                T0 + i as i64,
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn jsonl_and_csv_round_trip() {
    let db = temp_db("roundtrip");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    seed(
        &store,
        "docs",
        &[Some("{\"title\":\"A\"}"), None, Some("{\"note\":\"x,y\"}")],
    )
    .await;

    let jsonl = execute_export(&store, "job_x1", "docs", "jsonl", T0)
        .await
        .unwrap();
    assert_eq!(jsonl.items, 3);
    let body = store
        .get_snapshot_body(&jsonl.artifact_snapshot_id)
        .await
        .unwrap()
        .expect("artifact bytes");
    let text = String::from_utf8_lossy(&body);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3);
    let first: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(first["url"], "https://example.com/p0");
    assert_eq!(first["payload"]["title"], "A");
    let second: serde_json::Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(second["payload"], serde_json::Value::Null);

    let csv = execute_export(&store, "job_x2", "docs", "csv", T0)
        .await
        .unwrap();
    let body = store
        .get_snapshot_body(&csv.artifact_snapshot_id)
        .await
        .unwrap()
        .expect("csv bytes");
    let text = String::from_utf8_lossy(&body);
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("url,snapshot_id,payload_json"));
    assert_eq!(lines.count(), 3);
    assert!(
        text.contains("\"{\"\"note\"\":\"\"x,y\"\"}\"") || text.contains("\"{\"note\":\"x,y\"}")
    );
    cleanup(&db);
}

#[tokio::test]
async fn parquet_magic_and_row_count() {
    let db = temp_db("parquet");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    seed(&store, "docs", &[Some("{\"a\":1}"), Some("{\"a\":2}")]).await;

    let outcome = execute_export(&store, "job_p1", "docs", "parquet", T0)
        .await
        .unwrap();
    assert_eq!(outcome.items, 2);
    let body = store
        .get_snapshot_body(&outcome.artifact_snapshot_id)
        .await
        .unwrap()
        .expect("parquet bytes");
    assert_eq!(&body[..4], b"PAR1");
    assert_eq!(&body[body.len() - 4..], b"PAR1");
    use parquet::file::reader::{FileReader, SerializedFileReader};
    // SerializedFileReader needs a ChunkReader (File qualifies; Cursor does not in 60.2).
    let tmp = std::env::temp_dir().join(format!("nyx-export-test-{}.parquet", std::process::id()));
    std::fs::write(&tmp, &body).unwrap();
    let file = std::fs::File::open(&tmp).unwrap();
    let reader = SerializedFileReader::new(file).unwrap();
    let _ = std::fs::remove_file(&tmp);
    assert_eq!(reader.metadata().file_metadata().num_rows(), 2);
    cleanup(&db);
}

#[tokio::test]
async fn secret_payload_quarantines_export_and_fails_job() {
    let db = temp_db("quarantine");
    let store = Arc::new(Store::connect(&db).await.unwrap());
    store.init_schema().await.unwrap();
    let secret = format!("{{\"key\":\"nyx_{}\"}}", "a".repeat(64));
    seed(&store, "docs", &[Some(&secret)]).await;

    // Direct executor: quarantined, no artifact row written.
    let err = execute_export(&*store, "job_q1", "docs", "jsonl", T0)
        .await
        .unwrap_err();
    match err {
        ExportError::Quarantined { pattern, .. } => {
            assert_eq!(pattern, "nyx_bearer_token");
        }
        other => panic!("expected quarantine, got {other:?}"),
    }

    // Through JobService: job fails with export_quarantined recorded.
    let auth = Arc::new(PrincipalService::new(Arc::clone(&store)));
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    let agent = auth
        .create_principal(
            &CreatePrincipalRequest {
                name: "exporter".into(),
                kind: PrincipalKind::Agent,
                scopes: vec!["job".into()],
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    let agent = auth.authenticate(&agent.api_key, T0).await.unwrap();
    let jobs = JobService::new(Arc::clone(&store), auth);
    let status = jobs
        .submit(
            "dataset.export",
            serde_json::json!({"dataset": "docs", "format": "jsonl"}),
            None,
            &agent,
            Some("docs"),
            T0,
        )
        .await
        .unwrap();
    // Drain the older seed crawl job first (oldest-claim order).
    let mut executed_opt = None;
    for _ in 0..10 {
        let e = jobs
            .run_worker_once("worker-1", &WorkerConfig::default(), T0)
            .await
            .unwrap()
            .expect("claimed");
        if e.job_id == status.id {
            executed_opt = Some(e);
            break;
        }
    }
    let executed = executed_opt.expect("export job executed");
    assert_eq!(executed.job_id, status.id);
    assert_eq!(
        executed.outcome,
        JobOutcome::Failed {
            error_kind: "export_quarantined".into()
        }
    );
    let events = store.list_job_events(&status.id, 0, 10).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.payload.contains("export_quarantined")),
        "failed event must record the quarantine kind: {events:?}"
    );
    cleanup(&db);
}

#[tokio::test]
async fn escaped_secret_payload_quarantines_export() {
    let db = temp_db("escape");
    let store = Arc::new(Store::connect(&db).await.unwrap());
    store.init_schema().await.unwrap();
    // \u006e is 'n': the raw stored payload contains no "nyx_"
    // substring, but export re-serialisation would emit the decoded
    // bearer token literally. The decoded scan must quarantine (§5).
    let escaped = format!("{{\"key\":\"\\u006exyx_{}\"}}", "b".repeat(64));
    seed(&store, "docs", &[Some(&escaped)]).await;
    let err = execute_export(&*store, "job_qesc", "docs", "jsonl", T0)
        .await
        .unwrap_err();
    match err {
        ExportError::Quarantined { pattern, .. } => {
            assert_eq!(pattern, "nyx_bearer_token");
        }
        other => panic!("expected quarantine, got {other:?}"),
    }
    cleanup(&db);
}
