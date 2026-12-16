//! §6 corpus scoping (MCP resources): `snapshot://` resources
//! require the `dataset` scope and expose only the caller's own
//! corpus (jobs they submitted); other principals' snapshots are
//! indistinguishable from missing ones (RESOURCE_NOT_FOUND).
//! Owner-kind principals see everything.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;

use nyx_auth::PrincipalService;
use nyx_fetch::FetchOptions;
use nyx_iface::{Budget, CreatePrincipalRequest, Principal, PrincipalKind};
use nyx_jobs::WorkerConfig;
use nyx_mcp::{McpServices, NyxMcp};
use nyx_store::StateStore as _;
use rmcp::model::{
    CallToolRequestParams, ClientCapabilities, ClientConfig, ContentBlock, ElicitRequestParams,
    ElicitResult, ElicitationAction, Implementation, ProtocolVersion, ReadResourceRequestParams,
    ResourceContents,
};
use rmcp::service::{RequestContext, RoleClient};
use rmcp::{ClientHandler, ErrorData, ServiceExt};
use serde_json::{json, Value};

const T0: i64 = 1_782_000_000;

#[derive(Clone)]
struct ApproveClient;

impl ClientHandler for ApproveClient {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::builder().enable_elicitation().build(),
            Implementation::new("nyx-corpus-scope-client", env!("CARGO_PKG_VERSION")),
        )
        .with_protocol_version(ProtocolVersion::V_2026_07_28)
    }

    async fn create_elicitation(
        &self,
        _request: ElicitRequestParams,
        _context: RequestContext<RoleClient>,
    ) -> Result<ElicitResult, ErrorData> {
        Ok(ElicitResult::new(ElicitationAction::Accept)
            .with_content(json!({"decision": "approve"})))
    }
}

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
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let clean = path.split('?').next().unwrap_or("/").to_string();
                let body = match clean.as_str() {
                    "/robots.txt" => "User-agent: *\nAllow: /\n".to_string(),
                    "/" => page("Home", "welcome words", &["/a", "/b"]),
                    "/a" => page(
                        "Alpha",
                        "the quixotic zephyr danced over quiet harbors",
                        &[],
                    ),
                    "/b" => page("Beta", "mundane quarterly ledgers", &[]),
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
    let dir =
        std::env::temp_dir().join(format!("nyx-rescorp-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

type TestRunning = rmcp::service::RunningService<rmcp::service::RoleClient, ApproveClient>;

async fn pair(services: Arc<McpServices>, principal: Principal) -> TestRunning {
    let (server_io, client_io) = tokio::io::duplex(8192);
    tokio::spawn(async move {
        match NyxMcp::new(services, principal).serve(server_io).await {
            Ok(running) => {
                let _ = running.waiting().await;
            }
            Err(e) => eprintln!("corpus-scope mcp server error: {e}"),
        }
    });
    ApproveClient
        .serve(client_io)
        .await
        .expect("client connect")
}

async fn call_tool(client: &TestRunning, name: &str, args: Value) -> Value {
    let arguments = match args {
        Value::Object(m) => m,
        other => {
            let mut m = serde_json::Map::new();
            m.insert("value".to_string(), other);
            m
        }
    };
    let result = client
        .call_tool(CallToolRequestParams::new(name.to_string()).with_arguments(arguments))
        .await
        .expect("protocol call");
    let text = result
        .content
        .iter()
        .filter_map(|c| match c {
            ContentBlock::Text(t) => Some(t.text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    assert!(v.get("error").is_none(), "{name} failed: {v}");
    v
}

async fn drain(services: &McpServices) {
    let cfg = WorkerConfig {
        politeness_delay_secs: 0,
        workers: 1,
        ..Default::default()
    };
    for _ in 0..32 {
        match services
            .jobs
            .run_worker_once("rescorp-worker", &cfg, nyx_store::now_unix())
            .await
            .unwrap()
        {
            Some(_) => continue,
            None => return,
        }
    }
    panic!("jobs did not drain");
}

async fn make_agent(
    auth: &PrincipalService<nyx_store::AnyStore>,
    name: &str,
    scopes: &[&str],
) -> Principal {
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    let created = auth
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
    auth.authenticate(&created.api_key, T0).await.unwrap()
}

#[tokio::test]
async fn snapshot_resources_are_corpus_scoped() {
    let fixture = serve_site();
    let db = temp_db("main");
    let services = McpServices::services_for(&db, FetchOptions::default())
        .await
        .unwrap();
    let owner = services.auth.bootstrap_owner(T0).await.unwrap();
    let agent_a = make_agent(&services.auth, "res-a", &["job", "dataset", "net:private"]).await;
    let agent_b = make_agent(&services.auth, "res-b", &["job", "dataset", "net:private"]).await;
    let agent_noscope = make_agent(&services.auth, "res-noscope", &["job"]).await;

    // A crawls; its /a snapshot is A-corpus only.
    let client_a = pair(Arc::clone(&services), agent_a.clone()).await;
    let started = call_tool(
        &client_a,
        "crawl_start",
        json!({"spec": {"seeds": [format!("{fixture}/")], "max_pages": 10, "depth": 1, "dataset": "res-a-ds"}}),
    )
    .await;
    assert_eq!(started["job"]["state"], json!("queued"));
    drain(&services).await;
    let items = services
        .store
        .list_dataset_items_page("res-a-ds", None, 50)
        .await
        .unwrap();
    let snap_a = items
        .iter()
        .find(|i| i.url_key.ends_with("/a"))
        .expect("/a item")
        .snapshot_id
        .clone();
    let uri_a = format!("snapshot://{snap_a}");

    // A lists and reads its own snapshot.
    let listed_a = client_a.list_all_resources().await.expect("A list");
    assert!(
        listed_a.iter().any(|r| r.uri == uri_a),
        "A must list its snapshot: {listed_a:?}"
    );
    let read_a = client_a
        .read_resource(ReadResourceRequestParams::new(uri_a.clone()))
        .await
        .expect("A read own snapshot");
    let text_a = match &read_a.contents[0] {
        ResourceContents::TextResourceContents { text, .. } => text.clone(),
        other => panic!("expected text contents, got {other:?}"),
    };
    assert!(text_a.contains("quixotic"), "A read: {text_a}");

    // B (same scopes, different principal): no listing, read errors
    // as not-found.
    let client_b = pair(Arc::clone(&services), agent_b).await;
    let listed_b = client_b.list_all_resources().await.expect("B list");
    assert!(
        listed_b.iter().all(|r| r.uri != uri_a),
        "B must not list A's snapshot: {listed_b:?}"
    );
    let read_b = client_b
        .read_resource(ReadResourceRequestParams::new(uri_a.clone()))
        .await;
    assert!(read_b.is_err(), "B read of A's snapshot must error");

    // No `dataset` scope: empty listing, read errors too.
    let client_c = pair(Arc::clone(&services), agent_noscope).await;
    let listed_c = client_c.list_all_resources().await.expect("C list");
    assert!(listed_c.is_empty(), "no-scope principal lists nothing");
    assert!(
        client_c
            .read_resource(ReadResourceRequestParams::new(uri_a.clone()))
            .await
            .is_err(),
        "no-scope principal read must error"
    );

    // Owner-kind principal sees everything.
    let client_owner = pair(Arc::clone(&services), owner).await;
    let listed_o = client_owner.list_all_resources().await.expect("owner list");
    assert!(
        listed_o.iter().any(|r| r.uri == uri_a),
        "owner must list A's snapshot"
    );
    assert!(
        client_owner
            .read_resource(ReadResourceRequestParams::new(uri_a))
            .await
            .is_ok(),
        "owner read must succeed"
    );

    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}
