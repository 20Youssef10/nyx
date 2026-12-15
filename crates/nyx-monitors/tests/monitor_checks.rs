//! Batch 3 monitor tests: baseline → change fires, below-threshold
//! silent, webhook dispatch captured by a fake transport.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nyx_fetch::{FetchOptions, PrivateHostGrant};
use nyx_jobs::webhooks::{webhook_signature_hex, DispatchConfig, WebhookTransport};
use nyx_monitors::{MonitorService, TargetOutcome};
use nyx_store::{MonitorRecord, Store, WebhookRecord};

const T0: i64 = 1_782_000_000;

type CapturedCalls = Arc<Mutex<Vec<(String, Vec<(String, String)>, Vec<u8>)>>>;

#[derive(Default)]
struct FakeTransport {
    responses: Mutex<VecDeque<Result<u16, String>>>,
    calls: CapturedCalls,
}

#[async_trait::async_trait]
impl WebhookTransport for FakeTransport {
    async fn send(
        &self,
        url: &str,
        headers: &[(String, String)],
        body: &[u8],
        _allow_private: bool,
    ) -> Result<u16, String> {
        self.calls
            .lock()
            .unwrap()
            .push((url.to_string(), headers.to_vec(), body.to_vec()));
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(200))
    }
}

fn page_with(marker_text: &str) -> String {
    format!(
        "<html><head><title>T</title></head><body><main><h1>Headline</h1><p>{marker_text}</p></main></body></html>"
    )
}

