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
    JobService<Store>,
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
        .submit("crawl", spec, Some("key-exec-1"), &agent, Some("docs"), T0)
        .await
        .unwrap();
    assert_eq!(status.state, nyx_iface::JobState::Queued);
    assert_eq!(status.spec["seeds"][0], format!("{base}/"));

    // Idempotent resubmit returns the same job.
    let replay = jobs
        .submit(
            "crawl",
            serde_json::json!({"seeds": []}),
            Some("key-exec-1"),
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
        .submit("monitor.run", serde_json::json!({}), None, &agent, None, T0)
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
            created_by: None,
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

async fn capped_agent(auth: &PrincipalService<Store>, name: &str, max_pages: u64) -> Principal {
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    let created = auth
        .create_principal(
            &CreatePrincipalRequest {
                name: name.into(),
                kind: PrincipalKind::Agent,
                scopes: vec!["job".into(), "crawl".into(), "net:private".into()],
                budget: Budget {
                    max_pages_per_day: Some(max_pages),
                    max_requests_per_day: None,
                    llm_calls_per_day: None,
                    llm_tokens_per_day: None,
                },
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    auth.authenticate(&created.api_key, T0).await.unwrap()
}

#[tokio::test]
async fn budget_reservation_contention_and_reconcile() {
    let (_store, auth, jobs, db) = setup("budget1").await;
    let base = serve_site();
    let agent = capped_agent(&auth, "capped-a", 5).await;
    let spec = |pages: u64| serde_json::json!({"seeds": [format!("{base}/")], "max_pages": pages, "depth": 1});
    let _first = jobs
        .submit("crawl", spec(3), None, &agent, Some("bud1"), T0)
        .await
        .expect("first submit holds 3 of 5");
    // Concurrent submit contends on the hold before anything ran.
    assert!(
        jobs.submit("crawl", spec(3), None, &agent, Some("bud2"), T0)
            .await
            .is_err(),
        "3 held + 3 > cap 5 must reject"
    );
    let executed = jobs
        .run_worker_once("w1", &worker_cfg(), T0)
        .await
        .unwrap()
        .expect("first job claimed");
    assert!(
        matches!(
            executed.outcome,
            JobOutcome::Completed { pages_done: 3, .. }
        ),
        "expected completion with 3 pages, got {:?}",
        executed.outcome
    );
    // Reconciled to actuals (3): another 3 still exceeds, 2 fits.
    assert!(jobs
        .submit("crawl", spec(3), None, &agent, Some("bud3"), T0)
        .await
        .is_err());
    let _second = jobs
        .submit("crawl", spec(2), None, &agent, Some("bud4"), T0)
        .await
        .expect("3 used + 2 held <= 5");
    let status = auth.check_budget(&agent, 0, 0, T0).await.unwrap();
    assert_eq!(status.pages_used, 5, "3 actual + 2 held");
    cleanup(&db);
}

#[tokio::test]
async fn budget_cancel_releases_reservation() {
    let (_store, auth, jobs, db) = setup("budget2").await;
    let base = serve_site();
    let agent = capped_agent(&auth, "capped-b", 5).await;
    let spec = |pages: u64| serde_json::json!({"seeds": [format!("{base}/")], "max_pages": pages, "depth": 1});
    let held = jobs
        .submit("crawl", spec(5), None, &agent, Some("budc"), T0)
        .await
        .expect("hold 5 of 5");
    assert!(jobs
        .submit("crawl", spec(1), None, &agent, None, T0)
        .await
        .is_err());
    assert!(jobs.cancel(&held.id, &agent, T0).await.unwrap());
    let status = auth.check_budget(&agent, 0, 0, T0).await.unwrap();
    assert_eq!(status.pages_used, 0, "cancel releases the hold");
    jobs.submit("crawl", spec(5), None, &agent, None, T0)
        .await
        .expect("fits again after release");
    cleanup(&db);
}

#[tokio::test]
async fn revoked_principal_claim_fails_without_executing() {
    let (store, auth, jobs, db) = setup("budget3").await;
    let base = serve_site();
    let agent = capped_agent(&auth, "capped-c", 5).await;
    let status = jobs
        .submit(
            "crawl",
            serde_json::json!({"seeds": [format!("{base}/")], "max_pages": 3, "depth": 1}),
            None,
            &agent,
            Some("revdocs"),
            T0,
        )
        .await
        .expect("queued under hold");
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    assert!(auth.revoke_principal(&owner, &agent.id, T0).await.unwrap());

    let executed = jobs
        .run_worker_once("w1", &worker_cfg(), T0)
        .await
        .unwrap()
        .expect("job claimed");
    match executed.outcome {
        JobOutcome::Failed { error_kind } => assert_eq!(error_kind, "authz_revoked"),
        other => panic!("expected authz_revoked failure, got {other:?}"),
    }
    let done = jobs.get(&status.id).await.unwrap().unwrap();
    assert_eq!(done.state, nyx_iface::JobState::Failed);
    assert_eq!(
        store
            .dataset_count_for(&status.id, "revdocs")
            .await
            .unwrap(),
        0,
        "revoked principal's job must not execute (no fetches, no items)"
    );
    let events = store.list_job_events(&status.id, 0, 20).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.kind == "failed" && e.payload.contains("authz_revoked")),
        "recorded authz failure event: {events:?}"
    );
    let usage = auth.check_budget(&agent, 0, 0, T0).await.unwrap();
    assert_eq!(usage.pages_used, 0, "hold released at claim-reject");
    cleanup(&db);
}

#[tokio::test]
async fn over_budget_claim_fails_without_executing() {
    let (store, auth, jobs, db) = setup("budget4").await;
    let base = serve_site();
    let agent = capped_agent(&auth, "capped-d", 5).await;
    let status = jobs
        .submit(
            "crawl",
            serde_json::json!({"seeds": [format!("{base}/")], "max_pages": 1, "depth": 1}),
            None,
            &agent,
            Some("overdocs"),
            T0,
        )
        .await
        .unwrap();
    // Other actuals landed meanwhile: usage now far over the cap.
    auth.record_usage(&agent.id, 100, 0, T0).await.unwrap();
    let executed = jobs
        .run_worker_once("w1", &worker_cfg(), T0)
        .await
        .unwrap()
        .expect("job claimed");
    match executed.outcome {
        JobOutcome::Failed { error_kind } => assert_eq!(error_kind, "budget_exceeded"),
        other => panic!("expected budget_exceeded failure, got {other:?}"),
    }
    assert_eq!(
        store
            .dataset_count_for(&status.id, "overdocs")
            .await
            .unwrap(),
        0,
        "over-budget job must not execute"
    );
    cleanup(&db);
}

#[tokio::test]
async fn tick_skips_over_budget_and_revoked_creators() {
    let (store, auth, jobs, db) = setup("tickbudget").await;
    let over = capped_agent(&auth, "tick-over", 2).await;
    let revoked = capped_agent(&auth, "tick-revoked", 100).await;
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    assert!(auth
        .revoke_principal(&owner, &revoked.id, T0)
        .await
        .unwrap());

    store
        .create_schedule_full(&ScheduleRecord {
            id: "sch_over".into(),
            op: "crawl".into(),
            spec: "{\"seeds\":[\"https://example.com/\"],\"max_pages\":99}".into(),
            cron_expr: Some("* * * * *".into()),
            every_seconds: None,
            dataset: None,
            enabled: true,
            next_due: T0 - 60,
            created_at: T0,
            created_by: Some(over.id.clone()),
        })
        .await
        .unwrap();
    store
        .create_schedule_full(&ScheduleRecord {
            id: "sch_revoked".into(),
            op: "crawl".into(),
            spec: "{\"seeds\":[\"https://example.com/\"]}".into(),
            cron_expr: Some("* * * * *".into()),
            every_seconds: None,
            dataset: None,
            enabled: true,
            next_due: T0 - 60,
            created_at: T0,
            created_by: Some(revoked.id.clone()),
        })
        .await
        .unwrap();

    let cfg = worker_cfg();
    let fired = jobs.tick("serve-1", &cfg, T0).await.unwrap();
    assert!(
        fired.is_empty(),
        "over-budget and revoked creators must not fire: {fired:?}"
    );
    let audit = store.list_audit(50).await.unwrap();
    assert!(
        audit
            .iter()
            .any(|r| r.action == "schedule.fire_budget_exceeded" && r.target == "sch_over"),
        "budget skip audited: {audit:?}"
    );
    assert!(
        audit
            .iter()
            .any(|r| r.action == "schedule.fire_revoked" && r.target == "sch_revoked"),
        "revoked skip audited: {audit:?}"
    );
    let usage = auth.check_budget(&over, 0, 0, T0).await.unwrap();
    assert_eq!(usage.pages_used, 0, "rejected reservation records nothing");
    cleanup(&db);
}

#[tokio::test]
async fn declared_low_max_pages_cannot_under_reserve() {
    // R2: 3 seeds with declared max_pages=1 must reserve the seed
    // floor (3), not the declared 1 — a second 3-page submit then
    // exceeds the cap of 5 instead of sneaking under it.
    let (_store, auth, jobs, db) = setup("budget-low").await;
    let base = serve_site();
    let agent = capped_agent(&auth, "capped-low", 5).await;
    jobs.submit(
        "crawl",
        serde_json::json!({
            "seeds": [format!("{base}/"), format!("{base}/a"), format!("{base}/b")],
            "max_pages": 1,
            "depth": 1,
        }),
        None,
        &agent,
        Some("low1"),
        T0,
    )
    .await
    .expect("seed floor 3 fits cap 5");
    let status = auth.check_budget(&agent, 0, 0, T0).await.unwrap();
    assert_eq!(
        status.pages_used, 3,
        "hold is the seed floor, not declared 1"
    );
    assert!(
        jobs.submit(
            "crawl",
            serde_json::json!({
                "seeds": [format!("{base}/")],
                "max_pages": 3,
                "depth": 1,
            }),
            None,
            &agent,
            Some("low2"),
            T0,
        )
        .await
        .is_err(),
        "3 held (floor) + 3 > cap 5 must reject"
    );
    cleanup(&db);
}

#[tokio::test]
async fn declared_high_max_pages_clipped_at_spec_ceiling() {
    // R2: depth 0 over 1 seed with declared max_pages=500 can only
    // ever fetch 1 page; the reservation clips to that ceiling (1)
    // instead of denying the submit for a fictional 500-page hold.
    let (_store, auth, jobs, db) = setup("budget-high").await;
    let base = serve_site();
    let agent = capped_agent(&auth, "capped-high", 5).await;
    let spec = |seed: &str| {
        serde_json::json!({
            "seeds": [format!("{base}/{seed}")],
            "max_pages": 500,
            "depth": 0,
        })
    };
    jobs.submit("crawl", spec("a"), None, &agent, Some("high1"), T0)
        .await
        .expect("ceiling-clipped hold of 1 fits cap 5");
    let status = auth.check_budget(&agent, 0, 0, T0).await.unwrap();
    assert_eq!(status.pages_used, 1, "depth-0 ceiling is the single seed");
    jobs.submit("crawl", spec("b"), None, &agent, Some("high2"), T0)
        .await
        .expect("second clipped hold also fits");
    let status = auth.check_budget(&agent, 0, 0, T0).await.unwrap();
    assert_eq!(status.pages_used, 2, "two clipped holds of 1");
    cleanup(&db);
}

#[tokio::test]
async fn failed_job_records_actual_usage_incurred() {
    // R2 failure path: work already incurred (frontier pages done
    // before the failure) stays charged; only the unspent remainder
    // of the hold is released. Fabricate 2 done frontier pages for
    // a held crawl job, revoke the principal, and drive the claim
    // into its rejection path.
    let (store, auth, jobs, db) = setup("budget-fail").await;
    let base = serve_site();
    let agent = capped_agent(&auth, "capped-fail", 5).await;
    let status = jobs
        .submit(
            "crawl",
            serde_json::json!({
                "seeds": [format!("{base}/")],
                "max_pages": 3,
                "depth": 1,
            }),
            None,
            &agent,
            Some("faillogs"),
            T0,
        )
        .await
        .expect("queued under hold of 3");
    // Incurred work: two frontier pages completed before the failure.
    store
        .enqueue_frontier(
            &status.id,
            &[format!("{base}/a"), format!("{base}/b")],
            0,
            T0,
        )
        .await
        .unwrap();
    for _ in 0..2 {
        let claim = store
            .claim_frontier(&status.id, "fabricator", 300, T0)
            .await
            .unwrap()
            .expect("frontier page claimable");
        assert!(store
            .complete_frontier(
                &claim,
                "fabricator",
                &nyx_store::FrontierOutcome::Success {
                    status: 200,
                    final_url: claim.url.clone(),
                    snapshot_id: None,
                    simhash: 0,
                },
                T0,
            )
            .await
            .unwrap());
    }
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    assert!(auth.revoke_principal(&owner, &agent.id, T0).await.unwrap());

    let executed = jobs
        .run_worker_once("w1", &worker_cfg(), T0)
        .await
        .unwrap()
        .expect("job claimed");
    match executed.outcome {
        JobOutcome::Failed { error_kind } => assert_eq!(error_kind, "authz_revoked"),
        other => panic!("expected authz_revoked failure, got {other:?}"),
    }
    let usage = auth.check_budget(&agent, 0, 0, T0).await.unwrap();
    assert_eq!(
        usage.pages_used, 2,
        "failed job keeps actuals incurred (2 done), releasing only the unspent hold"
    );
    cleanup(&db);
}
