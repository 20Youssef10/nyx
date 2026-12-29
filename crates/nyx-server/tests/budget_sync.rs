//! Phase 3 Batch 0 R2: sync paths under atomic reservation.
//!
//! Concurrent sync extracts against a capped principal must admit
//! exactly cap-many requests: the reservation lands before execution
//! (no check-then-record race), and over-budget requests are rejected
//! before any work runs. Html-only extracts need no fixture server.

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use nyx_auth::PrincipalService;
use nyx_iface::{Budget, CreatePrincipalRequest, PrincipalKind};
use nyx_server::{router_with_state, state_for, AppState};
use nyx_store::AnyStore;
use serde_json::json;
use tower::ServiceExt;

const T0: i64 = 1_782_000_000;

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "nyx-budget-sync-{tag}-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup(db: &Path) {
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

async fn capped_agent_key(auth: &PrincipalService<AnyStore>, name: &str, max_pages: u64) -> String {
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    let created = auth
        .create_principal(
            &CreatePrincipalRequest {
                name: name.into(),
                kind: PrincipalKind::Agent,
                scopes: vec!["extract".into()],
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
    created.api_key
}

async fn extract_html(state: AppState, bearer: String) -> StatusCode {
    let body = json!({
        "html": "<html><head><title>T</title></head><body><main><h1>T</h1><p>words words words</p></main></body></html>",
        "schema": {"type": "object", "properties": {"title": {"type": "string"}}},
        "strategy": "auto",
    });
    let request = Request::builder()
        .method("POST")
        .uri("/v1/extract")
        .header("authorization", format!("Bearer {bearer}"))
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    router_with_state(state)
        .oneshot(request)
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn concurrent_sync_extracts_admit_exactly_cap_many() {
    let db = temp_db("conc");
    let state = state_for(&db, false).await.unwrap();
    let key = capped_agent_key(&state.auth, "sync-capped", 2).await;

    let mut handles = Vec::new();
    for _ in 0..6 {
        let state = state.clone();
        let key = key.clone();
        handles.push(tokio::spawn(extract_html(state, key)));
    }
    let mut ok = 0usize;
    let mut denied = 0usize;
    for handle in handles {
        match handle.await.unwrap() {
            StatusCode::OK => ok += 1,
            StatusCode::TOO_MANY_REQUESTS => denied += 1,
            other => panic!("unexpected sync extract status {other}"),
        }
    }
    assert_eq!(ok, 2, "exactly cap-many concurrent sync requests execute");
    assert_eq!(
        denied, 4,
        "the rest are rejected at reservation, before execution"
    );

    // Sequential over-budget rejection: no further work admitted.
    let status = extract_html(state.clone(), key.clone()).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    // The denied attempts recorded nothing beyond the 2 admitted.
    let principal = state.auth.authenticate(&key, T0).await.unwrap();
    // Handlers stamp usage with the real clock; read today back.
    let usage = state
        .auth
        .check_budget(&principal, 0, 0, nyx_store::now_unix())
        .await
        .unwrap();
    assert_eq!(usage.pages_used, 2);
    cleanup(&db);
}