/// Mutable loopback fixture: body served at /page can be swapped.
fn serve_mutable(initial: String) -> (String, Arc<Mutex<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let body = Arc::new(Mutex::new(initial));
    let body_thread = Arc::clone(&body);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let body = Arc::clone(&body_thread);
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let clean = path.split('?').next().unwrap_or("/").to_string();
                let served = match clean.as_str() {
                    "/robots.txt" => "User-agent: *\nAllow: /\n".to_string(),
                    "/page" => body.lock().unwrap().clone(),
                    _ => "not found".to_string(),
                };
                let status = if served == "not found" { 404 } else { 200 };
                let response = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    served.len(),
                    served
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    (format!("http://127.0.0.1:{port}"), body)
}

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-mon-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup(db: &Path) {
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

fn fetch_opts() -> FetchOptions {
    FetchOptions {
        private_grants: vec![PrivateHostGrant {
            hosts: vec!["127.0.0.1".into()],
            reason: "monitor loopback fixture".into(),
        }],
        ..FetchOptions::default()
    }
}

fn monitor_record(id: &str, url: &str, threshold: u32) -> MonitorRecord {
    MonitorRecord {
        id: id.into(),
        targets: vec![url.into()],
        threshold,
        webhook_id: None,
        enabled: true,
        created_at: T0,
        check_interval_secs: 3600,
        last_checked_at: None,
        last_error: None,
    }
}

#[tokio::test]
async fn baseline_then_change_fires_and_below_threshold_silent() {
    let db = temp_db("checks");
    let store = Arc::new(Store::connect(&db).await.unwrap());
    store.init_schema().await.unwrap();
    let long_a = "the quick brown fox jumps over the lazy dog near the river bank ".repeat(12);
    let (base, body) = serve_mutable(page_with(&long_a));
    let url = format!("{base}/page");
    store
        .create_monitor(&monitor_record("mon_1", &url, 3))
        .await
        .unwrap();
    let fake = Arc::new(FakeTransport::default());
    let svc = MonitorService::with_transport(
        Arc::clone(&store),
        fake,
        DispatchConfig {
            backoff_secs: vec![0, 0, 0, 0],
        },
        fetch_opts(),
    );

    // First check: baseline only, no diff.
    let out = svc.check_once("mon_1", T0).await.unwrap();
    assert!(matches!(out[0], TargetOutcome::Baseline { .. }), "{out:?}");
    assert!(store.list_diffs("mon_1", 10).await.unwrap().is_empty());

    // Wholesale content change → distance > 3 → diff fires.
    let long_b = "quantum chromodynamics lattice gauge theory renormalization group ".repeat(12);
    *body.lock().unwrap() = page_with(&long_b);
    let out = svc.check_once("mon_1", T0 + 10).await.unwrap();
    match &out[0] {
        TargetOutcome::Changed { distance, .. } => assert!(*distance > 3),
        other => panic!("expected Changed, got {other:?}"),
    }
    let diffs = store.list_diffs("mon_1", 10).await.unwrap();
    assert_eq!(diffs.len(), 1);
    assert_eq!(diffs[0].monitor_id, "mon_1");

    // Unchanged content → silent.
    let out = svc.check_once("mon_1", T0 + 20).await.unwrap();
    assert!(matches!(out[0], TargetOutcome::Unchanged { .. }), "{out:?}");
    assert_eq!(store.list_diffs("mon_1", 10).await.unwrap().len(), 1);

    // One-word change stays at/below threshold → no new diff.
    let mut tweaked = long_b.clone();
    tweaked.push_str(" zebra");
    *body.lock().unwrap() = page_with(&tweaked);
    let out = svc.check_once("mon_1", T0 + 30).await.unwrap();
    assert!(matches!(out[0], TargetOutcome::Unchanged { .. }), "{out:?}");
    assert_eq!(store.list_diffs("mon_1", 10).await.unwrap().len(), 1);
    cleanup(&db);
}

#[tokio::test]
async fn change_dispatches_signed_monitor_changed_webhook() {
    let db = temp_db("dispatch");
    let store = Arc::new(Store::connect(&db).await.unwrap());
    store.init_schema().await.unwrap();
    let (base, body) = serve_mutable(page_with(
        &"alpha bravo charlie delta echo foxtrot golf hotel india juliett kilo lima ".repeat(10),
    ));
    let url = format!("{base}/page");
    store
        .create_monitor(&monitor_record("mon_1", &url, 3))
        .await
        .unwrap();
    store
        .create_webhook(&WebhookRecord {
            id: "wh_1".into(),
            url: "https://hooks.example.com/monitors".into(),
            events: vec!["monitor.changed".into()],
            secret_hash: "fp".into(),
            secret: "test-secret-0123456789".into(),
            allow_private: false,
            enabled: true,
            created_at: T0,
        })
        .await
        .unwrap();
    let fake = Arc::new(FakeTransport::default());
    let calls = Arc::clone(&fake.calls);
    let svc = MonitorService::with_transport(
        Arc::clone(&store),
        fake,
        DispatchConfig {
            backoff_secs: vec![0, 0, 0, 0],
        },
        fetch_opts(),
    );
    let _ = svc.check_once("mon_1", T0).await.unwrap();
    *body.lock().unwrap() = page_with(
        &"zulu yankee xray whiskey tango sierra romeo quebec papa oscar november mike ".repeat(10),
    );
    let out = svc.check_once("mon_1", T0 + 10).await.unwrap();
    assert!(matches!(out[0], TargetOutcome::Changed { .. }), "{out:?}");

    // Detached dispatch: poll deliveries until delivered.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let deliveries = store.list_deliveries("wh_1", 10).await.unwrap();
        if deliveries.iter().any(|d| d.delivered_at.is_some()) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "delivery never landed"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let captured = calls.lock().unwrap();
    assert_eq!(captured.len(), 1);
    let (url, headers, payload) = &captured[0];
    assert_eq!(url, "https://hooks.example.com/monitors");
    let expected_sig = format!(
        "sha256={}",
        webhook_signature_hex("test-secret-0123456789", payload)
    );
    assert!(headers
        .iter()
        .any(|(k, v)| k == "X-Nyx-Signature" && v == &expected_sig));
    assert!(headers
        .iter()
        .any(|(k, v)| k == "X-Nyx-Event" && v == "monitor.changed"));
    cleanup(&db);
}

#[tokio::test]
async fn failed_fetch_stamps_last_error_without_diff() {
    let db = temp_db("failfetch");
    let store = Arc::new(Store::connect(&db).await.unwrap());
    store.init_schema().await.unwrap();
    // Port 1 on loopback: connection refused, deterministically.
    store
        .create_monitor(&monitor_record("mon_1", "http://127.0.0.1:1/page", 3))
        .await
        .unwrap();
    let svc = MonitorService::with_transport(
        Arc::clone(&store),
        Arc::new(FakeTransport::default()),
        DispatchConfig {
            backoff_secs: vec![0, 0, 0, 0],
        },
        fetch_opts(),
    );
    let out = svc.check_once("mon_1", T0).await.unwrap();
    assert!(matches!(out[0], TargetOutcome::Failed { .. }), "{out:?}");
    let mon = store.get_monitor("mon_1").await.unwrap().unwrap();
    assert_eq!(mon.last_checked_at, Some(T0));
    assert!(mon.last_error.is_some());
    assert!(store.list_diffs("mon_1", 10).await.unwrap().is_empty());
    cleanup(&db);
}
