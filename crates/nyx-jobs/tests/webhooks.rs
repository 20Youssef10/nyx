//! Batch 3 webhook dispatcher tests: signature vector, registration
//! validation, fake-transport retry/dead-letter accounting.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use nyx_jobs::webhooks::{
    dispatch_event, validate_webhook_target, webhook_signature_hex, DispatchConfig,
    WebhookTransport,
};
use nyx_store::{Store, WebhookRecord};

const T0: i64 = 1_782_000_000;

type CapturedCalls = Arc<Mutex<Vec<(String, Vec<(String, String)>, Vec<u8>)>>>;

#[derive(Default)]
struct FakeTransport {
    responses: Mutex<VecDeque<Result<u16, String>>>,
    calls: CapturedCalls,
}

impl FakeTransport {
    fn with_responses(responses: Vec<Result<u16, String>>) -> Self {
        FakeTransport {
            responses: Mutex::new(responses.into()),
            calls: Arc::new(Mutex::new(Vec::new())),
        }
    }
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

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-wh-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup(db: &Path) {
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

async fn store_with_hook() -> (Store, PathBuf) {
    let db = temp_db("dispatch");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store
        .create_webhook(&WebhookRecord {
            id: "wh_1".into(),
            url: "https://hooks.example.com/jobs".into(),
            events: vec!["job.completed".into()],
            secret_hash: "fp".into(),
            secret: "secret-key-0123456789".into(),
            allow_private: false,
            enabled: true,
            created_at: T0,
        })
        .await
        .unwrap();
    (store, db)
}

fn zero_backoff() -> DispatchConfig {
    DispatchConfig {
        backoff_secs: vec![0, 0, 0, 0],
    }
}

#[test]
fn signature_matches_known_vector() {
    // HMAC-SHA256(key="secret-key-0123456789",
    //   msg={"job_id":"job_1","state":"completed"}) — computed
    // independently of this codebase (Python hmac/hashlib).
    let sig = webhook_signature_hex(
        "secret-key-0123456789",
        br#"{"job_id":"job_1","state":"completed"}"#,
    );
    assert_eq!(
        sig,
        "b36eadbb88dc9cf0adddb5b7442d420ee4d3cc4ad283736fe137dd3457c22730"
    );
}

#[tokio::test]
async fn registration_rejects_http_and_private_without_grant() {
    let err = validate_webhook_target("http://hooks.example.com/x", false)
        .await
        .unwrap_err();
    assert!(err.contains("https"), "{err}");
    let err = validate_webhook_target("https://127.0.0.1/hook", false)
        .await
        .unwrap_err();
    assert!(
        err.contains("127.0.0.1") || err.contains("non-public"),
        "{err}"
    );
    // Same literal allowed only with the registration entitlement.
    assert!(validate_webhook_target("https://127.0.0.1/hook", true)
        .await
        .is_ok());
}

#[tokio::test]
async fn dispatch_success_retry_and_dead_letter() {
    let (store, db) = store_with_hook().await;
    let payload = serde_json::json!({"job_id": "job_1", "state": "completed"});

    // Success on first attempt.
    let fake = FakeTransport::with_responses(vec![Ok(200)]);
    let delivered = dispatch_event(
        &store,
        &fake,
        "job.completed",
        &payload,
        &zero_backoff(),
        T0,
    )
    .await
    .unwrap();
    assert_eq!(delivered, 1);
    let rows = store.list_deliveries("wh_1", 10).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].attempts, rows[0].last_status), (1, 200));
    assert_eq!(rows[0].delivered_at, Some(T0));

    // Two 500s then success: attempts == 3, delivered.
    let fake = FakeTransport::with_responses(vec![Ok(500), Ok(502), Ok(204)]);
    let delivered = dispatch_event(
        &store,
        &fake,
        "job.completed",
        &payload,
        &zero_backoff(),
        T0,
    )
    .await
    .unwrap();
    assert_eq!(delivered, 1);
    let rows = store.list_deliveries("wh_1", 10).await.unwrap();
    let retry_row = rows.iter().find(|r| r.attempts == 3).expect("retry row");
    assert_eq!(retry_row.last_status, 204);
    assert!(retry_row.delivered_at.is_some());

    // Exhaustion: 5 attempts, dead-lettered (delivered_at NULL).
    let fake =
        FakeTransport::with_responses(vec![Ok(500), Err("boom".into()), Ok(500), Ok(503), Ok(500)]);
    let delivered = dispatch_event(
        &store,
        &fake,
        "job.completed",
        &payload,
        &zero_backoff(),
        T0,
    )
    .await
    .unwrap();
    assert_eq!(delivered, 0);
    let rows = store.list_deliveries("wh_1", 10).await.unwrap();
    let dead = rows.iter().find(|r| r.attempts == 5).expect("dead row");
    assert_eq!(dead.delivered_at, None);
    assert_eq!(dead.last_status, 500);

    // Unsubscribed event: no delivery rows added.
    let before = store.list_deliveries("wh_1", 10).await.unwrap().len();
    let fake = FakeTransport::default();
    let delivered = dispatch_event(&store, &fake, "job.failed", &payload, &zero_backoff(), T0)
        .await
        .unwrap();
    assert_eq!(delivered, 0);
    assert_eq!(
        store.list_deliveries("wh_1", 10).await.unwrap().len(),
        before
    );
    cleanup(&db);
}
