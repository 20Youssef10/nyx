//! MCP-vs-CLI experiment (Phase 2 Batch 9, owner decision D9).
//!
//! PRE-REGISTERED COMPOSITE (frozen in this file before any run;
//! changing it after seeing results would invalidate the experiment):
//!
//! Tasks (same loopback fixture site, fresh store per surface):
//!   T1 scrape + extract title
//!   T2 crawl 3-page site + dataset count
//!   T3 export dataset as CSV, count rows
//! Surfaces: MCP (in-process duplex client, elicitation auto-approve)
//! vs CLI (`nyx` subprocess with `NYX_DB` temp store + grant flags).
//!
//! Tokens: MCP = sum over tool calls of (request JSON bytes +
//! result text bytes); CLI = sum over subprocesses of (stdout +
//! stderr bytes). Tokens reported as bytes/4 ("est. tokens").
//!
//! composite(surface) =
//!     success_rate * 50
//!   + token_efficiency * 25
//!   + speed * 25
//! where success_rate = passed/3,
//!       token_efficiency = clamp(min_tokens / tokens_surface, 0, 1),
//!       speed = clamp(min_time / time_surface, 0, 1)
//! (minima taken over the two surfaces; 0-byte/0-time guards → 1.0).
//!
//! Margin rule (D9, pre-committed 15 Dec 2026): if
//! cli_composite >= 0.8 * mcp_composite, the verdict recorded is
//! "MCP wedge not proven by this experiment — D9 demotion applies";
//! otherwise "MCP advantage ≥20% measured". This suite is
//! measurement only: it never changes product behaviour, and its
//! exit code is 0 on any completed run (infra errors are Err).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use nyx_fetch::FetchOptions;
use nyx_iface::{Budget, CreatePrincipalRequest, PrincipalKind};
use nyx_jobs::WorkerConfig;
use nyx_mcp::{McpServices, NyxMcp};
use nyx_store::StateStore as _;
use rmcp::model::{
    CallToolRequestParams, ClientCapabilities, ClientConfig, ContentBlock, ElicitRequestParams,
    ElicitResult, ElicitationAction, Implementation, ProtocolVersion,
};
use rmcp::service::{RequestContext, RoleClient};
use rmcp::{ClientHandler, ErrorData, ServiceExt};
use serde_json::{json, Value};

