//! Batch 3 REST tests: datasets/items/export/artifact, monitors,
//! webhooks (validation + secret hygiene), reprocess submit.

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use nyx_iface::{Budget, CreatePrincipalRequest, PrincipalKind};
use nyx_jobs::WorkerConfig;
use nyx_server::{router_with_state, state_for, AppState};
use nyx_store::{AuthStore as _, StateStore as _};
use serde_json::{json, Value};
use tower::ServiceExt;

const T0: i64 = 1_782_000_000;

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-b3rest-{tag}-{}-{nanos}", std::process::id()));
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
    bearer: &str,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {bearer}"));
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
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    (status, headers, bytes)
}

async fn json_call(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
    bearer: &str,
) -> (StatusCode, Value) {
    let (status, _, bytes) = call(state, method, uri, body, bearer).await;
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn agent_key(state: &AppState, name: &str, scopes: &[&str], _now: i64) -> String {
    let owner = state.auth.bootstrap_owner(T0).await.unwrap();
    let created = state
        .auth
        .create_principal(
            &CreatePrincipalRequest {
                name: name.into(),
                kind: PrincipalKind::Agent,
                scopes: scopes.iter().map(|s| s.to_string()).collect(),
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    created.api_key
}

async fn seed_dataset(state: &AppState, submitted_by: Option<&str>) {
    let store = &state.store;
    // Corpus-scoped reads (§6) only see items from jobs submitted by
    // the caller (or owner); attribute the seed job to the acting
    // principal where the flow acts through REST.
    match submitted_by {
        Some(pid) => {
            store
                .enqueue_job_for_principal("job_seed3", "crawl", "{}", None, Some(pid), None, T0)
                .await
                .unwrap();
        }
        None => {
            store
                .enqueue_job("job_seed3", "crawl", "{}", None, T0)
                .await
                .unwrap();
        }
    }
    store.create_dataset("ds_docs3", "docs3", T0).await.unwrap();
    for i in 0..3 {
        let html = format!("<html><body><main><h1>Title {i}</h1><p>words</p></main></body></html>");
        let snap = store
            .put_snapshot(html.as_bytes(), Some("text/html"), T0 + i)
            .await
            .unwrap();
        store
            .append_dataset_item_with_payload(
                "job_seed3",
                "docs3",
                &format!("https://example.com/p{i}"),
                &snap,
                Some(&format!("{{\"title\":\"T{i}\"}}")),
                T0 + i,
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn datasets_items_export_artifact_flow() {
    let db = temp_db("ds");
    let state = state_for(&db, false).await.unwrap();
    let exporter = agent_key(
        &state,
        "exporter",
        &["job", "dataset", "dataset:export", "net:private"],
        T0,
    )
    .await;
    let exporter_id = state
        .store
        .get_principal_by_name("exporter")
        .await
        .unwrap()
        .expect("exporter principal")
        .id;
    seed_dataset(&state, Some(&exporter_id)).await;
    let limited = agent_key(&state, "limited3", &["job", "dataset"], T0).await;

    // List + get (by id and by name).
    let (s, body) = json_call(&state, "GET", "/v1/datasets", None, &exporter).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body.as_array().unwrap().len(), 1);
    let (s, body) = json_call(&state, "GET", "/v1/datasets/ds_docs3", None, &exporter).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["name"], "docs3");
    assert_eq!(body["item_count"], 3);

    // Items pagination: limit=2 → 2 lines + cursor; page 2 → 1 line.
    let (s, headers, bytes) = call(
        &state,
        "GET",
        "/v1/datasets/docs3/items?limit=2",
        None,
        &exporter,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!(text.lines().count(), 2);
    let cursor = headers
        .get("x-next-cursor")
        .and_then(|v| v.to_str().ok())
        .expect("x-next-cursor present")
        .to_string();
    let (s, headers2, bytes2) = call(
        &state,
        "GET",
        &format!("/v1/datasets/docs3/items?limit=2&cursor={cursor}"),
        None,
        &exporter,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let text2 = String::from_utf8_lossy(&bytes2);
    assert_eq!(text2.lines().count(), 1);
    assert!(headers2.get("x-next-cursor").is_none());
    let first: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    let third: Value = serde_json::from_str(text2.lines().next().unwrap()).unwrap();
    assert_ne!(first["url"], third["url"], "pages must not overlap");

    // Export scope deny for principal without dataset:export.
    let (s, body) = json_call(
        &state,
        "POST",
        "/v1/datasets/docs3/export",
        Some(json!({"format": "jsonl"})),
        &limited,
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "authz_scope_missing");

    // Export submit → artifact 409 before completion → run → download.
    let (s, accepted) = json_call(
        &state,
        "POST",
        "/v1/datasets/docs3/export",
        Some(json!({"format": "jsonl"})),
        &exporter,
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{accepted}");
    let job_id = accepted["job"]["id"].as_str().unwrap().to_string();
    let (s, body) = json_call(
        &state,
        "GET",
        &format!("/v1/jobs/{job_id}/artifact"),
        None,
        &exporter,
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    // Drain any older queued seed job first (oldest-claim order).
    for _ in 0..10 {
        let e = state
            .jobs
            .run_worker_once("worker-b3", &WorkerConfig::default(), T0)
            .await
            .unwrap()
            .expect("export job claimed");
        if e.job_id == job_id {
            break;
        }
    }
    let (s, headers, bytes) = call(
        &state,
        "GET",
        &format!("/v1/jobs/{job_id}/artifact"),
        None,
        &exporter,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let disposition = headers
        .get(axum::http::header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(disposition.contains("attachment"), "{disposition}");
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!(text.lines().count(), 3);
    cleanup(&db);
}

#[tokio::test]
async fn monitors_and_webhooks_rest_validation_and_secret_hygiene() {
    let db = temp_db("mw");
    let state = state_for(&db, false).await.unwrap();
    let admin = agent_key(
        &state,
        "ops-agent",
        &["monitor", "webhook:register", "net:private"],
        T0,
    )
    .await;
    let plain = agent_key(&state, "plain-agent", &["webhook:register"], T0).await;

    // Webhook: http rejected.
    let (s, _) = json_call(
        &state,
        "POST",
        "/v1/webhooks",
        Some(json!({"url": "http://hooks.example.com/x", "events": ["job.completed"], "secret": "0123456789abcdef"})),
        &admin,
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    // Webhook: private literal rejected without net:private.
    let (s, _) = json_call(
        &state,
        "POST",
        "/v1/webhooks",
        Some(json!({"url": "https://127.0.0.1/hook", "events": ["job.completed"], "secret": "0123456789abcdef"})),
        &plain,
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    // Webhook: short secret rejected.
    let (s, _) = json_call(
        &state,
        "POST",
        "/v1/webhooks",
        Some(json!({"url": "https://hooks.example.com/x", "events": ["job.completed"], "secret": "short"})),
        &admin,
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // Webhook: create ok; secret never in responses.
    let (s, created) = json_call(
        &state,
        "POST",
        "/v1/webhooks",
        Some(json!({"url": "https://127.0.0.1/hook", "events": ["job.completed"], "secret": "0123456789abcdefXYZ"})),
        &admin,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{created}");
    let wh_id = created["id"].as_str().unwrap().to_string();
    assert!(created.get("secret").is_none());
    assert!(!created.to_string().contains("0123456789abcdefXYZ"));
    let (s, list) = json_call(&state, "GET", "/v1/webhooks", None, &admin).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!list.to_string().contains("0123456789abcdefXYZ"), "{list}");

    // Monitor create/list + empty diffs.
    let (s, monitor) = json_call(
        &state,
        "POST",
        "/v1/monitors",
        Some(json!({"targets": ["https://example.com/"], "webhook_id": wh_id})),
        &admin,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{monitor}");
    let mon_id = monitor["id"].as_str().unwrap().to_string();
    let (s, list) = json_call(&state, "GET", "/v1/monitors", None, &admin).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (s, diffs) = json_call(
        &state,
        "GET",
        &format!("/v1/monitors/{mon_id}/diffs"),
        None,
        &admin,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(diffs["data"].as_array().unwrap().len(), 0);

    // Revoke webhook → gone from list.
    let (s, _) = json_call(
        &state,
        "DELETE",
        &format!("/v1/webhooks/{wh_id}"),
        None,
        &admin,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, list) = json_call(&state, "GET", "/v1/webhooks", None, &admin).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 0);
    cleanup(&db);
}

#[tokio::test]
async fn reprocess_rest_flow_and_scope() {
    let db = temp_db("repro");
    let state = state_for(&db, false).await.unwrap();
    seed_dataset(&state, None).await;
    let agent = agent_key(
        &state,
        "repro-agent",
        &["job", "dataset", "dataset:reprocess"],
        T0,
    )
    .await;
    let limited = agent_key(&state, "limited-repro", &["job", "dataset"], T0).await;

    let (s, _) = json_call(
        &state,
        "POST",
        "/v1/datasets/docs3/reprocess",
        Some(json!({"schema": {"type": "object", "properties": {"title": {"type": "string", "x-css": "h1"}}}, "strategy": "css"})),
        &limited,
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let (s, accepted) = json_call(
        &state,
        "POST",
        "/v1/datasets/docs3/reprocess",
        Some(json!({"schema": {"type": "object", "properties": {"title": {"type": "string", "x-css": "h1"}}}, "strategy": "css"})),
        &agent,
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{accepted}");
    let job_id = accepted["job"]["id"].as_str().unwrap().to_string();
    let mut executed_opt = None;
    for _ in 0..10 {
        let e = state
            .jobs
            .run_worker_once("worker-b3", &WorkerConfig::default(), T0)
            .await
            .unwrap()
            .expect("reprocess claimed");
        if e.job_id == job_id {
            executed_opt = Some(e);
            break;
        }
    }
    let executed = executed_opt.expect("reprocess job executed");
    assert_eq!(executed.job_id, job_id);
    assert!(matches!(
        executed.outcome,
        nyx_jobs::JobOutcome::Completed {
            dataset_items: 3,
            ..
        }
    ));
    let versions = state.store.list_dataset_versions("ds_docs3").await.unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].version_seq, 1);
    cleanup(&db);
}
