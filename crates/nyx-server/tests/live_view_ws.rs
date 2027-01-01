//! Batch 5 WS integration tests (Phase 3 Item 3): ticketed live view
//! over a real ephemeral listener — ticket issue → subprotocol
//! connect → frame header + binary JPEG → ack → takeover → human
//! input → release → agent act restored; plus generic 4401
//! rejections (bad ticket, replayed ticket, long-lived bearer alone)
//! and malformed-control close. Hermetic: fake session driver, no
//! browser (the Chromium leg is nyx-render's s3-spike contract test).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use nyx_auth::PrincipalService;
use nyx_iface::{Budget, CreatePrincipalRequest, Principal, PrincipalKind, Target};
use nyx_session::{
    AuditSink, PrincipalAuditSink, SessionConfig, SessionDriver, SessionDriverFactory,
    SessionError, SessionService,
};
use nyx_store::AnyStore;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::HeaderName;
use tokio_tungstenite::tungstenite::Message as WsMessage;

const T0: i64 = 1_788_000_000;

// ---------------------------------------------------------------------------
// fake driver (screencast-capable, counters)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct FakeInner {
    navigated: AtomicU64,
    clicks: AtomicU64,
    seq: std::sync::Mutex<u64>,
    outstanding: std::sync::Mutex<Option<u64>>,
}

struct FakeFactory {
    drivers: Arc<std::sync::Mutex<Vec<Arc<FakeInner>>>>,
}

#[async_trait]
impl SessionDriverFactory for FakeFactory {
    async fn launch(
        &self,
        _p: &Principal,
        _e: &str,
    ) -> Result<Box<dyn SessionDriver>, SessionError> {
        let inner = Arc::new(FakeInner::default());
        self.drivers.lock().unwrap().push(Arc::clone(&inner));
        Ok(Box::new(FakeDriver { inner }))
    }
    async fn attach(
        &self,
        _endpoint: &str,
        _p: &Principal,
    ) -> Result<Box<dyn SessionDriver>, SessionError> {
        self.launch(_p, "chromium").await
    }
}

struct FakeDriver {
    inner: Arc<FakeInner>,
}