/// Parameters for [`run_agent_experiment`].
pub struct AgentExperimentParams {
    /// Built `nyx` binary for the CLI surface.
    pub binary: PathBuf,
    /// Optional output directory for experiment.json/methodology.md.
    pub out: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct TaskResult {
    name: &'static str,
    passed: bool,
    tokens_bytes: u64,
    millis: u128,
}

#[derive(Debug, Clone)]
struct SurfaceResult {
    surface: &'static str,
    tasks: Vec<TaskResult>,
}

impl SurfaceResult {
    fn passed(&self) -> usize {
        self.tasks.iter().filter(|t| t.passed).count()
    }
    fn tokens_bytes(&self) -> u64 {
        self.tasks.iter().map(|t| t.tokens_bytes).sum()
    }
    fn millis(&self) -> u128 {
        self.tasks.iter().map(|t| t.millis).sum()
    }
}

fn composite(surface: &SurfaceResult, other: &SurfaceResult) -> f64 {
    let success_rate = surface.passed() as f64 / surface.tasks.len() as f64;
    let min_tokens = surface.tokens_bytes().min(other.tokens_bytes()).max(1) as f64;
    let token_efficiency = (min_tokens / surface.tokens_bytes().max(1) as f64).clamp(0.0, 1.0);
    let min_time = surface.millis().min(other.millis()).max(1) as f64;
    let speed = (min_time / surface.millis().max(1) as f64).clamp(0.0, 1.0);
    success_rate * 50.0 + token_efficiency * 25.0 + speed * 25.0
}

// ---------------------------------------------------------------------------
// Shared loopback fixture (same pages/markers as the agent-loop pack)
// ---------------------------------------------------------------------------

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
        "nyx-experiment-{tag}-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("exp.db")
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "nyx-experiment-{tag}-dir-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// ---------------------------------------------------------------------------
// MCP surface
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct ApproveClient;

impl ClientHandler for ApproveClient {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::builder().enable_elicitation().build(),
            Implementation::new("nyx-bench-experiment", env!("CARGO_PKG_VERSION")),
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
    tokens_bytes: u64,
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
        let cfg = WorkerConfig {
            politeness_delay_secs: 0,
            workers: 1,
            ..Default::default()
        };
        for _ in 0..32 {
            match self
                .services
                .jobs
                .run_worker_once("experiment-worker", &cfg, crate::unix_now())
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

async fn run_mcp_surface(fixture: &str) -> Result<SurfaceResult, String> {
    let db = temp_db("mcp");
    let services = McpServices::services_for(&db, FetchOptions::default())
        .await
        .map_err(|e| e.to_string())?;
    let owner = services
        .auth
        .bootstrap_owner(crate::unix_now())
        .await
        .map_err(|e| e.to_string())?;
    let created = services
        .auth
        .create_principal(
            &CreatePrincipalRequest {
                name: "experiment-agent".to_string(),
                kind: PrincipalKind::Agent,
                scopes: [
                    "scrape",
                    "extract",
                    "job",
                    "dataset",
                    "dataset:export",
                    "net:private",
                ]
                .iter()
                .map(|s| s.to_string())
                .collect(),
                budget: Budget::default(),
            },
            &owner,
            crate::unix_now(),
        )
        .await
        .map_err(|e| e.to_string())?;
    let principal = services
        .auth
        .authenticate(&created.api_key, crate::unix_now())
        .await
        .map_err(|e| e.to_string())?;

    let (server_io, client_io) = tokio::io::duplex(8192);
    let svc = Arc::clone(&services);
    tokio::spawn(async move {
        match NyxMcp::new(svc, principal).serve(server_io).await {
            Ok(running) => {
                let _ = running.waiting().await;
            }
            Err(e) => eprintln!("experiment mcp server error: {e}"),
        }
    });
    let client = ApproveClient
        .serve(client_io)
        .await
        .map_err(|e| format!("client connect: {e}"))?;
    let mut h = McpHarness {
        services,
        client: Some(client),
        tokens_bytes: 0,
    };

    let mut tasks: Vec<TaskResult> = Vec::new();
    // T1 scrape + extract title.
    let t0 = Instant::now();
    let start_tokens = h.tokens_bytes;
    let t1: Result<(), String> = async {
        let page = h
            .call_ok("scrape", json!({"url": format!("{fixture}/")}))
            .await?;
        if !page["markdown"]
            .as_str()
            .unwrap_or("")
            .contains("AGENT-LOOP-FIXTURE-MARKER")
        {
            return Err("scrape marker missing".to_string());
        }
        let extracted = h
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
            .await?;
        let title = extracted["records"][0]["data"]["title"]
            .as_str()
            .unwrap_or("");
        if !title.contains("Home") {
            return Err(format!("extract title: {title}"));
        }
        Ok(())
    }
    .await;
    tasks.push(TaskResult {
        name: "T1 scrape+extract",
        passed: t1.is_ok(),
        tokens_bytes: h.tokens_bytes - start_tokens,
        millis: t0.elapsed().as_millis(),
    });

    // T2 crawl + dataset count.
    let t0 = Instant::now();
    let start_tokens = h.tokens_bytes;
    let t2: Result<(), String> = async {
        let started = h
            .call_ok(
                "crawl_start",
                json!({"spec": {"seeds": [format!("{fixture}/")], "max_pages": 10, "depth": 1, "dataset": "exp"}}),
            )
            .await?;
        let job_id = started["job"]["id"].as_str().unwrap_or("").to_string();
        h.drain().await?;
        let job = h.call_ok("job_get", json!({"id": job_id})).await?;
        if job["state"] != json!("completed") {
            return Err(format!("crawl not completed: {job}"));
        }
        let items = h
            .services
            .store
            .list_dataset_items_page("exp", None, 50)
            .await
            .map_err(|e| e.to_string())?;
        if items.len() != 3 {
            return Err(format!("dataset items = {}, expected 3", items.len()));
        }
        Ok(())
    }
    .await;
    tasks.push(TaskResult {
        name: "T2 crawl+count",
        passed: t2.is_ok(),
        tokens_bytes: h.tokens_bytes - start_tokens,
        millis: t0.elapsed().as_millis(),
    });

    // T3 export CSV row count (artefact via store shortcut, as in the
    // agent-loop pack: MCP has no artifact-download tool).
    let t0 = Instant::now();
    let start_tokens = h.tokens_bytes;
    let t3: Result<(), String> = async {
        let exported = h
            .call_ok("dataset_export", json!({"dataset": "exp", "format": "csv"}))
            .await?;
        let export_id = exported["job"]["id"].as_str().unwrap_or("").to_string();
        h.drain().await?;
        let events = h
            .services
            .store
            .list_job_events(&export_id, 0, 50)
            .await
            .map_err(|e| e.to_string())?;
        let snap_id = events
            .iter()
            .rev()
            .find(|e| e.kind == "export")
            .and_then(|e| {
                serde_json::from_str::<Value>(&e.payload)
                    .ok()
                    .and_then(|v| v["artifact_snapshot_id"].as_str().map(str::to_string))
            })
            .ok_or_else(|| "no artifact_snapshot_id recorded".to_string())?;
        let bytes = h
            .services
            .store
            .get_snapshot_body(&snap_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "artifact blob missing".to_string())?;
        let csv = String::from_utf8_lossy(&bytes).into_owned();
        let lines = csv.lines().filter(|l| !l.trim().is_empty()).count();
        if lines != 4 {
            return Err(format!("csv lines = {lines}, expected 4 (header+3)"));
        }
        Ok(())
    }
    .await;
    tasks.push(TaskResult {
        name: "T3 export csv rows",
        passed: t3.is_ok(),
        tokens_bytes: h.tokens_bytes - start_tokens,
        millis: t0.elapsed().as_millis(),
    });

    Ok(SurfaceResult {
        surface: "mcp",
        tasks,
    })
}

// ---------------------------------------------------------------------------
// CLI surface
// ---------------------------------------------------------------------------

struct CliRun {
    stdout: String,
    stderr: String,
    millis: u128,
    success: bool,
}

fn run_cli(binary: &Path, db: &Path, args: &[&str]) -> Result<CliRun, String> {
    let t0 = Instant::now();
    let out = Command::new(binary)
        .args(args)
        .env("NYX_DB", db)
        .output()
        .map_err(|e| format!("spawn {}: {e}", binary.display()))?;
    Ok(CliRun {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        millis: t0.elapsed().as_millis(),
        success: out.status.success(),
    })
}

fn run_cli_surface(binary: &Path, fixture: &str) -> Result<SurfaceResult, String> {
    if !binary.is_file() {
        return Err(format!(
            "nyx binary not found at {} (build nyx-cli or set --binary/NYX_BIN)",
            binary.display()
        ));
    }
    let work = temp_dir("cli");
    let db = work.join("exp.db");
    let schema_path = work.join("schema.json");
    std::fs::write(
        &schema_path,
        r#"{"type":"object","properties":{"title":{"type":"string","x-css":"h1"}},"required":["title"]}"#,
    )
    .map_err(|e| e.to_string())?;
    let grants: [&str; 4] = [
        "--allow-private-host",
        "127.0.0.1",
        "--allow-private-reason",
        "bench experiment loopback fixture",
    ];

    let mut tasks: Vec<TaskResult> = Vec::new();
    // T1 scrape + extract.
    let t0 = Instant::now();
    let mut tokens = 0u64;
    let mut passed = false;
    if let (Ok(scrape), Ok(extract)) = (
        run_cli(
            binary,
            &db,
            &[
                "scrape",
                &format!("{fixture}/"),
                "--json",
                grants[0],
                grants[1],
                grants[2],
                grants[3],
            ],
        ),
        run_cli(
            binary,
            &db,
            &[
                "extract",
                &format!("{fixture}/"),
                "--schema",
                schema_path.to_str().unwrap_or("schema.json"),
                "--strategy",
                "css",
                grants[0],
                grants[1],
                grants[2],
                grants[3],
            ],
        ),
    ) {
        tokens = (scrape.stdout.len()
            + scrape.stderr.len()
            + extract.stdout.len()
            + extract.stderr.len()) as u64;
        let scrape_ok = scrape.success && scrape.stdout.contains("AGENT-LOOP-FIXTURE-MARKER");
        let extract_ok = extract.success && extract.stdout.contains("Nyx Fixture Home")
            || extract.stdout.contains("\"Home\"");
        passed = scrape_ok && extract_ok;
    }
    tasks.push(TaskResult {
        name: "T1 scrape+extract",
        passed,
        tokens_bytes: tokens,
        millis: t0.elapsed().as_millis(),
    });

    // T2 crawl + count.
    let t0 = Instant::now();
    let mut tokens = 0u64;
    let mut passed = false;
    if let Ok(crawl) = run_cli(
        binary,
        &db,
        &[
            "crawl",
            &format!("{fixture}/"),
            "--dataset",
            "exp",
            "--max-pages",
            "10",
            "--depth",
            "1",
            "--json",
            grants[0],
            grants[1],
            grants[2],
            grants[3],
        ],
    ) {
        tokens = (crawl.stdout.len() + crawl.stderr.len()) as u64;
        let items: Option<u64> = serde_json::from_str::<Value>(&crawl.stdout)
            .ok()
            .and_then(|v| v["dataset_items"].as_u64());
        passed = crawl.success && items == Some(3);
    }
    tasks.push(TaskResult {
        name: "T2 crawl+count",
        passed,
        tokens_bytes: tokens,
        millis: t0.elapsed().as_millis(),
    });

    // T3 export CSV rows.
    let t0 = Instant::now();
    let mut tokens = 0u64;
    let mut passed = false;
    let csv_path = work.join("exp.csv");
    if let Ok(export) = run_cli(
        binary,
        &db,
        &[
            "dataset",
            "export",
            "exp",
            "--fmt",
            "csv",
            "--out",
            csv_path.to_str().unwrap_or("exp.csv"),
        ],
    ) {
        tokens = (export.stdout.len() + export.stderr.len()) as u64;
        if export.success {
            if let Ok(csv) = std::fs::read_to_string(&csv_path) {
                let lines = csv.lines().filter(|l| !l.trim().is_empty()).count();
                passed = lines == 4;
            }
        }
    }
    tasks.push(TaskResult {
        name: "T3 export csv rows",
        passed,
        tokens_bytes: tokens,
        millis: t0.elapsed().as_millis(),
    });

    Ok(SurfaceResult {
        surface: "cli",
        tasks,
    })
}

/// Run the MCP-vs-CLI experiment (measurement only; see module docs
/// for the frozen composite formula). Returns bench exit codes:
/// 0 = completed run (verdict in output), 3 = invalid run (infra).
pub async fn run_agent_experiment(params: AgentExperimentParams) -> Result<i32, String> {
    let binary = if params.binary.is_file() {
        params.binary.clone()
    } else if let Some(v) = std::env::var_os("NYX_BIN") {
        PathBuf::from(v)
    } else {
        params.binary.clone()
    };
    let fixture = serve_site();
    let mcp = run_mcp_surface(&fixture).await?;
    let cli = run_cli_surface(&binary, &fixture)?;

    let mcp_c = composite(&mcp, &cli);
    let cli_c = composite(&cli, &mcp);
    let verdict = if cli_c >= 0.8 * mcp_c {
        "MCP wedge not proven by this experiment — D9 demotion applies"
    } else {
        "MCP advantage ≥20% measured"
    };

    println!("AGENT-EXPERIMENT (frozen composite: success*50 + token_efficiency*25 + speed*25)");
    for s in [&mcp, &cli] {
        for t in &s.tasks {
            println!(
                "EXPERIMENT {} {} {} tokens_bytes={} tokens_est={:.1} millis={}",
                s.surface,
                t.name,
                if t.passed { "ok" } else { "FAIL" },
                t.tokens_bytes,
                t.tokens_bytes as f64 / 4.0,
                t.millis
            );
        }
    }
    println!(
        "EXPERIMENT composite mcp={mcp_c:.2} cli={cli_c:.2} (cli/mcp={:.3})",
        if mcp_c > 0.0 { cli_c / mcp_c } else { 0.0 }
    );
    println!("EXPERIMENT verdict: {verdict}");

    if let Some(out) = &params.out {
        std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
        let summary = |s: &SurfaceResult| {
            json!({
                "surface": s.surface,
                "passed": s.passed(),
                "tokens_bytes": s.tokens_bytes(),
                "tokens_est": s.tokens_bytes() as f64 / 4.0,
                "millis": s.millis(),
                "tasks": s.tasks.iter().map(|t| json!({
                    "name": t.name, "passed": t.passed,
                    "tokens_bytes": t.tokens_bytes, "millis": t.millis,
                })).collect::<Vec<_>>(),
            })
        };
        let doc = json!({
            "formula": "composite = success_rate*50 + token_efficiency*25 + speed*25; token_efficiency=clamp(min_tokens/tokens,0,1); speed=clamp(min_time/time,0,1)",
            "mcp": summary(&mcp),
            "cli": summary(&cli),
            "composite_mcp": mcp_c,
            "composite_cli": cli_c,
            "verdict": verdict,
        });
        std::fs::write(
            out.join("experiment.json"),
            serde_json::to_string_pretty(&doc).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            out.join("methodology.md"),
            format!(
                "# MCP-vs-CLI experiment\n\nComposite (frozen before running): success*50 + token_efficiency*25 + speed*25.\n\n- MCP composite: {mcp_c:.2} (passed {}/{})\n- CLI composite: {cli_c:.2} (passed {}/{})\n- Verdict: {verdict}\n",
                mcp.passed(),
                mcp.tasks.len(),
                cli.passed(),
                cli.tasks.len()
            ),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(0)
}
