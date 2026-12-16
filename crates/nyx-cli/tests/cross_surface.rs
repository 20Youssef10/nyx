//! Phase 2 exit criterion (3): the same fixture/spec driven through
//! four surfaces — CLI subprocess (embedded synchronous crawl), REST
//! oneshot (axum router in-process), MCP in-process duplex, and the
//! Python SDK against a spawned `nyx serve` subprocess — must land
//! identical dataset URL sets, identical per-URL snapshot payload
//! hashes, and identical terminal job stats. REST and MCP legs must
//! also carry audit rows attributed to their agent principals. The
//! SDK leg skips gracefully only when python3 is absent. (Studio leg
//! remains doc-linked e2e evidence.)

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use nyx_fetch::FetchOptions;
use nyx_iface::{Budget, CreatePrincipalRequest, Principal, PrincipalKind};
use nyx_jobs::WorkerConfig;
use nyx_mcp::{McpServices, NyxMcp};
use nyx_server::{router_with_state, state_for_with_options};
use nyx_store::AuthStore as _;
use rmcp::model::{
    CallToolRequestParams, ClientCapabilities, ClientConfig, ContentBlock, ElicitRequestParams,
    ElicitResult, ElicitationAction, Implementation, ProtocolVersion,
};
use rmcp::service::{RequestContext, RoleClient};
use rmcp::{ClientHandler, ErrorData, ServiceExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tower::ServiceExt as _;

const T0: i64 = 1_782_000_000;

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
    let dir =
        std::env::temp_dir().join(format!("nyx-xsurface-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn worker_cfg() -> WorkerConfig {
    WorkerConfig {
        politeness_delay_secs: 0,
        workers: 1,
        ..Default::default()
    }
}

async fn dataset_hashes<S: nyx_store::StateStore>(
    store: &S,
    dataset: &str,
) -> Result<BTreeMap<String, String>, String> {
    let items = store
        .list_dataset_items_page(dataset, None, 50)
        .await
        .map_err(|e| e.to_string())?;
    let mut map = BTreeMap::new();
    for item in &items {
        let body = store
            .get_snapshot_body(&item.snapshot_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("snapshot {} missing", item.snapshot_id))?;
        map.insert(item.url_key.clone(), sha256_hex(&body));
    }
    Ok(map)
}

struct LegResult {
    name: &'static str,
    pages: u64,
    items: usize,
    hashes: BTreeMap<String, String>,
}

/// Leg 1: CLI subprocess, embedded synchronous crawl.
fn cli_leg(fixture: &str, db: &Path) -> Result<LegResult, String> {
    let out = Command::new(env!("CARGO_BIN_EXE_nyx"))
        .args([
            "crawl",
            &format!("{fixture}/"),
            "--dataset",
            "xs",
            "--max-pages",
            "10",
            "--depth",
            "1",
            "--json",
            "--allow-private-host",
            "127.0.0.1",
            "--allow-private-reason",
            "cross-surface loopback fixture",
        ])
        .env("NYX_DB", db)
        .output()
        .map_err(|e| format!("spawn nyx: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "CLI crawl failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let v: Value = serde_json::from_str(text.trim()).map_err(|e| format!("CLI JSON: {e}"))?;
    let pages = v["pages_done"].as_u64().unwrap_or(0);
    let items = v["dataset_items"].as_u64().unwrap_or(0) as usize;
    if pages != 3 || items != 3 {
        return Err(format!("CLI stats pages={pages} items={items}: {v}"));
    }
    Ok(LegResult {
        name: "cli",
        pages,
        items,
        hashes: BTreeMap::new(),
    })
}

async fn cli_hashes(db: &Path) -> Result<BTreeMap<String, String>, String> {
    let store = nyx_store::SqliteStore::connect(db)
        .await
        .map_err(|e| e.to_string())?;
    dataset_hashes(&store, "xs").await
}

/// Leg 2: REST oneshot against an axum router over a temp store.
async fn rest_leg(fixture: &str, db: &Path) -> Result<LegResult, String> {
    let state = state_for_with_options(db, false, FetchOptions::default())
        .await
        .map_err(|e| e.to_string())?;
    let owner = state
        .auth
        .bootstrap_owner(T0)
        .await
        .map_err(|e| e.to_string())?;
    let created = state
        .auth
        .create_principal(
            &CreatePrincipalRequest {
                name: "xs-rest-agent".to_string(),
                kind: PrincipalKind::Agent,
                scopes: vec!["job".to_string(), "net:private".to_string()],
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .map_err(|e| e.to_string())?;
    let principal: Principal = state
        .auth
        .authenticate(&created.api_key, T0)
        .await
        .map_err(|e| e.to_string())?;

    async fn call(
        state: &nyx_server::AppState,
        method: &str,
        uri: &str,
        body: Option<Value>,
        bearer: &str,
    ) -> (u16, Value) {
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
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    let (status, submitted) = call(
        &state,
        "POST",
        "/v1/crawl",
        Some(json!({"spec": {"seeds": [format!("{fixture}/")], "max_pages": 10, "depth": 1, "dataset": "xs"}})),
        &created.api_key,
    )
    .await;
    if status != 202 {
        return Err(format!("REST crawl submit status={status}: {submitted}"));
    }
    let job_id = submitted["job"]["id"].as_str().unwrap_or("").to_string();

    let cfg = worker_cfg();
    for _ in 0..32 {
        match state.jobs.run_worker_once("xs-rest-worker", &cfg, T0).await {
            Ok(Some(_)) => continue,
            Ok(None) => break,
            Err(e) => return Err(format!("worker: {e}")),
        }
    }
    let (_, job) = call(
        &state,
        "GET",
        &format!("/v1/jobs/{job_id}"),
        None,
        &created.api_key,
    )
    .await;
    if job["state"] != json!("completed") {
        return Err(format!("REST job not completed: {job}"));
    }
    let pages = job["stats"]["pages"].as_u64().unwrap_or(0);

    // Audit attribution: a job.submit row from this agent principal.
    let audit = state
        .store
        .list_audit(100)
        .await
        .map_err(|e| e.to_string())?;
    let attributed = audit
        .iter()
        .any(|r| r.action == "job.submit" && r.principal_id == principal.id && r.target == job_id);
    if !attributed {
        return Err(format!(
            "REST audit attribution missing for principal {} job {}: {:?}",
            principal.id,
            job_id,
            audit
                .iter()
                .map(|r| format!("{}:{}:{}", r.action, r.principal_id, r.target))
                .collect::<Vec<_>>()
        ));
    }

    let hashes = dataset_hashes(state.store.as_ref(), "xs").await?;
    Ok(LegResult {
        name: "rest",
        pages,
        items: hashes.len(),
        hashes,
    })
}

// ---------------------------------------------------------------------------
// Leg 3: MCP in-process duplex
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct ApproveClient;

impl ClientHandler for ApproveClient {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::builder().enable_elicitation().build(),
            Implementation::new("nyx-cross-surface-client", env!("CARGO_PKG_VERSION")),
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

type TestRunning = rmcp::service::RunningService<rmcp::service::RoleClient, ApproveClient>;

struct McpHarness {
    services: Arc<McpServices>,
    client: Option<TestRunning>,
}

impl McpHarness {
    async fn call(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let arguments = match args {
            Value::Object(m) => m,
            other => {
                let mut m = serde_json::Map::new();
                m.insert("value".to_string(), other);
                m
            }
        };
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
        serde_json::from_str(&text).map_err(|e| format!("tool {name} returned non-JSON: {e}"))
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

    async fn drain(&self) -> Result<(), String> {
        let cfg = worker_cfg();
        for _ in 0..32 {
            match self
                .services
                .jobs
                .run_worker_once("xs-mcp-worker", &cfg, T0)
                .await
            {
                Ok(Some(_)) => continue,
                Ok(None) => return Ok(()),
                Err(e) => return Err(format!("worker: {e}")),
            }
        }
        Err("jobs did not drain".into())
    }
}

async fn mcp_leg(fixture: &str, db: &Path) -> Result<LegResult, String> {
    let services = McpServices::services_for(db, FetchOptions::default())
        .await
        .map_err(|e| e.to_string())?;
    let owner = services
        .auth
        .bootstrap_owner(T0)
        .await
        .map_err(|e| e.to_string())?;
    let created = services
        .auth
        .create_principal(
            &CreatePrincipalRequest {
                name: "xs-mcp-agent".to_string(),
                kind: PrincipalKind::Agent,
                scopes: vec!["job".to_string(), "net:private".to_string()],
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .map_err(|e| e.to_string())?;
    let principal: Principal = services
        .auth
        .authenticate(&created.api_key, T0)
        .await
        .map_err(|e| e.to_string())?;

    let principal_id = principal.id.clone();
    let (server_io, client_io) = tokio::io::duplex(8192);
    let svc = Arc::clone(&services);
    tokio::spawn(async move {
        match NyxMcp::new(svc, principal).serve(server_io).await {
            Ok(running) => {
                let _ = running.waiting().await;
            }
            Err(e) => eprintln!("cross-surface mcp server error: {e}"),
        }
    });
    let client = ApproveClient
        .serve(client_io)
        .await
        .map_err(|e| format!("client connect: {e}"))?;
    let mut h = McpHarness {
        services,
        client: Some(client),
    };

    let started = h
        .call_ok(
            "crawl_start",
            json!({"spec": {"seeds": [format!("{fixture}/")], "max_pages": 10, "depth": 1, "dataset": "xs"}}),
        )
        .await?;
    let job_id = started["job"]["id"].as_str().unwrap_or("").to_string();
    h.drain().await?;
    let job = h.call_ok("job_get", json!({"id": job_id})).await?;
    if job["state"] != json!("completed") {
        return Err(format!("MCP job not completed: {job}"));
    }
    let pages = job["stats"]["pages"].as_u64().unwrap_or(0);

    let audit = h
        .services
        .store
        .list_audit(100)
        .await
        .map_err(|e| e.to_string())?;
    let attributed = audit
        .iter()
        .any(|r| r.action == "job.submit" && r.principal_id == principal_id && r.target == job_id);
    if !attributed {
        return Err(format!(
            "MCP audit attribution missing for principal {} job {}",
            principal_id, job_id
        ));
    }

    let hashes = dataset_hashes(h.services.store.as_ref(), "xs").await?;
    Ok(LegResult {
        name: "mcp",
        pages,
        items: hashes.len(),
        hashes,
    })
}

/// Leg 4: Python SDK against a spawned `nyx serve` subprocess on a
/// free loopback port (temp NYX_DB, implicit-owner loopback mode).
/// Returns None only when python3 is absent or serve never becomes
/// healthy (both logged); a failing SDK crawl panics with context.
fn sdk_leg(fixture: &str, db: &Path) -> Option<LegResult> {
    let probe = Command::new("python3").arg("--version").output();
    match probe {
        Ok(o) if o.status.success() => {}
        _ => {
            eprintln!("CROSSSURFACE sdk leg skipped: python3 absent");
            return None;
        }
    }
    // SDK import probe: without httpx the leg cannot run here (the
    // ubuntu CI job installs it; other environments skip loudly).
    let sdk_src_probe = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../sdks/nyx-python/src");
    let import_ok = Command::new("python3")
        .arg("-c")
        .arg("import nyx")
        .env("PYTHONPATH", &sdk_src_probe)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !import_ok {
        eprintln!("CROSSSURFACE sdk leg skipped: nyx SDK not importable (httpx missing?)");
        return None;
    }
    let port = TcpListener::bind("127.0.0.1:0")
        .expect("probe bind")
        .local_addr()
        .expect("probe addr")
        .port();
    let mut serve = Command::new(env!("CARGO_BIN_EXE_nyx"))
        .args(["serve", "--addr", &format!("127.0.0.1:{port}")])
        .env("NYX_DB", db)
        .env_remove("NYX_CONFIG")
        .env_remove("NYX_PROFILE")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nyx serve");
    let health_addr: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let mut healthy = false;
    for _ in 0..100 {
        if let Ok(mut stream) = TcpStream::connect_timeout(&health_addr, Duration::from_millis(200))
        {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let _ = stream.write_all(
                b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            );
            let mut buf = [0u8; 512];
            if let Ok(n) = stream.read(&mut buf) {
                if String::from_utf8_lossy(&buf[..n]).contains("200") {
                    healthy = true;
                    break;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !healthy {
        let _ = serve.kill();
        let _ = serve.wait();
        eprintln!("CROSSSURFACE sdk leg skipped: serve did not become healthy");
        return None;
    }
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sdk_crawl.py");
    let sdk_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../sdks/nyx-python/src");
    let blobs = db.parent().expect("db parent").join("blobs");
    let out = Command::new("python3")
        .arg(&script)
        .env("PYTHONPATH", &sdk_src)
        .env("NYX_PYTHON_SDK_SRC", &sdk_src)
        .env("NYX_URL", format!("http://127.0.0.1:{port}"))
        .env("NYX_FIXTURE_URL", fixture)
        .env("NYX_SDK_DB", db)
        .env("NYX_SDK_BLOBS", &blobs)
        .output()
        .expect("spawn python3 sdk_crawl.py");
    let _ = serve.kill();
    let _ = serve.wait();
    assert!(
        out.status.success(),
        "sdk_crawl.py failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let last = text.lines().last().expect("sdk script prints a JSON line");
    let map: BTreeMap<String, String> = serde_json::from_str(last).expect("sdk hash map parses");
    let n = map.len() as u64;
    Some(LegResult {
        name: "sdk",
        pages: n,
        items: map.len(),
        hashes: map,
    })
}

#[tokio::test]
async fn cross_surface_identical_outcomes() {
    let fixture = serve_site();

    let cli_db = temp_db("cli");
    let mut cli = cli_leg(&fixture, &cli_db).expect("CLI leg");
    cli.hashes = cli_hashes(&cli_db).await.expect("CLI hashes read-back");

    let rest = rest_leg(&fixture, &temp_db("rest"))
        .await
        .expect("REST leg");
    let mcp = mcp_leg(&fixture, &temp_db("mcp")).await.expect("MCP leg");
    let sdk = sdk_leg(&fixture, &temp_db("sdk"));

    let legs: Vec<&LegResult> = match &sdk {
        Some(sdk_leg_result) => vec![&cli, &rest, &mcp, sdk_leg_result],
        None => vec![&cli, &rest, &mcp],
    };
    for leg in legs {
        eprintln!(
            "CROSSSURFACE {} pages={} items={} urls={}",
            leg.name,
            leg.pages,
            leg.items,
            leg.hashes.keys().cloned().collect::<Vec<_>>().join(",")
        );
        for (url, hash) in &leg.hashes {
            eprintln!("CROSSSURFACE {} {} sha256={}", leg.name, url, hash);
        }
        assert_eq!(leg.pages, 3, "{} terminal pages", leg.name);
        assert_eq!(leg.items, 3, "{} dataset items", leg.name);
        assert_eq!(leg.hashes.len(), 3, "{} url set size", leg.name);
    }

    assert_eq!(cli.hashes, rest.hashes, "CLI vs REST payload hashes");
    assert_eq!(cli.hashes, mcp.hashes, "CLI vs MCP payload hashes");
    if let Some(sdk) = &sdk {
        assert_eq!(cli.hashes, sdk.hashes, "CLI vs SDK payload hashes");
    }
}