#[async_trait]
impl SessionDriver for FakeDriver {
    async fn navigate(&mut self, url: &str) -> Result<String, nyx_render::RenderError> {
        self.inner.navigated.fetch_add(1, Ordering::SeqCst);
        Ok(url.to_string())
    }
    async fn current_url(&self) -> Option<String> {
        None
    }
    async fn page_content(&mut self) -> Result<String, nyx_render::RenderError> {
        Ok("<html><body>ws fixture</body></html>".to_string())
    }
    async fn dom_dump(&mut self) -> Result<nyx_iface::ElementDump, nyx_render::RenderError> {
        Ok(nyx_iface::ElementDump {
            dump_version: 1,
            navigation_epoch: 1,
            url: String::new(),
            elements: vec![],
            dump_truncated: false,
        })
    }
    async fn click(
        &mut self,
        _t: &Target,
        _m: nyx_iface::ClickMode,
    ) -> Result<(), nyx_render::RenderError> {
        self.inner.clicks.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn fill(&mut self, _t: &Target, _v: &str) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn select(
        &mut self,
        _t: &Target,
        _c: &nyx_iface::SelectChoice,
    ) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn hover(&mut self, _t: &Target) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn scroll(&mut self, _s: &nyx_iface::ScrollSpec) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn press_key(&mut self, _k: &str, _m: &[String]) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn wait_for(
        &mut self,
        _s: &nyx_iface::WaitSpec,
        _t: std::time::Duration,
    ) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn screenshot(
        &mut self,
        _f: bool,
        _fmt: &str,
    ) -> Result<Vec<u8>, nyx_render::RenderError> {
        Ok(vec![0x89, 0x50, 0x4e, 0x47])
    }
    async fn evaluate(
        &mut self,
        _s: &str,
        _t: std::time::Duration,
    ) -> Result<serde_json::Value, nyx_render::RenderError> {
        Ok(serde_json::json!("evaluated"))
    }
    async fn close_driver(&mut self) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    fn screencast_supported(&self) -> bool {
        true
    }
    async fn start_screencast(
        &mut self,
        _cfg: &nyx_render::ScreencastConfig,
    ) -> Result<(), nyx_render::RenderError> {
        *self.inner.outstanding.lock().unwrap() = None;
        Ok(())
    }
    async fn next_screencast_frame(
        &mut self,
    ) -> Result<Option<nyx_render::ScreencastFrame>, nyx_render::RenderError> {
        let mut outstanding = self.inner.outstanding.lock().unwrap();
        if outstanding.is_some() {
            return Ok(None);
        }
        let id = {
            let mut seq = self.inner.seq.lock().unwrap();
            *seq += 1;
            *seq
        };
        *outstanding = Some(id);
        Ok(Some(nyx_render::ScreencastFrame {
            frame_id: id,
            jpeg: vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46],
            width: 1280,
            height: 800,
        }))
    }
    async fn ack_screencast_frame(&mut self, frame_id: u64) -> Result<(), nyx_render::RenderError> {
        let mut outstanding = self.inner.outstanding.lock().unwrap();
        if *outstanding == Some(frame_id) {
            *outstanding = None;
        }
        Ok(())
    }
    async fn stop_screencast(&mut self) -> Result<(), nyx_render::RenderError> {
        *self.inner.outstanding.lock().unwrap() = None;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// harness: real router on an ephemeral listener
// ---------------------------------------------------------------------------

struct LiveHarness {
    base: String,
    ws_addr: String,
    auth: Arc<PrincipalService<AnyStore>>,
    drivers: Arc<std::sync::Mutex<Vec<Arc<FakeInner>>>>,
    session_id: String,
    dir: std::path::PathBuf,
    server: tokio::task::JoinHandle<()>,
    api_key: String,
}

async fn live_harness() -> LiveHarness {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-livews-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state = nyx_server::state_for(&dir.join("test.db"), true)
        .await
        .unwrap();
    let drivers = Arc::new(std::sync::Mutex::new(Vec::new()));
    let audit: Arc<dyn AuditSink> = Arc::new(PrincipalAuditSink::new(Arc::clone(&state.auth)));
    let service = Arc::new(SessionService::new(
        Arc::clone(&state.store),
        Arc::clone(&state.auth),
        audit,
        Arc::new(FakeFactory {
            drivers: Arc::clone(&drivers),
        }),
        SessionConfig::default(),
    ));
    let auth = Arc::clone(&state.auth);
    let state = state.with_sessions(service);
    // Mint a long-lived agent API key (must NOT open a view by itself).
    let owner = state.auth.bootstrap_owner(T0).await.unwrap();
    let created = state
        .auth
        .create_principal(
            &CreatePrincipalRequest {
                name: "ws-agent".to_string(),
                kind: PrincipalKind::Agent,
                scopes: vec!["session".to_string()],
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    let api_key = created.api_key.clone();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = nyx_server::router_with_state(state);
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{base}/v1/sessions"))
        .header("content-type", "application/json")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201, "session create");
    let info: serde_json::Value = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
    let session_id = info["id"].as_str().expect("session id").to_string();
    LiveHarness {
        base,
        ws_addr: addr.to_string(),
        auth,
        drivers,
        session_id,
        dir,
        server,
        api_key,
    }
}

impl LiveHarness {
    async fn make_agent_key(&self, name: &str) -> String {
        let owner = self.auth.bootstrap_owner(T0).await.unwrap();
        let created = self
            .auth
            .create_principal(
                &CreatePrincipalRequest {
                    name: name.to_string(),
                    kind: PrincipalKind::Agent,
                    scopes: vec!["session".to_string()],
                    budget: Budget::default(),
                },
                &owner,
                T0,
            )
            .await
            .unwrap();
        created.api_key
    }

    async fn create_session_with_key(&self, api_key: &str) -> String {
        let client = reqwest::Client::new();
        let resp = client
            .post(format!("{}/v1/sessions", self.base))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {api_key}"))
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 201, "agent session create");
        let info: serde_json::Value = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
        info["id"].as_str().expect("session id").to_string()
    }

    async fn issue_ticket_for(&self, session_id: &str, api_key: &str) -> String {
        let client = reqwest::Client::new();
        let resp = client
            .post(format!(
                "{}/v1/sessions/{session_id}/view-ticket",
                self.base
            ))
            .header("authorization", format!("Bearer {api_key}"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 201, "ticket issue for agent session");
        let body: serde_json::Value = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
        body["ticket"].as_str().expect("ticket").to_string()
    }

    async fn issue_ticket(&self) -> String {
        let client = reqwest::Client::new();
        let resp = client
            .post(format!(
                "{}/v1/sessions/{}/view-ticket",
                self.base, self.session_id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 201, "ticket issue");
        let body: serde_json::Value = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
        let ticket = body["ticket"].as_str().expect("ticket").to_string();
        let ws_url = body["ws_url"].as_str().expect("ws_url").to_string();
        assert!(ws_url.ends_with(&format!("/v1/sessions/{}/view", self.session_id)));
        assert!(!ws_url.contains(&ticket), "ticket must never be in the URL");
        ticket
    }

    fn ws_url(&self) -> String {
        format!("ws://{}/v1/sessions/{}/view", self.ws_addr, self.session_id)
    }

    async fn close(self) {
        self.server.abort();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

type TestWs =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect_subprotocol(url: &str, ticket: &str) -> TestWs {
    let mut req = url.into_client_request().unwrap();
    req.headers_mut().insert(
        HeaderName::from_static("sec-websocket-protocol"),
        format!("nyx.view.{ticket}").parse().unwrap(),
    );
    let (ws, _resp) = tokio_tungstenite::connect_async(req).await.unwrap();
    ws
}

async fn recv_until_text<S>(ws: &mut S) -> String
where
    S: StreamExt<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(15), ws.next())
            .await
            .expect("ws message within deadline")
            .expect("ws stream open")
            .expect("ws message ok");
        match msg {
            WsMessage::Text(t) => return t.to_string(),
            WsMessage::Binary(_) => continue,
            _ => continue,
        }
    }
}

async fn recv_close_code<S>(ws: &mut S) -> (String, String)
where
    S: StreamExt<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(15), ws.next())
            .await
            .expect("close within deadline")
            .expect("ws stream open")
            .expect("ws message ok");
        match msg {
            WsMessage::Close(Some(frame)) => {
                return (format!("{:?}", frame.code), frame.reason.to_string())
            }
            WsMessage::Close(None) => return ("none".to_string(), String::new()),
            _ => continue,
        }
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ws_ticket_frames_ack_takeover_input_release_roundtrip() {
    let h = live_harness().await;
    let client = reqwest::Client::new();
    let ticket = h.issue_ticket().await;

    let mut ws = connect_subprotocol(&h.ws_url(), &ticket).await;
    // Frame header (JSON text) then binary JPEG.
    let header = recv_until_text(&mut ws).await;
    let header: serde_json::Value = serde_json::from_str(&header).expect("frame header json");
    assert_eq!(header["type"], "frame");
    let frame_id = header["frame_id"].as_u64().expect("frame_id");
    // Binary follows the header.
    let mut got_binary: Option<Vec<u8>> = None;
    while got_binary.is_none() {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(15), ws.next())
            .await
            .expect("binary within deadline")
            .expect("ws open")
            .unwrap();
        if let WsMessage::Binary(b) = msg {
            got_binary = Some(b.to_vec());
        }
    }
    let got_binary = got_binary.expect("binary frame received");
    assert_eq!(&got_binary[..2], &[0xFF, 0xD8], "JPEG SOI magic");
    // Ack the frame; the next frame arrives with a later id.
    ws.send(WsMessage::Text(
        serde_json::json!({"type": "ack", "frame_id": frame_id})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let header2 = recv_until_text(&mut ws).await;
    let header2: serde_json::Value = serde_json::from_str(&header2).unwrap();
    assert!(header2["frame_id"].as_u64().unwrap() > frame_id);
    ws.send(WsMessage::Text(
        serde_json::json!({"type": "ack", "frame_id": header2["frame_id"]})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();

    // Takeover via REST, then human click over the socket.
    let resp = client
        .post(format!("{}/v1/sessions/{}/takeover", h.base, h.session_id))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "takeover");
    // While the human holds input, agent act rejects conflict (422).
    let resp = client
        .post(format!("{}/v1/sessions/{}/actions", h.base, h.session_id))
        .body(
            serde_json::json!({"actions": [{"type": "navigate", "url": "http://127.0.0.1/"}]})
                .to_string(),
        )
        .header("content-type", "application/json")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 422, "agent act conflict while human holds");
    let body: serde_json::Value = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
    assert_eq!(body["error"]["code"], "conflict");

    ws.send(WsMessage::Text(
        serde_json::json!({"type": "input", "kind": "click", "x": 5.0, "y": 6.0})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let reply = recv_until_text(&mut ws).await;
    let reply: serde_json::Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(reply["type"], "input_result");
    assert_eq!(reply["status"], "ok");
    assert_eq!(
        h.drivers.lock().unwrap()[0].clicks.load(Ordering::SeqCst),
        1
    );

    // Release over the socket restores agent act.
    ws.send(WsMessage::Text(
        serde_json::json!({"type": "release"}).to_string().into(),
    ))
    .await
    .unwrap();
    let reply = recv_until_text(&mut ws).await;
    assert!(reply.contains("\"released\""), "{reply}");
    let _ = ws.send(WsMessage::Close(None)).await;

    let resp = client
        .post(format!("{}/v1/sessions/{}/actions", h.base, h.session_id))
        .body(
            serde_json::json!({"actions": [{"type": "navigate", "url": "http://127.0.0.1/"}]})
                .to_string(),
        )
        .header("content-type", "application/json")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "agent act restored after release");
    h.close().await;
}

#[tokio::test]
async fn ws_rejections_bad_ticket_replay_bearer_and_malformed() {
    let h = live_harness().await;

    // Bogus ticket → generic 4401, no session detail in the reason.
    let mut ws = connect_subprotocol(&h.ws_url(), &"00".repeat(32)).await;
    let (code, reason) = recv_close_code(&mut ws).await;
    assert!(code.contains("4401"), "close code {code}");
    assert!(
        !reason.contains(&h.session_id),
        "no session detail leaked: {reason}"
    );

    // Long-lived API bearer alone never opens a view (4401).
    {
        let mut req = h.ws_url().into_client_request().unwrap();
        req.headers_mut().insert(
            HeaderName::from_static("authorization"),
            format!("Bearer {}", h.api_key).parse().unwrap(),
        );
        let (mut ws2, _resp) = tokio_tungstenite::connect_async(req).await.unwrap();
        let (code, _reason) = recv_close_code(&mut ws2).await;
        assert!(code.contains("4401"), "bearer-only close code {code}");
    }

    // Replay: a ticket consumed by a first socket refuses the second.
    let ticket = h.issue_ticket().await;
    let mut first = connect_subprotocol(&h.ws_url(), &ticket).await;
    let _ = recv_until_text(&mut first).await; // frame header: consume worked
    let _ = first.send(WsMessage::Close(None)).await;
    drop(first);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let mut second = connect_subprotocol(&h.ws_url(), &ticket).await;
    let (code, _reason) = recv_close_code(&mut second).await;
    assert!(code.contains("4401"), "replay close code {code}");

    // Malformed control: typed error reply, then policy close (1008),
    // no panic, socket ends cleanly.
    let ticket = h.issue_ticket().await;
    let mut ws = connect_subprotocol(&h.ws_url(), &ticket).await;
    let _ = recv_until_text(&mut ws).await;
    ws.send(WsMessage::Text("this is not json".into()))
        .await
        .unwrap();
    let reply = recv_until_text(&mut ws).await;
    assert!(reply.contains("invalid_request"), "{reply}");
    let (code, _reason) = recv_close_code(&mut ws).await;
    // tungstenite names 1008 `Policy` in Debug; accept either form.
    assert!(
        code.contains("1008") || code.contains("Policy"),
        "malformed close code {code}"
    );
    h.close().await;
}

/// P4R-3.6 (Phase 4 Batch 0): single-holder enforcement at the
/// transport layer. Principal A holds a live-view socket on A's
/// session; principal B — with B's own valid ticket — presents
/// it against A's session simultaneously and is refused with the
/// generic 4401 (no session detail), while A's socket keeps
/// streaming as holder. B's ticket is not burned by the binding
/// mismatch: it still opens B's own session afterwards.
#[tokio::test]
async fn ws_second_principal_ticket_cannot_take_holder_while_first_holds() {
    let h = live_harness().await;
    let key_a = h.make_agent_key("holder-a").await;
    let key_b = h.make_agent_key("holder-b").await;
    let sess_a = h.create_session_with_key(&key_a).await;
    let sess_b = h.create_session_with_key(&key_b).await;
    let ticket_a = h.issue_ticket_for(&sess_a, &key_a).await;
    let ticket_b = h.issue_ticket_for(&sess_b, &key_b).await;
    let url_a = format!("ws://{}/v1/sessions/{sess_a}/view", h.ws_addr);
    let url_b = format!("ws://{}/v1/sessions/{sess_b}/view", h.ws_addr);

    // A connects and holds: first frame header arrives.
    let mut ws_a = connect_subprotocol(&url_a, &ticket_a).await;
    let header = recv_until_text(&mut ws_a).await;
    let header: serde_json::Value = serde_json::from_str(&header).expect("frame header");
    let frame_id = header["frame_id"].as_u64().expect("frame_id");

    // B, simultaneously, presents B's ticket against A's session:
    // refused generically at the socket layer (4401, no detail).
    let mut ws_b = connect_subprotocol(&url_a, &ticket_b).await;
    let (code, reason) = recv_close_code(&mut ws_b).await;
    assert!(code.contains("4401"), "second-principal close code {code}");
    assert!(
        !reason.contains(&sess_a),
        "no session detail leaked: {reason}"
    );
    drop(ws_b);

    // A is still the holder: acking releases the next frame.
    ws_a.send(WsMessage::Text(
        serde_json::json!({"type": "ack", "frame_id": frame_id})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let header2 = recv_until_text(&mut ws_a).await;
    let header2: serde_json::Value = serde_json::from_str(&header2).unwrap();
    assert!(
        header2["frame_id"].as_u64().unwrap() > frame_id,
        "holder socket kept streaming after the refused second socket"
    );

    // B's ticket survived the binding mismatch and opens B's own
    // session (single-use against its bound session only).
    let mut ws_b2 = connect_subprotocol(&url_b, &ticket_b).await;
    let header_b = recv_until_text(&mut ws_b2).await;
    let header_b: serde_json::Value = serde_json::from_str(&header_b).unwrap();
    assert_eq!(header_b["type"], "frame");
    let _ = ws_a.send(WsMessage::Close(None)).await;
    let _ = ws_b2.send(WsMessage::Close(None)).await;
    h.close().await;
}
