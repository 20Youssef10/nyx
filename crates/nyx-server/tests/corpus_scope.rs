//! §6 corpus scoping (REST side): recall, dataset items, and export
//! artefact downloads are scoped to the caller's own corpus — jobs
//! they submitted — with owner-kind principals seeing everything.
//! Agent B must not see agent A's snapshots, items, or artefacts
//! (empty/404, never forbidden-leak).

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use nyx_fetch::FetchOptions;
use nyx_iface::{Budget, CreatePrincipalRequest, Principal, PrincipalKind};
use nyx_jobs::WorkerConfig;
use nyx_server::{router_with_state, state_for_with_options, AppState};
use nyx_store::StateStore as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

const T0: i64 = 1_782_000_000;

fn page(title: &str, body: &str, links: &[&str]) -> String {
    let anchors: Vec<String> = links
        .iter()
        .map(|h| format!("<a href=\"{h}\">{h}</a>"))
        .collect();
    format!(
        "<html><head><title>{title}</title></head><body><main><h1>{title}</h1><p>{body}</p>{}</main></body></html>",
        anchors.join(" ")
    )
}

fn serve_site() -> String {
    serve_site_with(
        "welcome words",
        "the quixotic zephyr danced over quiet harbors",
        "mundane quarterly ledgers",
    )
}

fn serve_site_b() -> String {
    // Distinct page bodies on every route -> distinct
    // content-addressed snapshots, so the two principals' corpora
    // are snapshot-disjoint.
    serve_site_with(
        "greetings traveler",
        "a zebra xylophone unfurled bright banners",
        "busy harbor traffic report",
    )
}

