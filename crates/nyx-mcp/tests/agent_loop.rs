//! Batch 9 MCP agent-loop scored pack (WS9): ≥10 deterministic
//! scenarios over an in-process duplex MCP client + loopback fixture
//! site, with provisioned agent principals (scopes + budgets).
//!
//! Scoring (frozen before first run): pack score = passed/10 printed
//! as a table (visible in CI via `--nocapture`); per-scenario tokens
//! = (tool-request JSON bytes + tool-result text bytes) summed over
//! the scenario's MCP calls, reported as bytes/4. The budget-stop
//! scenario is a hard gate (must pass); the pack asserts ≥9/10
//! (roadmap ≥90% target) and reports the actual score honestly.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;

use nyx_fetch::FetchOptions;
use nyx_iface::{Budget, CreatePrincipalRequest, Principal, PrincipalKind};
use nyx_jobs::WorkerConfig;
use nyx_mcp::{McpServices, NyxMcp};
use nyx_store::{now_unix, AuthStore as _, StateStore};
use rmcp::model::{
    CallToolRequestParams, ClientCapabilities, ClientConfig, ContentBlock, ElicitRequestParams,
    ElicitResult, ElicitationAction, Implementation, ProtocolVersion,
};
use rmcp::service::{RequestContext, RoleClient};
use rmcp::{ClientHandler, ErrorData, ServiceExt};
use serde_json::{json, Value};

const T0: i64 = 1_782_000_000;

#[derive(Clone, Copy, PartialEq)]
enum ElicitBehaviour {
    Approve,
    Deny,
}

#[derive(Clone)]
struct TestClient {
    behaviour: ElicitBehaviour,
}

