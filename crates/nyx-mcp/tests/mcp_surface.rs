//! Batch 4 MCP surface tests: in-process client+server over a tokio
//! duplex (mrtr.rs harness pattern), loopback fixture for scrape.
//! Elicitation client behaviour is scriptable (approve / deny /
//! incapable) — the deny and incapable branches must never mutate.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nyx_auth::PrincipalService;
use nyx_fetch::FetchOptions;
use nyx_iface::{Budget, CreatePrincipalRequest, Principal, PrincipalKind};
use nyx_jobs::WorkerConfig;
use nyx_mcp::{McpServices, NyxMcp};
use nyx_store::{AnyStore, AuthStore, StateStore};
use rmcp::model::{
    CallToolRequestParams, ClientCapabilities, ClientConfig, ContentBlock, ElicitRequestParams,
    ElicitResult, ElicitationAction, Implementation, ProtocolVersion, ReadResourceRequestParams,
};
use rmcp::service::{RequestContext, RoleClient};
use rmcp::{ClientHandler, ErrorData, ServiceExt};
use serde_json::{json, Value};

const T0: i64 = 1_782_000_000;

#[derive(Clone, Copy, PartialEq)]
enum ElicitBehaviour {
    Approve,
    Deny,
    Incapable,
}

#[derive(Clone)]
struct TestClient {
    behaviour: ElicitBehaviour,
}

impl ClientHandler for TestClient {
    fn get_info(&self) -> ClientConfig {
        let caps = match self.behaviour {
            ElicitBehaviour::Incapable => ClientCapabilities::default(),
            _ => ClientCapabilities::builder().enable_elicitation().build(),
        };
        ClientConfig::new(
            caps,
            Implementation::new("nyx-test-client", env!("CARGO_PKG_VERSION")),
        )
        .with_protocol_version(ProtocolVersion::V_2026_07_28)
    }