fn serve_site_with(home_body: &str, alpha_body: &str, beta_body: &str) -> String {
    let home_body = home_body.to_string();
    let alpha_body = alpha_body.to_string();
    let beta_body = beta_body.to_string();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let home_body = home_body.clone();
            let alpha_body = alpha_body.clone();
            let beta_body = beta_body.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let clean = path.split('?').next().unwrap_or("/").to_string();
                let body = match clean.as_str() {
                    "/robots.txt" => "User-agent: *\nAllow: /\n".to_string(),
                    "/" => page("Home", &home_body, &["/a", "/b"]),
                    "/a" => page("Alpha", &alpha_body, &[]),
                    "/b" => page("Beta", &beta_body, &[]),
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
    let dir = std::env::temp_dir().join(format!("nyx-corpus-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

async fn call(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
    bearer: Option<&str>,
) -> (StatusCode, Vec<u8>) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1");
    if let Some(b) = bearer {
        builder = builder.header("authorization", format!("Bearer {b}"));
    }
    let request = if let Some(v) = &body {
        builder = builder.header("content-type", "application/json");
        builder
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
        .unwrap()
        .to_vec();
    (status, bytes)
}

async fn json_call(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
    bearer: Option<&str>,
) -> (StatusCode, Value) {
    let (status, bytes) = call(state, method, uri, body, bearer).await;
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn make_agent(state: &AppState, name: &str, scopes: &[&str]) -> (Principal, String) {
    let owner = state.auth.bootstrap_owner(T0).await.unwrap();
    let created = state
        .auth
        .create_principal(
            &CreatePrincipalRequest {
                name: name.to_string(),
                kind: PrincipalKind::Agent,
                scopes: scopes.iter().map(|s| s.to_string()).collect(),
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    let principal = state.auth.authenticate(&created.api_key, T0).await.unwrap();
    (principal, created.api_key)
}

async fn drain(state: &AppState) {
    let cfg = WorkerConfig {
        politeness_delay_secs: 0,
        workers: 1,
        ..Default::default()
    };
    for _ in 0..32 {
        match state
            .jobs
            .run_worker_once("corpus-scope-worker", &cfg, nyx_store::now_unix())
            .await
        {
            Ok(Some(_)) => continue,
            Ok(None) => return,
            Err(e) => panic!("worker: {e}"),
        }
    }
    panic!("jobs did not drain");
}

async fn crawl_as(state: &AppState, key: &str, fixture: &str, dataset: &str) -> String {
    let (status, v) = json_call(
        state,
        "POST",
        "/v1/crawl",
        Some(json!({"spec": {"seeds": [format!("{fixture}/")], "max_pages": 10, "depth": 1, "dataset": dataset}})),
        Some(key),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "crawl submit: {v}");
    let job_id = v["job"]["id"].as_str().expect("job id").to_string();
    drain(state).await;
    let (status, job) =
        json_call(state, "GET", &format!("/v1/jobs/{job_id}"), None, Some(key)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(job["state"], json!("completed"), "job: {job}");
    job_id
}

async fn recall_hits(state: &AppState, bearer: Option<&str>, query: &str) -> Vec<Value> {
    let (status, v) = json_call(
        state,
        "GET",
        &format!("/v1/recall?query={query}"),
        None,
        bearer,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "recall: {v}");
    v["data"].as_array().cloned().unwrap_or_default()
}

#[tokio::test]
async fn corpus_scoped_recall_items_and_artifact() {
    let fixture = serve_site();
    let db = temp_db("main");
    // Implicit owner enabled for the owner-leg recall (loopback Host
    // is sent by the call helper).
    let state = state_for_with_options(&db, true, FetchOptions::default())
        .await
        .unwrap();
    let (_pa, key_a) = make_agent(
        &state,
        "corpus-a",
        &["job", "dataset", "dataset:export", "net:private"],
    )
    .await;
    let (_pb, key_b) = make_agent(
        &state,
        "corpus-b",
        &["job", "dataset", "dataset:export", "net:private"],
    )
    .await;

    let fixture_b = serve_site_b();
    crawl_as(&state, &key_a, &fixture, "corp-a").await;
    crawl_as(&state, &key_b, &fixture_b, "corp-b").await;

    let snaps = |items: Vec<nyx_store::DatasetItemRecord>| -> HashSet<String> {
        items.iter().map(|i| i.snapshot_id.clone()).collect()
    };
    let items_a = state
        .store
        .list_dataset_items_page("corp-a", None, 50)
        .await
        .unwrap();
    let items_b = state
        .store
        .list_dataset_items_page("corp-b", None, 50)
        .await
        .unwrap();
    let snaps_a = snaps(items_a);
    let snaps_b = snaps(items_b);
    assert_eq!(snaps_a.len(), 3);
    assert!(snaps_a.is_disjoint(&snaps_b));

    // Recall: each agent sees only its own corpus.
    let hits_a = recall_hits(&state, Some(&key_a), "quixotic").await;
    assert!(!hits_a.is_empty(), "A recall must find its page");
    assert!(
        hits_a
            .iter()
            .all(|h| snaps_a.contains(h["snapshot_id"].as_str().unwrap_or(""))),
        "A recall leaked foreign snapshots: {hits_a:?}"
    );
    // B's corpus has no "quixotic" page: recall must be empty, and
    // B's own marker resolves inside snaps_b only.
    let hits_b = recall_hits(&state, Some(&key_b), "quixotic").await;
    assert!(
        hits_b.is_empty(),
        "B recall must not see A's corpus: {hits_b:?}"
    );
    let hits_b_own = recall_hits(&state, Some(&key_b), "xylophone").await;
    assert!(!hits_b_own.is_empty(), "B recall finds its own page");
    assert!(
        hits_b_own
            .iter()
            .all(|h| snaps_b.contains(h["snapshot_id"].as_str().unwrap_or(""))),
        "B recall leaked foreign snapshots: {hits_b_own:?}"
    );
    let hits_a_foreign = recall_hits(&state, Some(&key_a), "xylophone").await;
    assert!(
        hits_a_foreign.is_empty(),
        "A recall must not see B's corpus: {hits_a_foreign:?}"
    );

    // Owner (implicit, loopback Host) sees both corpora.
    let hits_owner = recall_hits(&state, None, "quixotic").await;
    assert!(
        hits_owner
            .iter()
            .any(|h| snaps_a.contains(h["snapshot_id"].as_str().unwrap_or(""))),
        "owner recall must find A's page: {hits_owner:?}"
    );
    let hits_owner_b = recall_hits(&state, None, "xylophone").await;
    assert!(
        hits_owner_b
            .iter()
            .any(|h| snaps_b.contains(h["snapshot_id"].as_str().unwrap_or(""))),
        "owner recall must find B's page: {hits_owner_b:?}"
    );

    // Dataset items: B sees none of A's; A sees its three.
    let (status, bytes) = call(
        &state,
        "GET",
        "/v1/datasets/corp-a/items",
        None,
        Some(&key_b),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        String::from_utf8_lossy(&bytes).trim().is_empty(),
        "B must see zero items of corp-a"
    );
    let (status, bytes) = call(
        &state,
        "GET",
        "/v1/datasets/corp-a/items",
        None,
        Some(&key_a),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let lines = String::from_utf8_lossy(&bytes)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count();
    assert_eq!(lines, 3, "A sees its three items");

    // Artefact ownership: A exports corp-a; B's download is 404.
    let (status, v) = json_call(
        &state,
        "POST",
        "/v1/datasets/corp-a/export",
        Some(json!({"format": "csv"})),
        Some(&key_a),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "export submit: {v}");
    let export_job = v["job"]["id"].as_str().expect("export job id").to_string();
    drain(&state).await;
    let (status_a, _) = call(
        &state,
        "GET",
        &format!("/v1/jobs/{export_job}/artifact"),
        None,
        Some(&key_a),
    )
    .await;
    assert_eq!(status_a, StatusCode::OK, "submitter downloads own artefact");
    let (status_b, _) = call(
        &state,
        "GET",
        &format!("/v1/jobs/{export_job}/artifact"),
        None,
        Some(&key_b),
    )
    .await;
    assert_eq!(
        status_b,
        StatusCode::NOT_FOUND,
        "foreign artefact download must be 404 (no leak)"
    );

    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}
