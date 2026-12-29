//! Batch 5 Item 4 HITL tests: Studio takeover reuses — never
//! replaces — the Phase 2 MRTR elicitation gate. Confirm-through-
//! elicitation for `session_act` evaluate executes exactly once on
//! approve; deny/unavailable fail closed with the driver untouched;
//! and a held human takeover lease does NOT satisfy elicitation for
//! agent actions (architecture §6.3): an incapable client still gets
//! `elicitation_unavailable`, and an approving client's batch still
//! rejects `conflict` while the human holds input.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use nyx_auth::PrincipalService;
use nyx_fetch::FetchOptions;
use nyx_iface::{Budget, CreatePrincipalRequest, Principal, PrincipalKind, Target};
use nyx_mcp::{McpServices, NyxMcp};
use nyx_session::{
    AuditSink, PrincipalAuditSink, SessionConfig, SessionDriver, SessionDriverFactory,
    SessionError, SessionService,
};
use nyx_store::{AnyStore, SqliteStore, StateStore};
use rmcp::model::{
    CallToolRequestParams, ClientCapabilities, ClientConfig, ContentBlock, ElicitRequestParams,
    ElicitResult, ElicitationAction, Implementation, ProtocolVersion,
};
use rmcp::service::{RequestContext, RoleClient};
use rmcp::{ClientHandler, ErrorData, ServiceExt};
use serde_json::{json, Value};

const T0: i64 = 1_788_000_000;

#[derive(Default)]
struct FakeInner {
    evaluated: AtomicU64,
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
        Ok(url.to_string())
    }
    async fn current_url(&self) -> Option<String> {
        None
    }
    async fn page_content(&mut self) -> Result<String, nyx_render::RenderError> {
        Ok("<html><body>hitl fixture</body></html>".to_string())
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
        self.inner.evaluated.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!("evaluated"))
    }
    async fn close_driver(&mut self) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
}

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
            Err(e) => eprintln!("hitl test server error: {e}"),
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

