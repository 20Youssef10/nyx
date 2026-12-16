//! Batch 7 REST tests: schedules CRUD + cron validation, principal
//! lifecycle (create → key use → list secrecy → revoke → 401), recall
//! over a seeded corpus.

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use nyx_server::{router_with_state, state_for, AppState};
use nyx_store::StateStore as _;
use serde_json::{json, Value};
use tower::ServiceExt;

const T0: i64 = 1_782_000_000;

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-b7rest-{tag}-{}-{nanos}", std::process::id()));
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
) -> (StatusCode, Vec<u8>) {
    // Implicit-owner gate (F2-01) requires a loopback Host header.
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

#[tokio::test]
async fn schedules_crud_round_trip_and_cron_validation() {
    let db = temp_db("sched");
    // Implicit-owner loopback state: no bearer needed.
    let state = state_for(&db, true).await.unwrap();

    let (status, created) = json_call(
        &state,
        "POST",
        "/v1/schedules",
        Some(json!({
            "op": "crawl",
            "spec": {"seeds": ["https://example.com/"]},
            "cron": "*/5 * * * *",
            "dataset": "sched7",
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create: {created}");
    let id = created["id"].as_str().expect("schedule id").to_string();
    assert_eq!(created["op"], json!("crawl"));
    assert_eq!(created["cron"], json!("*/5 * * * *"));
    assert_eq!(created["dataset"], json!("sched7"));
    assert!(
        created["next_due"].is_string(),
        "next_due present: {created}"
    );

    let (status, bad) = json_call(
        &state,
        "POST",
        "/v1/schedules",
        Some(json!({"op": "crawl", "spec": {}, "cron": "not-a-cron"})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bad cron: {bad}");
    assert_eq!(bad["error"]["code"], json!("invalid_request"));

    let (status, listed) = json_call(&state, "GET", "/v1/schedules", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let arr = listed.as_array().expect("schedule list array");
    assert!(
        arr.iter().any(|s| s["id"] == json!(id)),
        "created schedule listed"
    );

    let (status, _) = json_call(&state, "DELETE", &format!("/v1/schedules/{id}"), None, None).await;
    assert_eq!(status, StatusCode::OK);

    let (status, listed) = json_call(&state, "GET", "/v1/schedules", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let arr = listed.as_array().expect("schedule list array");
    assert!(
        !arr.iter().any(|s| s["id"] == json!(id)),
        "deleted schedule gone"
    );

    let (status, _) = json_call(&state, "DELETE", &format!("/v1/schedules/{id}"), None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "second delete 404s");

    cleanup(&db);
}

#[tokio::test]
async fn principal_lifecycle_key_lifecycle_and_secrecy() {
    let db = temp_db("princ");
    let state = state_for(&db, true).await.unwrap();

    let (status, created) = json_call(
        &state,
        "POST",
        "/v1/principals",
        Some(json!({
            "name": "agent7",
            "kind": "agent",
            "scopes": ["job", "scrape"],
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create: {created}");
    let api_key = created["api_key"]
        .as_str()
        .expect("one-time api_key present at creation")
        .to_string();
    assert!(api_key.starts_with("nyx_"));
    let pid = created["principal"]["id"]
        .as_str()
        .expect("principal id")
        .to_string();
    assert_eq!(created["principal"]["name"], json!("agent7"));

    // Key works (job-scoped route).
    let (status, _) = json_call(&state, "GET", "/v1/jobs", None, Some(&api_key)).await;
    assert_eq!(status, StatusCode::OK);

    // List never leaks key material (name or value).
    let (status, bytes) = call(&state, "GET", "/v1/principals", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        !text.contains("api_key"),
        "list must not carry api_key: {text}"
    );
    assert!(
        !text.contains(&api_key),
        "list must not carry the key value"
    );
    assert!(
        !text.contains("api_key_hash"),
        "list must not carry key hashes"
    );

    // Revoke, then the key is dead (401).
    let (status, revoked) = json_call(
        &state,
        "DELETE",
        &format!("/v1/principals/{pid}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "revoke: {revoked}");
    let (status, _) = json_call(&state, "GET", "/v1/jobs", None, Some(&api_key)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "revoked key must 401");

    // Unknown principal revoke 404s.
    let (status, _) = json_call(&state, "DELETE", "/v1/principals/prn_missing", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    cleanup(&db);
}

#[tokio::test]
async fn recall_hit_over_seeded_corpus() {
    let db = temp_db("recall");
    let state = state_for(&db, true).await.unwrap();
    let store = &state.store;
    store
        .enqueue_job("job_seed7", "crawl", "{}", None, T0)
        .await
        .unwrap();
    store
        .create_dataset("ds_recall7", "recall7", T0)
        .await
        .unwrap();
    let html = "<html><body><main><p>the quixotic zephyr danced over quiet harbors</p></main></body></html>";
    let snap = store
        .put_snapshot(html.as_bytes(), Some("text/html"), T0)
        .await
        .unwrap();
    store
        .append_dataset_item_with_payload(
            "job_seed7",
            "recall7",
            "https://example.com/poem",
            &snap,
            None,
            T0,
        )
        .await
        .unwrap();

    let (status, page) = json_call(
        &state,
        "GET",
        "/v1/recall?query=quixotic%20zephyr&limit=5",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "recall: {page}");
    let data = page["data"].as_array().expect("recall data array");
    assert!(
        data.iter().any(|h| h["snapshot_id"] == json!(snap)),
        "seeded snapshot recalled: {page}"
    );

    let (status, _) = json_call(&state, "GET", "/v1/recall", None, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "missing query 400s");

    cleanup(&db);
}
