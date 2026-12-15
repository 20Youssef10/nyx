//! Batch 1 jobs service tests: submit→execute crawl, idempotent replay,
//! cancel-before-claim, scheduler tick exactly-once (loopback fixture).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use nyx_auth::PrincipalService;
use nyx_fetch::{FetchOptions, PrivateHostGrant};
use nyx_iface::{Budget, CreatePrincipalRequest, Principal, PrincipalKind};
use nyx_jobs::{JobOutcome, JobService, WorkerConfig};
use nyx_store::{ScheduleRecord, Store};

const T0: i64 = 1_782_000_000;

type Hits = Arc<Mutex<HashMap<String, i64>>>;

fn page(title: &str, links: &[&str]) -> String {
    let anchors: Vec<String> = links
        .iter()
        .map(|href| format!("<a href=\"{href}\">{href}</a>"))
        .collect();
    format!(
        "<html><head><title>{title}</title></head><body><main><h1>{title}</h1>\
         <p>Body text for {title} with enough words to extract.</p>{}</main></body></html>",
        anchors.join(" ")
    )
}

fn serve_site() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits: Hits = Arc::new(Mutex::new(HashMap::new()));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let hits = Arc::clone(&hits);
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let clean = path.split('?').next().unwrap_or("/").to_string();
                *hits.lock().unwrap().entry(clean.clone()).or_insert(0) += 1;
                let body = match clean.as_str() {
                    "/robots.txt" => "User-agent: *\nAllow: /\n".to_string(),
                    "/" => page("Home", &["/a", "/b"]),
                    "/a" => page("Page A", &[]),
                    "/b" => page("Page B", &[]),
                    _ => "not found".to_string(),
                };
                let status = if body == "not found" { 404 } else { 200 };
                let response = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-jobs-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup(db: &Path) {
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

fn worker_cfg() -> WorkerConfig {
    WorkerConfig {
        lease_ttl_secs: 300,
        scheduler_lease_ttl_secs: 60,
        workers: 1,
        politeness_delay_secs: 0,
        fetch: FetchOptions {
            private_grants: vec![PrivateHostGrant {
                hosts: vec!["127.0.0.1".to_string()],
                reason: "loopback jobs fixture".to_string(),
            }],
            ..FetchOptions::default()
        },
    }
}

async fn setup(
    tag: &str,
) -> (
    Arc<Store>,
    Arc<PrincipalService<Store>>,
    JobService,
    PathBuf,
) {
    let db = temp_db(tag);
    let store = Arc::new(Store::connect(&db).await.unwrap());
    store.init_schema().await.unwrap();
    let auth = Arc::new(PrincipalService::new(Arc::clone(&store)));
    let jobs = JobService::new(Arc::clone(&store), Arc::clone(&auth));
    (store, auth, jobs, db)
}

async fn agent(auth: &PrincipalService<Store>, name: &str) -> Principal {
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    let created = auth
        .create_principal(
            &CreatePrincipalRequest {
                name: name.into(),
                kind: PrincipalKind::Agent,
                scopes: vec!["job".into(), "crawl".into()],
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    auth.authenticate(&created.api_key, T0).await.unwrap()
}

#[tokio::test]
async fn submit_crawl_executes_and_writes_dataset() {
    let (store, auth, jobs, db) = setup("exec").await;
    let base = serve_site();
    let agent = agent(&auth, "worker-agent").await;
    let spec = serde_json::json!({
        "seeds": [format!("{base}/")],
        "max_pages": 3,
        "depth": 1,
    });
    let status = jobs
        .submit(
            "crawl",
            spec,
            Some("key-exec-1".into()),
            &agent,
            Some("docs"),
            T0,
        )
        .await
        .unwrap();
    assert_eq!(status.state, nyx_iface::JobState::Queued);
    assert_eq!(status.spec["seeds"][0], format!("{base}/"));

    // Idempotent resubmit returns the same job.
    let replay = jobs
        .submit(
            "crawl",
            serde_json::json!({"seeds": []}),
            Some("key-exec-1".into()),
            &agent,
            None,
            T0,
        )
        .await
        .unwrap();
    assert_eq!(replay.id, status.id);

    let cfg = worker_cfg();
    let executed = jobs
        .run_worker_once("worker-1", &cfg, T0)
        .await
        .unwrap()
        .expect("job claimed");
    assert_eq!(executed.job_id, status.id);
    match executed.outcome {
        JobOutcome::Completed {
            pages_done,
            dataset_items,
            ..
        } => {
            assert_eq!(pages_done, 3);
            assert_eq!(dataset_items, 3);
        }
        other => panic!("expected Completed, got {other:?}"),
    }
    let done = jobs.get(&status.id).await.unwrap().unwrap();
    assert_eq!(done.state, nyx_iface::JobState::Completed);
    assert_eq!(done.stats.pages, 3);
    assert_eq!(
        store.dataset_count_for(&status.id, "docs").await.unwrap(),
        3
    );
    let ds = store
        .get_dataset_by_name("docs")
        .await
        .unwrap()
        .expect("dataset entity");
    assert_eq!(ds.item_count, 3);
    cleanup(&db);
}

#[tokio::test]
async fn cancel_queued_prevents_claim() {
    let (_store, auth, jobs, db) = setup("cancel").await;
    let agent = agent(&auth, "cancel-agent").await;
    let status = jobs
        .submit(
            "crawl",
            serde_json::json!({"seeds": ["https://example.com/"]}),
            None,
            &agent,
            None,
            T0,
        )
        .await
        .unwrap();
    assert!(jobs.cancel(&status.id, &agent, T0).await.unwrap());
    let cfg = worker_cfg();
    let none = jobs.run_worker_once("worker-1", &cfg, T0).await.unwrap();
    assert!(none.is_none(), "canceled job must not be claimed");
    let after = jobs.get(&status.id).await.unwrap().unwrap();
    assert_eq!(after.state, nyx_iface::JobState::Canceled);
    cleanup(&db);
}

#[tokio::test]
async fn unsupported_op_fails_with_configuration_required() {
    let (_store, auth, jobs, db) = setup("unsupported").await;
    let agent = agent(&auth, "ops-agent").await;
    let status = jobs
        .submit(
            "dataset.reprocess",
            serde_json::json!({}),
            None,
            &agent,
            None,
            T0,
        )
        .await
        .unwrap();
    let cfg = worker_cfg();
    let executed = jobs
        .run_worker_once("worker-1", &cfg, T0)
        .await
        .unwrap()
        .expect("claimed");
    assert_eq!(
        executed.outcome,
        JobOutcome::Failed {
            error_kind: "configuration_required".into()
        }
    );
    let after = jobs.get(&status.id).await.unwrap().unwrap();
    assert_eq!(after.state, nyx_iface::JobState::Failed);
    cleanup(&db);
}

#[tokio::test]
async fn scheduler_tick_fires_exactly_once_per_due_schedule() {
    let (store, auth, jobs, db) = setup("sched").await;
    let _owner = auth.bootstrap_owner(T0).await.unwrap();
    // Cron schedule due in the past (fires at T0) + legacy interval row.
    store
        .create_schedule_full(&ScheduleRecord {
            id: "sch_cron".into(),
            op: "crawl".into(),
            spec: "{\"seeds\":[\"https://example.com/\"]}".into(),
            cron_expr: Some("0 9 * * *".into()),
            every_seconds: None,
            dataset: None,
            enabled: true,
            next_due: T0 - 3600,
            created_at: T0,
        })
        .await
        .unwrap();
    store
        .create_schedule("sch_int", "crawl", "{}", 600, T0 - 1200)
        .await
        .unwrap();

    let cfg = worker_cfg();
    let fired = jobs.tick("serve-1", &cfg, T0).await.unwrap();
    assert_eq!(fired.len(), 2, "one job per due schedule: {fired:?}");
    // Second tick at the same instant: nothing new due.
    let fired2 = jobs.tick("serve-1", &cfg, T0).await.unwrap();
    assert!(fired2.is_empty(), "second tick must not refire: {fired2:?}");
    // Jobs listed: exactly the two fired, both queued.
    let listed = jobs.list(10, Some("queued")).await.unwrap();
    assert_eq!(listed.len(), 2);
    cleanup(&db);
}

#[tokio::test]
async fn worker_loop_bounded_iterations() {
    let (_store, auth, jobs, db) = setup("loop").await;
    let base = serve_site();
    let agent = agent(&auth, "loop-agent").await;
    jobs.submit(
        "scrape.batch",
        serde_json::json!({"urls": [format!("{base}/a")]}),
        None,
        &agent,
        Some("batch"),
        T0,
    )
    .await
    .unwrap();
    let cfg = worker_cfg();
    let cancel = Arc::new(tokio::sync::Notify::new());
    let iterations = jobs
        .run_worker_loop("worker-1", &cfg, cancel, Some(1))
        .await
        .unwrap();
    assert_eq!(iterations, 1);
    let listed = jobs.list(10, Some("completed")).await.unwrap();
    assert_eq!(listed.len(), 1);
    cleanup(&db);
}
