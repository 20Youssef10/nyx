//! Batch 2 agent-loop skeleton pack (hermetic, oneshot router):
//! Scenario A sync scrape, Scenario B job lifecycle via a spawned
//! worker loop, Scenario C auth negatives. Loopback fixture only —
//! the agent principal reaches it through the scoped `net:private`
//! grant path (no ambient test grants in state).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use nyx_auth::PrincipalService;
use nyx_fetch::FetchOptions;
use nyx_iface::{CreatePrincipalRequest, PrincipalKind};
use nyx_jobs::WorkerConfig;
use nyx_server::{router_with_state, state_for_with_options, AppState};
use nyx_store::Store;
use serde_json::{json, Value};
use tower::ServiceExt;

type Hits = Arc<Mutex<HashMap<String, i64>>>;

fn page(title: &str, links: &[&str]) -> String {
    let anchors: Vec<String> = links
        .iter()
        .map(|href| format!("<a href=\"{href}\">{href}</a>"))
        .collect();
    format!(
        "<html><head><title>{title}</title></head><body><main><h1>{title}</h1>\
         <p>AGENT-LOOP-FIXTURE-MARKER body text with enough words to extract.</p>{}</main></body></html>",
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
    let dir = std::env::temp_dir().join(format!(
        "nyx-agentloop-{tag}-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup(db: &Path) {
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

async fn call(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
    bearer: Option<&str>,
    idempotency_key: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(k) = bearer {
        builder = builder.header("authorization", format!("Bearer {k}"));
    }
    if let Some(k) = idempotency_key {
        builder = builder.header("idempotency-key", k);
    }
    let request = if let Some(v) = &body {
        builder
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(v).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let response = router_with_state(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn make_agent(
    auth: &PrincipalService<Store>,
    name: &str,
    scopes: &[&str],
    now: i64,
) -> String {
    let owner = auth.bootstrap_owner(now).await.unwrap();
    let created = auth
        .create_principal(
            &CreatePrincipalRequest {
                name: name.into(),
                kind: PrincipalKind::Agent,
                scopes: scopes.iter().map(|s| s.to_string()).collect(),
                budget: Default::default(),
            },
            &owner,
            now,
        )
        .await
        .unwrap();
    created.api_key
}

#[tokio::test]
async fn agent_loop_skeleton_scenarios_a_b_c() {
    let db = temp_db("skel");
    let now = nyx_store::now_unix();
    // No ambient loopback grants in state: the agent's net:private
    // scope (with audit) is the only path to the fixture host.
    let state = state_for_with_options(&db, false, FetchOptions::default())
        .await
        .unwrap();
    let base = serve_site();
    let agent_key = make_agent(
        &state.auth,
        "loop-agent",
        &["scrape", "job", "net:private"],
        now,
    )
    .await;
    let limited_key = make_agent(&state.auth, "limited-agent", &["scrape"], now).await;

    // --- Scenario C (negatives first; cheap) ---
    let (status, body) = call(
        &state,
        "POST",
        "/v1/scrape",
        Some(json!({"url": format!("{base}/")})),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "authn_failed");

    let (status, body) = call(
        &state,
        "POST",
        "/v1/scrape",
        Some(json!({"url": format!("{base}/")})),
        Some(&format!("nyx_{}", "0".repeat(64))),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "authn_failed");

    let (status, body) = call(
        &state,
        "POST",
        "/v1/crawl",
        Some(json!({"spec": {"seeds": [format!("{base}/")]}})),
        Some(&limited_key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "authz_scope_missing");

    // --- Scenario A (sync scrape) ---
    let (status, body) = call(
        &state,
        "POST",
        "/v1/scrape",
        Some(json!({
            "url": format!("{base}/"),
            "formats": ["markdown"],
            "render": "never"
        })),
        Some(&agent_key),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(body["markdown"]
        .as_str()
        .unwrap_or_default()
        .contains("AGENT-LOOP-FIXTURE-MARKER"));
    assert_eq!(body["source_trust"], "untrusted_web_content");
    assert!(body["usage"]["requests"].as_u64().unwrap_or(0) >= 1);
    assert!(body["snapshot_id"]
        .as_str()
        .unwrap_or_default()
        .starts_with("sha256:"));

    // --- Scenario B (job lifecycle with a real worker loop) ---
    let notify = Arc::new(tokio::sync::Notify::new());
    let worker_cfg = WorkerConfig {
        workers: 1,
        politeness_delay_secs: 0,
        fetch: FetchOptions {
            private_grants: vec![nyx_fetch::PrivateHostGrant {
                hosts: vec!["127.0.0.1".into()],
                reason: "skeleton worker loopback fixture".into(),
            }],
            ..FetchOptions::default()
        },
        ..WorkerConfig::default()
    };
    let worker = {
        let jobs = Arc::clone(&state.jobs);
        let notify = Arc::clone(&notify);
        let cfg = worker_cfg.clone();
        tokio::spawn(async move {
            let _ = jobs
                .run_worker_loop("skeleton-worker", &cfg, notify, None)
                .await;
        })
    };

    let (status, accepted) = call(
        &state,
        "POST",
        "/v1/crawl",
        Some(json!({"spec": {
            "seeds": [format!("{base}/")],
            "max_pages": 3,
            "depth": 1
        }})),
        Some(&agent_key),
        Some("skeleton-crawl-1"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "body: {accepted}");
    let job_id = accepted["job"]["id"].as_str().expect("job id").to_string();

    // Idempotent replay: same key returns the same job.
    let (status2, replayed) = call(
        &state,
        "POST",
        "/v1/crawl",
        Some(json!({"spec": {"seeds": [format!("{base}/")]}})),
        Some(&agent_key),
        Some("skeleton-crawl-1"),
    )
    .await;
    assert_eq!(status2, StatusCode::ACCEPTED);
    assert_eq!(replayed["job"]["id"], job_id);

    // Poll until completed (bounded).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut final_status = Value::Null;
    loop {
        let (s, body) = call(
            &state,
            "GET",
            &format!("/v1/jobs/{job_id}"),
            None,
            Some(&agent_key),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        final_status = body.clone();
        if body["state"] == "completed" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "job did not complete in time; last: {body}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(final_status["stats"]["pages"], 3);

    // Direct store read (fresh connection): page rows persisted.
    let reader = Store::connect(&db).await.unwrap();
    let urls = reader.sorted_page_urls(&job_id).await.unwrap();
    assert_eq!(urls.len(), 3, "page rows: {urls:?}");

    // Jobs list cursor walk: submit a second job, page with limit=1.
    let (status3, batch) = call(
        &state,
        "POST",
        "/v1/scrape/batch",
        Some(json!({"urls": [format!("{base}/a")], "dataset": "skel"})),
        Some(&agent_key),
        None,
    )
    .await;
    assert_eq!(status3, StatusCode::ACCEPTED, "body: {batch}");
    let (s, page1) = call(
        &state,
        "GET",
        "/v1/jobs?limit=1",
        None,
        Some(&agent_key),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let cursor = page1["next_cursor"]
        .as_str()
        .expect("next_cursor")
        .to_string();
    let (s, page2) = call(
        &state,
        "GET",
        &format!("/v1/jobs?limit=1&cursor={cursor}"),
        None,
        Some(&agent_key),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let id1 = page1["data"][0]["id"].clone();
    let id2 = page2["data"][0]["id"].clone();
    assert_ne!(id1, id2, "cursor walk must advance without overlap");

    notify.notify_waiters();
    worker.abort();
    cleanup(&db);
}