    async fn create_elicitation(
        &self,
        _request: ElicitRequestParams,
        _context: RequestContext<RoleClient>,
    ) -> Result<ElicitResult, ErrorData> {
        match self.behaviour {
            ElicitBehaviour::Approve => Ok(ElicitResult::new(ElicitationAction::Accept)
                .with_content(json!({"decision": "approve"}))),
            ElicitBehaviour::Deny => Ok(ElicitResult::new(ElicitationAction::Accept)
                .with_content(json!({"decision": "deny"}))),
            ElicitBehaviour::Incapable => Err(ErrorData::internal_error(
                "elicitation unsupported by this client",
                None,
            )),
        }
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
                    "/" => page(
                        "Home",
                        "AGENT-LOOP-FIXTURE-MARKER welcome words",
                        &["/a", "/b"],
                    ),
                    "/a" => page(
                        "Alpha",
                        "the quixotic zephyr danced over quiet harbors and amber fields",
                        &[],
                    ),
                    "/b" => page("Beta", "mundane reporting about quarterly ledgers", &[]),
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
    let dir = std::env::temp_dir().join(format!("nyx-mcp-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup(db: &Path) {
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

async fn make_agent(auth: &PrincipalService<AnyStore>, name: &str, scopes: &[&str]) -> Principal {
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    let created = auth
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
    auth.authenticate(&created.api_key, T0).await.unwrap()
}

type TestRunning = rmcp::service::RunningService<rmcp::service::RoleClient, TestClient>;

async fn pair(
    services: Arc<McpServices>,
    principal: Principal,
    behaviour: ElicitBehaviour,
) -> TestRunning {
    let (server_io, client_io) = tokio::io::duplex(8192);
    tokio::spawn(async move {
        match NyxMcp::new(services, principal).serve(server_io).await {
            Ok(running) => {
                let _ = running.waiting().await;
            }
            Err(e) => eprintln!("mcp test server error: {e}"),
        }
    });
    TestClient { behaviour }
        .serve(client_io)
        .await
        .expect("client connects")
}

fn text_of(result: &rmcp::model::CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|c| match c {
            ContentBlock::Text(t) => Some(t.text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

async fn call_tool(
    client: &TestRunning,
    name: &str,
    args: Value,
) -> Result<rmcp::model::CallToolResult, String> {
    let arguments = match args {
        Value::Object(m) => m,
        other => {
            let mut m = serde_json::Map::new();
            m.insert("value".to_string(), other);
            m
        }
    };
    client
        .call_tool(CallToolRequestParams::new(name.to_string()).with_arguments(arguments))
        .await
        .map_err(|e| format!("protocol error: {e}"))
}

fn error_code(result: &rmcp::model::CallToolResult) -> Option<String> {
    let text = text_of(result);
    let v: Value = serde_json::from_str(&text).ok()?;
    v.get("error")?.get("code")?.as_str().map(str::to_string)
}

async fn services(tag: &str) -> (Arc<McpServices>, PathBuf) {
    let db = temp_db(tag);
    let services = McpServices::services_for(&db, FetchOptions::default())
        .await
        .unwrap();
    (services, db)
}

#[tokio::test]
async fn list_tools_contains_full_set() {
    let (services, db) = services("tools").await;
    let agent = make_agent(&services.auth, "tool-agent", &["scrape"]).await;
    let client = pair(services, agent, ElicitBehaviour::Approve).await;
    let tools = client.list_all_tools().await.expect("list tools");
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    for expected in [
        "scrape",
        "crawl_start",
        "job_get",
        "job_list",
        "job_cancel",
        "map",
        "extract",
        "session_create",
        "session_act",
        "session_close",
        "schedule_create",
        "schedule_list",
        "schedule_delete",
        "dataset_list",
        "dataset_items",
        "dataset_export",
        "dataset_reprocess",
        "recall",
        "monitor_create",
        "monitor_list",
        "monitor_diffs",
        "webhook_register",
        "webhook_list",
        "webhook_revoke",
        "principal_create",
        "principal_list",
        "principal_revoke",
        "answer",
        "search",
    ] {
        assert!(
            names.contains(&expected),
            "missing tool {expected} in {names:?}"
        );
    }
    cleanup(&db);
}

#[tokio::test]
async fn scrape_with_grant_and_ssrf_without() {
    let (services, db) = services("scrape").await;
    let base = serve_site();
    let granted = make_agent(&services.auth, "granted-agent", &["scrape", "net:private"]).await;
    let client = pair(Arc::clone(&services), granted, ElicitBehaviour::Approve).await;
    let result = call_tool(
        &client,
        "scrape",
        json!({"url": format!("{base}/"), "render": "never"}),
    )
    .await
    .expect("scrape call ok");
    assert_ne!(
        result.is_error,
        Some(true),
        "scrape failed: {}",
        text_of(&result)
    );
    assert!(text_of(&result).contains("AGENT-LOOP-FIXTURE-MARKER"));

    let ungranted = make_agent(&services.auth, "plain-agent", &["scrape"]).await;
    let client2 = pair(services, ungranted, ElicitBehaviour::Approve).await;
    let result2 = call_tool(
        &client2,
        "scrape",
        json!({"url": format!("{base}/"), "render": "never"}),
    )
    .await
    .expect("scrape call completes as tool error");
    assert_eq!(result2.is_error, Some(true));
    assert_eq!(error_code(&result2).as_deref(), Some("ssrf_blocked"));
    cleanup(&db);
}

#[tokio::test]
async fn elicitation_branches_gate_webhook_and_principal() {
    let (services, db) = services("elicit").await;
    let hook_args = json!({
        "url": "https://127.0.0.1/hook",
        "events": ["job.completed"],
        "secret": "0123456789abcdefXYZ"
    });

    // Approve → row created.
    let approver = make_agent(
        &services.auth,
        "approver",
        &["webhook:register", "net:private"],
    )
    .await;
    let client = pair(Arc::clone(&services), approver, ElicitBehaviour::Approve).await;
    let result = call_tool(&client, "webhook_register", hook_args.clone())
        .await
        .expect("call ok");
    assert_ne!(result.is_error, Some(true), "{}", text_of(&result));
    assert!(!text_of(&result).contains("0123456789abcdefXYZ"));
    assert_eq!(services.store.list_webhooks().await.unwrap().len(), 1);

    // Deny → elicitation_declined, row count unchanged.
    let denier = make_agent(
        &services.auth,
        "denier",
        &["webhook:register", "net:private"],
    )
    .await;
    let client = pair(Arc::clone(&services), denier, ElicitBehaviour::Deny).await;
    let result = call_tool(&client, "webhook_register", hook_args.clone())
        .await
        .expect("call ok");
    assert_eq!(result.is_error, Some(true));
    assert_eq!(error_code(&result).as_deref(), Some("elicitation_declined"));
    assert_eq!(services.store.list_webhooks().await.unwrap().len(), 1);

    // Incapable client → elicitation_unavailable, still no new row.
    let incapable = make_agent(
        &services.auth,
        "incapable",
        &["webhook:register", "net:private"],
    )
    .await;
    let client = pair(Arc::clone(&services), incapable, ElicitBehaviour::Incapable).await;
    let result = call_tool(&client, "webhook_register", hook_args)
        .await
        .expect("call ok");
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        error_code(&result).as_deref(),
        Some("elicitation_unavailable")
    );
    assert_eq!(services.store.list_webhooks().await.unwrap().len(), 1);

    // Scope check precedes the gate: no-admin principal_create →
    // authz_scope_missing (not an elicitation outcome).
    let noscope = make_agent(&services.auth, "noscope", &["job"]).await;
    let client = pair(Arc::clone(&services), noscope, ElicitBehaviour::Approve).await;
    let result = call_tool(
        &client,
        "principal_create",
        json!({"name": "sneaky", "kind": "agent", "scopes": ["admin"]}),
    )
    .await
    .expect("call ok");
    assert_eq!(error_code(&result).as_deref(), Some("authz_scope_missing"));
    assert!(services
        .store
        .get_principal_by_name("sneaky")
        .await
        .unwrap()
        .is_none());
    cleanup(&db);
}

#[tokio::test]
async fn config_required_tools_advertise_honestly() {
    let (services, db) = services("config").await;
    let agent = make_agent(
        &services.auth,
        "cfg-agent",
        &["session", "llm:egress", "scrape"],
    )
    .await;
    let client = pair(services, agent, ElicitBehaviour::Approve).await;
    // Phase 3 Batch 1: session_* tools are real handlers behind Gate B;
    // on hosts built without a session factory (this harness) they
    // stay honest configuration_required 503s, same as answer/search.
    for (tool, args) in [
        ("session_create", json!({})),
        ("session_close", json!({"session_id": "ses_none"})),
        (
            "answer",
            json!({"question": "what?", "url": "https://example.com/"}),
        ),
        ("search", json!({"query": "nyx"})),
    ] {
        let result = call_tool(&client, tool, args).await.expect("call ok");
        assert_eq!(result.is_error, Some(true), "{tool}: {}", text_of(&result));
        assert_eq!(
            error_code(&result).as_deref(),
            Some("configuration_required"),
            "{tool}: {}",
            text_of(&result)
        );
    }
    cleanup(&db);
}

#[tokio::test]
async fn resources_and_recall_over_fixture_corpus() {
    let (services, db) = services("resources").await;
    let base = serve_site();
    let agent = make_agent(
        &services.auth,
        "recall-agent",
        &["job", "scrape", "dataset", "net:private"],
    )
    .await;
    let client = pair(Arc::clone(&services), agent, ElicitBehaviour::Approve).await;

    // Seed via the agent's own crawl so the corpus is attributed
    // to this principal (recall/resources are caller-scoped, §6;
    // sync scrapes are unattributed and owner-visible only).
    let started = call_tool(
        &client,
        "crawl_start",
        json!({"spec": {"seeds": [format!("{base}/")], "max_pages": 10, "depth": 1, "dataset": "recall-ds"}}),
    )
    .await
    .expect("crawl_start ok");
    let started_body: Value = serde_json::from_str(&text_of(&started)).expect("crawl_start json");
    let crawl_job = started_body["job"]["id"]
        .as_str()
        .expect("job id")
        .to_string();
    let _ = crawl_job;
    let wcfg = WorkerConfig {
        politeness_delay_secs: 0,
        workers: 1,
        ..Default::default()
    };
    for _ in 0..32 {
        match services
            .jobs
            .run_worker_once("resources-seed", &wcfg, nyx_store::now_unix())
            .await
            .unwrap()
        {
            Some(_) => continue,
            None => break,
        }
    }
    let items = services
        .store
        .list_dataset_items_page("recall-ds", None, 50)
        .await
        .unwrap();
    let snapshot_id = items
        .iter()
        .find(|i| i.url_key.ends_with("/a"))
        .expect("crawl produced /a item")
        .snapshot_id
        .clone();

    let listed = client.list_all_resources().await.expect("list resources");
    assert!(
        listed
            .iter()
            .any(|r| r.uri == format!("snapshot://{snapshot_id}")),
        "snapshot resource not listed: {listed:?}"
    );
    let read = client
        .read_resource(ReadResourceRequestParams::new(format!(
            "snapshot://{snapshot_id}"
        )))
        .await
        .expect("read resource");
    let text = match &read.contents[0] {
        rmcp::model::ResourceContents::TextResourceContents { text, .. } => text.clone(),
        other => panic!("expected text contents, got {other:?}"),
    };
    assert!(text.contains("quixotic"), "{text}");

    let missing = client
        .read_resource(ReadResourceRequestParams::new(format!(
            "snapshot://sha256:{}",
            "0".repeat(64)
        )))
        .await;
    assert!(missing.is_err(), "unknown snapshot must error");

    let recall = call_tool(
        &client,
        "recall",
        json!({"query": "quixotic zephyr", "limit": 5}),
    )
    .await
    .expect("recall ok");
    let hits: Value = serde_json::from_str(&text_of(&recall)).expect("recall json");
    let arr = hits["hits"].as_array().expect("hits array");
    assert!(!arr.is_empty(), "recall returned no hits: {hits}");
    assert!(arr[0]["url"].as_str().unwrap_or_default().contains("/a"));
    cleanup(&db);
}

/// Counting fake LLM provider (P4R-3.2 transport leg).
struct CountingProvider {
    calls: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl nyx_llm::LlmProvider for CountingProvider {
    fn id(&self) -> &str {
        "fake"
    }
    async fn complete(
        &self,
        _req: &nyx_llm::CompletionRequest,
    ) -> Result<nyx_llm::Completion, nyx_llm::LlmError> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(nyx_llm::Completion {
            text: "should never be produced".to_string(),
            model: "fake-model".to_string(),
            finish_reason: Some("stop".to_string()),
            usage: nyx_llm::Usage::default(),
        })
    }
}

/// P4R-3.2 (Phase 4 Batch 0): MCP transport leg of the
/// `llm:egress` denial. An agent without the scope calling the
/// `answer` tool gets the typed scope denial
/// (`authz_scope_missing`), the provider counter stays 0, and a
/// deny audit row attributed to the agent (`llm.answer`) lands.
#[tokio::test]
async fn answer_mcp_egress_denied_zero_provider_calls_and_audit_row() {
    let (services, db) = services("answer-egress").await;
    let fake = Arc::new(CountingProvider {
        calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let mut jobs =
        nyx_jobs::JobService::new(Arc::clone(&services.store), Arc::clone(&services.auth));
    jobs.set_llm_provider(Some(fake.clone() as Arc<dyn nyx_llm::LlmProvider>));
    let services = Arc::new(McpServices {
        sessions: None,
        store: Arc::clone(&services.store),
        jobs: Arc::new(jobs),
        auth: Arc::clone(&services.auth),
        monitors: Arc::clone(&services.monitors),
        fetch_options: services.fetch_options.clone(),
        codec: Arc::clone(&services.codec),
        consumed_gate_states: Arc::clone(&services.consumed_gate_states),
    });
    let agent = make_agent(&services.auth, "no-egress-mcp", &["scrape"]).await;
    let client = pair(services.clone(), agent.clone(), ElicitBehaviour::Approve).await;
    let result = call_tool(
        &client,
        "answer",
        json!({
            "question": "Are the trail boots waterproof?",
            "snapshot_ids": [format!("sha256:{}", "0".repeat(64))],
        }),
    )
    .await
    .expect("tool call returns a result");
    assert_eq!(
        error_code(&result).as_deref(),
        Some("authz_scope_missing"),
        "{}",
        text_of(&result)
    );
    assert_eq!(
        fake.calls.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "provider must not be called on an egress denial"
    );
    let audit = services.store.list_audit(100).await.unwrap();
    assert!(
        audit.iter().any(|r| r.principal_id == agent.id
            && r.action == "llm.answer"
            && r.decision == "deny"
            && r.detail_json.contains("llm:egress")),
        "deny audit row attributed to the agent: {audit:?}"
    );
    cleanup(&db);
}