impl ClientHandler for TestClient {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::builder().enable_elicitation().build(),
            Implementation::new("nyx-agent-loop-client", env!("CARGO_PKG_VERSION")),
        )
        .with_protocol_version(ProtocolVersion::V_2026_07_28)
    }

    async fn create_elicitation(
        &self,
        _request: ElicitRequestParams,
        _context: RequestContext<RoleClient>,
    ) -> Result<ElicitResult, ErrorData> {
        match self.behaviour {
            // Deny still *accepts* the elicitation with decision=deny
            // (the gate reads the form answer), mirroring mcp_surface.
            ElicitBehaviour::Approve => Ok(ElicitResult::new(ElicitationAction::Accept)
                .with_content(json!({"decision": "approve"}))),
            ElicitBehaviour::Deny => Ok(ElicitResult::new(ElicitationAction::Accept)
                .with_content(json!({"decision": "deny"}))),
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
    let dir = std::env::temp_dir().join(format!(
        "nyx-agentloop-{tag}-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

type TestRunning = rmcp::service::RunningService<rmcp::service::RoleClient, TestClient>;

struct Harness {
    services: Arc<McpServices>,
    client: Option<TestRunning>,
    tokens_bytes: u64,
}

impl Harness {
    async fn call(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let arguments = match args {
            Value::Object(m) => m,
            other => {
                let mut m = serde_json::Map::new();
                m.insert("value".to_string(), other);
                m
            }
        };
        let req_bytes = serde_json::to_vec(&arguments)
            .map(|b| b.len() as u64)
            .unwrap_or(0);
        let client = self.client.as_ref().expect("client paired");
        let result = client
            .call_tool(CallToolRequestParams::new(name.to_string()).with_arguments(arguments))
            .await
            .map_err(|e| format!("protocol error calling {name}: {e}"))?;
        let text = result
            .content
            .iter()
            .filter_map(|c| match c {
                ContentBlock::Text(t) => Some(t.text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.tokens_bytes += req_bytes + text.len() as u64;
        serde_json::from_str(&text)
            .map_err(|e| format!("tool {name} returned non-JSON: {e}: {text}"))
    }

    async fn call_ok(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let v = self.call(name, args).await?;
        if let Some(code) = v
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|c| c.as_str())
        {
            return Err(format!("{name} failed: {code}: {v}"));
        }
        Ok(v)
    }

    async fn drain_jobs(&self) -> Result<(), String> {
        let cfg = WorkerConfig {
            politeness_delay_secs: 0,
            workers: 1,
            ..Default::default()
        };
        for _ in 0..32 {
            match self
                .services
                .jobs
                .run_worker_once("agent-loop-worker", &cfg, now_unix())
                .await
            {
                Ok(Some(_)) => continue,
                Ok(None) => return Ok(()),
                Err(e) => return Err(format!("worker: {e}")),
            }
        }
        Err("jobs did not drain within 32 iterations".into())
    }
}

async fn make_agent(
    services: &McpServices,
    name: &str,
    scopes: &[&str],
    budget: Budget,
) -> Result<Principal, String> {
    let owner = services
        .auth
        .bootstrap_owner(T0)
        .await
        .map_err(|e| e.to_string())?;
    let created = services
        .auth
        .create_principal(
            &CreatePrincipalRequest {
                name: name.to_string(),
                kind: PrincipalKind::Agent,
                scopes: scopes.iter().map(|s| s.to_string()).collect(),
                budget,
            },
            &owner,
            T0,
        )
        .await
        .map_err(|e| e.to_string())?;
    services
        .auth
        .authenticate(&created.api_key, T0)
        .await
        .map_err(|e| e.to_string())
}

async fn harness(
    tag: &str,
    scopes: &[&str],
    budget: Budget,
    behaviour: ElicitBehaviour,
) -> Result<Harness, String> {
    let db = temp_db(tag);
    let services = McpServices::services_for(&db, FetchOptions::default())
        .await
        .map_err(|e| e.to_string())?;
    let principal = make_agent(&services, &format!("agent-{tag}"), scopes, budget).await?;
    let (server_io, client_io) = tokio::io::duplex(8192);
    let svc = Arc::clone(&services);
    tokio::spawn(async move {
        match NyxMcp::new(svc, principal).serve(server_io).await {
            Ok(running) => {
                let _ = running.waiting().await;
            }
            Err(e) => eprintln!("agent-loop server error: {e}"),
        }
    });
    let client = TestClient { behaviour }
        .serve(client_io)
        .await
        .map_err(|e| format!("client connect: {e}"))?;
    Ok(Harness {
        services,
        client: Some(client),
        tokens_bytes: 0,
    })
}

fn chk(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.to_string())
    }
}

type ScenarioResult = Result<(u64, String), (u64, String)>;

async fn scen_scrape_extract(fixture: &str) -> ScenarioResult {
    let mut h = match harness(
        "scrape",
        &["scrape", "extract", "net:private"],
        Budget::default(),
        ElicitBehaviour::Approve,
    )
    .await
    {
        Ok(h) => h,
        Err(e) => return Err((0, e)),
    };
    let page = match h
        .call_ok("scrape", json!({"url": format!("{fixture}/")}))
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    if let Err(e) = chk(
        page["markdown"]
            .as_str()
            .unwrap_or("")
            .contains("AGENT-LOOP-FIXTURE-MARKER"),
        "scrape markdown missing marker",
    ) {
        return Err((h.tokens_bytes, e));
    }
    let extracted = match h
        .call_ok(
            "extract",
            json!({
                "url": format!("{fixture}/"),
                "schema": {
                    "type": "object",
                    "properties": {"title": {"type": "string", "x-css": "h1"}},
                    "required": ["title"],
                },
                "strategy": "css",
            }),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    let title = extracted["records"][0]["data"]["title"]
        .as_str()
        .unwrap_or("");
    if let Err(e) = chk(title.contains("Home"), &format!("extract title: {title}")) {
        return Err((h.tokens_bytes, e));
    }
    Ok((h.tokens_bytes, "title extracted".into()))
}

async fn scen_crawl_poll(fixture: &str) -> ScenarioResult {
    let mut h = match harness(
        "crawl",
        &["job", "net:private"],
        Budget::default(),
        ElicitBehaviour::Approve,
    )
    .await
    {
        Ok(h) => h,
        Err(e) => return Err((0, e)),
    };
    let started = match h
        .call_ok(
            "crawl_start",
            json!({"spec": {"seeds": [format!("{fixture}/")], "max_pages": 10, "depth": 1, "dataset": "loop-crawl"}}),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    let job_id = started["job"]["id"].as_str().unwrap_or("").to_string();
    if let Err(e) = h.drain_jobs().await {
        return Err((h.tokens_bytes, e));
    }
    let job = match h.call_ok("job_get", json!({"id": job_id})).await {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    if let Err(e) = chk(
        job["state"] == json!("completed") && job["stats"]["pages"].as_u64().unwrap_or(0) >= 2,
        &format!("crawl not completed with pages: {job}"),
    ) {
        return Err((h.tokens_bytes, e));
    }
    Ok((h.tokens_bytes, format!("pages={}", job["stats"]["pages"])))
}

async fn scen_export_csv(fixture: &str) -> ScenarioResult {
    let mut h = match harness(
        "export",
        &["job", "dataset", "dataset:export", "net:private"],
        Budget::default(),
        ElicitBehaviour::Approve,
    )
    .await
    {
        Ok(h) => h,
        Err(e) => return Err((0, e)),
    };
    let started = match h
        .call_ok(
            "crawl_start",
            json!({"spec": {"seeds": [format!("{fixture}/")], "max_pages": 10, "depth": 1, "dataset": "loop-exp"}}),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    let crawl_id = started["job"]["id"].as_str().unwrap_or("").to_string();
    if let Err(e) = h.drain_jobs().await {
        return Err((h.tokens_bytes, e));
    }
    let exported = match h
        .call_ok(
            "dataset_export",
            json!({"dataset": "loop-exp", "format": "csv"}),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    let export_id = exported["job"]["id"].as_str().unwrap_or("").to_string();
    if let Err(e) = h.drain_jobs().await {
        return Err((h.tokens_bytes, e));
    }
    // Shortcut (documented): MCP has no artifact-download tool, so
    // the artefact bytes are read from the store via the export
    // job's recorded artifact_snapshot_id.
    let _ = crawl_id;
    let events = match h.services.store.list_job_events(&export_id, 0, 50).await {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e.to_string())),
    };
    let snap_id = events
        .iter()
        .rev()
        .find(|e| e.kind == "export")
        .and_then(|e| {
            serde_json::from_str::<Value>(&e.payload)
                .ok()
                .and_then(|v| v["artifact_snapshot_id"].as_str().map(str::to_string))
        });
    let Some(snap_id) = snap_id else {
        return Err((
            h.tokens_bytes,
            "export job recorded no artifact_snapshot_id".into(),
        ));
    };
    let bytes = match h.services.store.get_snapshot_body(&snap_id).await {
        Ok(Some(b)) => b,
        Ok(None) => return Err((h.tokens_bytes, "artifact blob missing".into())),
        Err(e) => return Err((h.tokens_bytes, e.to_string())),
    };
    let csv = String::from_utf8_lossy(&bytes).into_owned();
    let items = match h
        .services
        .store
        .list_dataset_items_page("loop-exp", None, 50)
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e.to_string())),
    };
    let lines = csv.lines().filter(|l| !l.trim().is_empty()).count();
    if let Err(e) = chk(
        lines == items.len() + 1 && csv.contains("127.0.0.1"),
        &format!("csv lines={lines} items={} csv={csv:?}", items.len()),
    ) {
        return Err((h.tokens_bytes, e));
    }
    Ok((h.tokens_bytes, format!("csv rows={}", items.len())))
}

async fn scen_schedule_fire(fixture: &str) -> ScenarioResult {
    let mut h = match harness(
        "sched",
        &["job", "net:private"],
        Budget::default(),
        ElicitBehaviour::Approve,
    )
    .await
    {
        Ok(h) => h,
        Err(e) => return Err((0, e)),
    };
    let created = match h
        .call_ok(
            "schedule_create",
            json!({
                "op": "crawl",
                "cron": "* * * * *",
                "spec": {"seeds": [format!("{fixture}/")], "dataset": "loop-sched", "max_pages": 10, "depth": 1},
            }),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    let sched_id = created["id"].as_str().unwrap_or("").to_string();
    // Fire exactly as the serve scheduler loop would.
    let recs = match h.services.store.list_schedules().await {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e.to_string())),
    };
    let Some(rec) = recs.iter().find(|r| r.id == sched_id) else {
        return Err((h.tokens_bytes, "schedule not stored".into()));
    };
    let next_due = rec.next_due;
    let cfg = WorkerConfig {
        politeness_delay_secs: 0,
        workers: 1,
        ..Default::default()
    };
    let fired = match h
        .services
        .jobs
        .tick("agent-loop-sched", &cfg, next_due)
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, format!("tick: {e}"))),
    };
    if let Err(e) = chk(fired.len() == 1, &format!("fired={fired:?}")) {
        return Err((h.tokens_bytes, e));
    }
    if let Err(e) = h.drain_jobs().await {
        return Err((h.tokens_bytes, e));
    }
    let job = match h.call_ok("job_get", json!({"id": fired[0]})).await {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    if let Err(e) = chk(
        job["state"] == json!("completed"),
        &format!("scheduled job not completed: {job}"),
    ) {
        return Err((h.tokens_bytes, e));
    }
    Ok((h.tokens_bytes, "schedule fired + completed".into()))
}

async fn scen_recall(fixture: &str) -> ScenarioResult {
    // Corpus-scoped recall (§6): seed via a crawl job (sync scrapes
    // carry no job attribution and are owner-visible only), with the
    // /b page as a distractor in the same corpus. The relevant page
    // must rank first for its query, and the distractor must rank
    // first for its own — ranking over a multi-page corpus, not a
    // single-document smoke (QA item 8).
    let mut h = match harness(
        "recall",
        &["job", "dataset", "net:private"],
        Budget::default(),
        ElicitBehaviour::Approve,
    )
    .await
    {
        Ok(h) => h,
        Err(e) => return Err((0, e)),
    };
    let started = match h
        .call_ok(
            "crawl_start",
            json!({"spec": {"seeds": [format!("{fixture}/")], "max_pages": 10, "depth": 1, "dataset": "loop-recall"}}),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    let job_id = started["job"]["id"].as_str().unwrap_or("").to_string();
    if let Err(e) = h.drain_jobs().await {
        return Err((h.tokens_bytes, e));
    }
    let job = match h.call_ok("job_get", json!({"id": job_id})).await {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    if let Err(e) = chk(
        job["state"] == json!("completed"),
        &format!("seed crawl not completed: {job}"),
    ) {
        return Err((h.tokens_bytes, e));
    }

    let page = match h
        .call_ok("recall", json!({"query": "quixotic zephyr"}))
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    let hits = page["hits"].as_array().cloned().unwrap_or_default();
    let first_url = hits.first().and_then(|h| h["url"].as_str()).unwrap_or("");
    let relevant_first = !hits.is_empty()
        && first_url.ends_with("/a")
        && hits[0]["snippet"]
            .as_str()
            .unwrap_or("")
            .contains("quixotic");
    if let Err(e) = chk(
        relevant_first,
        &format!("relevant page must rank first (distractor /b in corpus): {page}"),
    ) {
        return Err((h.tokens_bytes, e));
    }

    // The distractor really is in the corpus: its own terms rank it
    // first, proving the first assertion ranked a multi-page corpus.
    let page_b = match h
        .call_ok("recall", json!({"query": "quarterly ledgers"}))
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    let hits_b = page_b["hits"].as_array().cloned().unwrap_or_default();
    let first_b = hits_b.first().and_then(|h| h["url"].as_str()).unwrap_or("");
    if let Err(e) = chk(
        first_b.ends_with("/b"),
        &format!("distractor must rank first for its own terms: {page_b}"),
    ) {
        return Err((h.tokens_bytes, e));
    }
    Ok((
        h.tokens_bytes,
        "relevant-first over distractor corpus".into(),
    ))
}

async fn scen_webhook_approve(_fixture: &str) -> ScenarioResult {
    let mut h = match harness(
        "whapprove",
        &["webhook:register", "net:private"],
        Budget::default(),
        ElicitBehaviour::Approve,
    )
    .await
    {
        Ok(h) => h,
        Err(e) => return Err((0, e)),
    };
    let registered = match h
        .call(
            "webhook_register",
            json!({
                "url": "https://127.0.0.1/hook",
                "events": ["job.completed"],
                "secret": "0123456789abcdef-secret",
            }),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    let text = registered.to_string();
    if let Err(e) = chk(
        registered.get("error").is_none() && !text.contains("0123456789abcdef-secret"),
        &format!("webhook_register: {registered}"),
    ) {
        return Err((h.tokens_bytes, e));
    }
    let hooks = match h.services.store.list_webhooks().await {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e.to_string())),
    };
    if let Err(e) = chk(
        hooks.iter().any(|w| w.url == "https://127.0.0.1/hook"),
        "webhook row stored",
    ) {
        return Err((h.tokens_bytes, e));
    }
    Ok((h.tokens_bytes, "registered via elicitation approve".into()))
}

async fn scen_budget_stop(fixture: &str) -> ScenarioResult {
    let mut h = match harness(
        "budget",
        &["job", "net:private"],
        Budget {
            max_pages_per_day: Some(2),
            max_requests_per_day: None,
            llm_calls_per_day: None,
            llm_tokens_per_day: None,
        },
        ElicitBehaviour::Approve,
    )
    .await
    {
        Ok(h) => h,
        Err(e) => return Err((0, e)),
    };
    // Loop submit+execute until the budget gate denies — robust to
    // the exact estimate formula, and the denial must create no job.
    let mut denied = false;
    for _ in 0..4 {
        let before = match h.call_ok("job_list", json!({"limit": 50})).await {
            Ok(v) => v["data"].as_array().map(|a| a.len()).unwrap_or(0),
            Err(e) => return Err((h.tokens_bytes, e)),
        };
        let attempt = h
            .call(
                "crawl_start",
                json!({"spec": {"seeds": [format!("{fixture}/a")], "max_pages": 2, "depth": 0, "dataset": "loop-budget"}}),
            )
            .await;
        let attempt = match attempt {
            Ok(v) => v,
            Err(e) => return Err((h.tokens_bytes, e)),
        };
        if let Some(code) = attempt["error"]["code"].as_str() {
            if code == "budget_exceeded" {
                let after = match h.call_ok("job_list", json!({"limit": 50})).await {
                    Ok(v) => v["data"].as_array().map(|a| a.len()).unwrap_or(0),
                    Err(e) => return Err((h.tokens_bytes, e)),
                };
                if let Err(e) = chk(before == after, "denied submit created a job") {
                    return Err((h.tokens_bytes, e));
                }
                denied = true;
                break;
            }
            return Err((
                h.tokens_bytes,
                format!("unexpected submit error: {attempt}"),
            ));
        }
        if let Err(e) = h.drain_jobs().await {
            return Err((h.tokens_bytes, e));
        }
    }
    if let Err(e) = chk(denied, "budget gate never denied a submit") {
        return Err((h.tokens_bytes, e));
    }
    Ok((
        h.tokens_bytes,
        "budget_exceeded gate held, no job created".into(),
    ))
}

async fn scen_scope_deny(_fixture: &str) -> ScenarioResult {
    let mut h = match harness(
        "scope",
        &["scrape"],
        Budget::default(),
        ElicitBehaviour::Approve,
    )
    .await
    {
        Ok(h) => h,
        Err(e) => return Err((0, e)),
    };
    let attempt = match h
        .call(
            "principal_create",
            json!({"name": "nope-agent", "kind": "agent", "scopes": []}),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    if let Err(e) = chk(
        attempt["error"]["code"] == json!("authz_scope_missing"),
        &format!("expected authz_scope_missing: {attempt}"),
    ) {
        return Err((h.tokens_bytes, e));
    }
    let existing = h
        .services
        .store
        .get_principal_by_name("nope-agent")
        .await
        .map_err(|e| (h.tokens_bytes, e.to_string()));
    match existing {
        Ok(None) => Ok((h.tokens_bytes, "denied before gate, nothing created".into())),
        Ok(Some(_)) => Err((
            h.tokens_bytes,
            "principal was created despite scope deny".into(),
        )),
        Err(e) => Err(e),
    }
}

async fn scen_elicitation_deny(_fixture: &str) -> ScenarioResult {
    let mut h = match harness(
        "whdeny",
        &["webhook:register", "net:private"],
        Budget::default(),
        ElicitBehaviour::Deny,
    )
    .await
    {
        Ok(h) => h,
        Err(e) => return Err((0, e)),
    };
    let attempt = match h
        .call(
            "webhook_register",
            json!({
                "url": "https://127.0.0.1/hook",
                "events": ["job.completed"],
                "secret": "0123456789abcdef-secret",
            }),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    if let Err(e) = chk(
        attempt["error"]["code"] == json!("elicitation_declined"),
        &format!("expected elicitation_declined: {attempt}"),
    ) {
        return Err((h.tokens_bytes, e));
    }
    let hooks = match h.services.store.list_webhooks().await {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e.to_string())),
    };
    if let Err(e) = chk(hooks.is_empty(), "deny must not mutate") {
        return Err((h.tokens_bytes, e));
    }
    Ok((h.tokens_bytes, "deny blocked mutation".into()))
}

async fn scen_map_links(fixture: &str) -> ScenarioResult {
    let mut h = match harness(
        "map",
        &["scrape", "net:private"],
        Budget::default(),
        ElicitBehaviour::Approve,
    )
    .await
    {
        Ok(h) => h,
        Err(e) => return Err((0, e)),
    };
    let mapped = match h
        .call_ok("map", json!({"url": format!("{fixture}/")}))
        .await
    {
        Ok(v) => v,
        Err(e) => return Err((h.tokens_bytes, e)),
    };
    let links: Vec<String> = mapped["links"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if let Err(e) = chk(
        links.iter().any(|l| l.ends_with("/a")) && links.iter().any(|l| l.ends_with("/b")),
        &format!("map links: {links:?}"),
    ) {
        return Err((h.tokens_bytes, e));
    }
    Ok((h.tokens_bytes, format!("{} links", links.len())))
}

#[tokio::test]
async fn agent_loop_pack() {
    let fixture = serve_site();
    let mut results: Vec<(String, bool, u64, String)> = Vec::new();

    macro_rules! run {
        ($name:expr, $fut:expr) => {{
            let (tokens, passed, note) = match $fut.await {
                Ok((t, note)) => (t, true, note),
                Err((t, note)) => (t, false, note),
            };
            results.push(($name.to_string(), passed, tokens, note));
        }};
    }

    run!("scrape_and_extract_title", scen_scrape_extract(&fixture));
    run!(
        "crawl_small_site_poll_to_completion",
        scen_crawl_poll(&fixture)
    );
    run!("dataset_export_csv_after_crawl", scen_export_csv(&fixture));
    run!("schedule_create_and_fire", scen_schedule_fire(&fixture));
    run!("recall_finds_seeded_page", scen_recall(&fixture));
    run!(
        "webhook_register_with_elicitation_approve",
        scen_webhook_approve(&fixture)
    );
    run!("budget_stop_runaway", scen_budget_stop(&fixture));
    run!(
        "scope_deny_principal_create_without_admin",
        scen_scope_deny(&fixture)
    );
    run!(
        "elicitation_deny_blocks_mutation",
        scen_elicitation_deny(&fixture)
    );
    run!("map_links_only", scen_map_links(&fixture));

    let passed = results.iter().filter(|r| r.1).count();
    let total_tokens: u64 = results.iter().map(|r| r.2).sum();
    eprintln!(
        "AGENT-LOOP PACK SCORE: {passed}/{} (tokens≈{} bytes/4={:.0} est.)",
        results.len(),
        total_tokens,
        total_tokens as f64 / 4.0
    );
    for (name, ok, tokens, note) in &results {
        eprintln!(
            "AGENTLOOP {name} {} tokens_bytes={} tokens_est={:.1} note={}",
            if *ok { "ok" } else { "FAIL" },
            tokens,
            *tokens as f64 / 4.0,
            note
        );
    }
    // Persist machine-readable results next to the workspace target
    // dir for the docs step to quote (best-effort).
    let results_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/agent-loop-results.json");
    let _ = std::fs::write(
        &results_path,
        serde_json::to_string_pretty(&json!({
            "passed": passed,
            "total": results.len(),
            "scenarios": results.iter().map(|(n, ok, t, note)| json!({
                "name": n, "passed": ok, "tokens_bytes": t, "note": note,
            })).collect::<Vec<_>>(),
        }))
        .unwrap_or_default(),
    );

    let budget_ok = results
        .iter()
        .find(|r| r.0 == "budget_stop_runaway")
        .map(|r| r.1)
        .unwrap_or(false);
    assert!(budget_ok, "HARD GATE: budget_stop_runaway must pass");
    assert!(
        passed * 10 >= 9 * results.len(),
        "pack score {passed}/{} below 90% target:\n{}",
        results.len(),
        results
            .iter()
            .map(|r| format!("{}={} ({})", r.0, if r.1 { "ok" } else { "FAIL" }, r.3))
            .collect::<Vec<_>>()
            .join("\n")
    );
}