fn error_code(result: &rmcp::model::CallToolResult) -> Option<String> {
    let text = text_of(result);
    let v: Value = serde_json::from_str(&text).ok()?;
    v.get("error")?.get("code")?.as_str().map(str::to_string)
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

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("nyx-hitlgate-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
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

#[tokio::test]
async fn elicitation_gate_reused_and_takeover_never_satisfies_it() {
    // Store + services with a fake-driver session service attached.
    let db = temp_db("gate");
    let store = Arc::new(AnyStore::Sqlite(SqliteStore::connect(&db).await.unwrap()));
    store.init_schema().await.unwrap();
    let auth = Arc::new(PrincipalService::new(Arc::clone(&store)));
    let drivers = Arc::new(std::sync::Mutex::new(Vec::new()));
    let audit: Arc<dyn AuditSink> = Arc::new(PrincipalAuditSink::new(Arc::clone(&auth)));
    let sessions = Arc::new(SessionService::new(
        Arc::clone(&store),
        Arc::clone(&auth),
        audit,
        Arc::new(FakeFactory {
            drivers: Arc::clone(&drivers),
        }),
        SessionConfig::default(),
    ));
    // One store everywhere (the services_for pattern, single connection).
    let mut jobs_svc = nyx_jobs::JobService::new(Arc::clone(&store), Arc::clone(&auth));
    jobs_svc.configure_llm_from_operator_config().unwrap();
    let jobs = Arc::new(jobs_svc);
    let monitors = Arc::new(nyx_monitors::MonitorService::new(Arc::clone(&store)));
    let services = McpServices::from_parts_with_sessions(
        Arc::clone(&store),
        jobs,
        Arc::clone(&auth),
        monitors,
        FetchOptions::default(),
        Some(sessions.clone()),
    );

    let agent = make_agent(&auth, "gate-agent", &["session", "session:evaluate"]).await;
    // Create the session through the MCP tool (plain create is not gated).
    let creator = pair(
        Arc::clone(&services),
        agent.clone(),
        ElicitBehaviour::Approve,
    )
    .await;
    let created = call_tool(&creator, "session_create", json!({}))
        .await
        .expect("create call");
    assert_ne!(created.is_error, Some(true), "{}", text_of(&created));
    let created_v: Value = serde_json::from_str(&text_of(&created)).unwrap_or(Value::Null);
    let session_id = created_v["id"]
        .as_str()
        .expect("session id in create result")
        .to_string();

    let eval_args = json!({
        "session_id": session_id,
        "actions": [{"type": "evaluate", "script": "1+1"}],
    });

    // Approve → executes exactly once through the Phase 2 gate.
    let approver = pair(
        Arc::clone(&services),
        agent.clone(),
        ElicitBehaviour::Approve,
    )
    .await;
    let result = call_tool(&approver, "session_act", eval_args.clone())
        .await
        .expect("approve call");
    assert_ne!(result.is_error, Some(true), "{}", text_of(&result));
    assert_eq!(
        drivers.lock().unwrap()[0].evaluated.load(Ordering::SeqCst),
        1
    );

    // Deny → elicitation_declined, driver untouched.
    let denier = pair(Arc::clone(&services), agent.clone(), ElicitBehaviour::Deny).await;
    let result = call_tool(&denier, "session_act", eval_args.clone())
        .await
        .expect("deny call");
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        error_code(&result).as_deref(),
        Some("elicitation_declined"),
        "{}",
        text_of(&result)
    );
    assert_eq!(
        drivers.lock().unwrap()[0].evaluated.load(Ordering::SeqCst),
        1
    );

    // Incapable client → elicitation_unavailable (fail-closed), untouched.
    let incapable = pair(
        Arc::clone(&services),
        agent.clone(),
        ElicitBehaviour::Incapable,
    )
    .await;
    let result = call_tool(&incapable, "session_act", eval_args.clone())
        .await
        .expect("incapable call");
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        error_code(&result).as_deref(),
        Some("elicitation_unavailable"),
        "{}",
        text_of(&result)
    );
    assert_eq!(
        drivers.lock().unwrap()[0].evaluated.load(Ordering::SeqCst),
        1
    );

    // Takeover held by the same principal: the gate is NOT satisfied
    // by takeover (architecture §6.3) — incapable still unavailable…
    // Real-clock base: session_act inside the service reads wall time,
    // so a synthetic past lease would read as idle-expired there.
    sessions
        .takeover_acquire_at(&agent, &session_id, nyx_store::now_unix())
        .await
        .unwrap();
    let incapable2 = pair(
        Arc::clone(&services),
        agent.clone(),
        ElicitBehaviour::Incapable,
    )
    .await;
    let result = call_tool(&incapable2, "session_act", eval_args.clone())
        .await
        .expect("incapable-under-takeover call");
    assert_eq!(
        error_code(&result).as_deref(),
        Some("elicitation_unavailable"),
        "{}",
        text_of(&result)
    );
    // …and an approving client's batch still rejects `conflict`
    // (the human lease blocks agent act; the gate approval does not
    // override the lease, and the lease does not replace the gate).
    let approver2 = pair(
        Arc::clone(&services),
        agent.clone(),
        ElicitBehaviour::Approve,
    )
    .await;
    let result = call_tool(&approver2, "session_act", eval_args.clone())
        .await
        .expect("approve-under-takeover call");
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        error_code(&result).as_deref(),
        Some("conflict"),
        "{}",
        text_of(&result)
    );
    assert_eq!(
        drivers.lock().unwrap()[0].evaluated.load(Ordering::SeqCst),
        1
    );

    // Release → approve path executes again exactly once.
    sessions
        .takeover_release_at(&agent, &session_id, nyx_store::now_unix())
        .await
        .unwrap();
    let approver3 = pair(
        Arc::clone(&services),
        agent.clone(),
        ElicitBehaviour::Approve,
    )
    .await;
    let result = call_tool(&approver3, "session_act", eval_args)
        .await
        .expect("approve-after-release call");
    assert_ne!(result.is_error, Some(true), "{}", text_of(&result));
    assert_eq!(
        drivers.lock().unwrap()[0].evaluated.load(Ordering::SeqCst),
        2
    );

    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}
