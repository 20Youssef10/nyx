//! Batch C1 suites (bench-v0-plan §3.3–§3.5): `crawl100k` (real CLI
//! subprocess + kill-at restart), `throughput` (in-process driver,
//! duration-bounded, median-of-reps), `soak` (repeated crawl-lite +
//! RSS slope verdict), and `compete` (scorer-side comparison of a
//! competitor JSONL against fresh Nyx extraction over the manifest).
//!
//! All suites manage their own fixture-server subprocess (ephemeral
//! port, health-wait fail-fast, killed on drop) except `compete`,
//! which consumes a caller-started server base URL.

use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nyx_store::Store;

use crate::manifest::sha256_hex;
use crate::results::{host_info, run_id, taxonomy_counts, write_run, Gate, PageResult, RunRecord};
use crate::score::{score_page, SCORER_VERSION};
use crate::suites::{git_sha as bench_git_sha, load_validated};
use crate::taxonomy::Taxonomy;
use crate::unix_now;

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// Fixture-server subprocess guard: spawn (ephemeral port + shape),
/// parse `NYX_FIXTURE_PORT=`, health-wait `GET /__healthz`, kill on drop.
pub struct FixtureServer {
    child: Child,
    port: u16,
    #[allow(dead_code)]
    _stdout: Option<std::process::ChildStdout>,
}

impl FixtureServer {
    pub fn spawn(script: &Path, pages: usize, hosts: usize) -> Result<Self, String> {
        let python = std::env::var("NYX_PYTHON").unwrap_or_else(|_| "python3".to_string());
        let mut child = Command::new(&python)
            .arg(script)
            .args(["--pages", &pages.to_string(), "--hosts", &hosts.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn fixture server ({python} {}): {e}", script.display()))?;
        let mut stdout = child.stdout.take();
        let port = {
            let mut reader =
                BufReader::new(stdout.as_mut().ok_or("fixture server stdout missing")?);
            let mut line = String::new();
            reader
                .read_line(&mut line)
                .map_err(|e| format!("read fixture port line: {e}"))?;
            let port: u16 = line
                .trim()
                .strip_prefix("NYX_FIXTURE_PORT=")
                .ok_or_else(|| format!("fixture server did not publish a port (got {line:?})"))?
                .parse()
                .map_err(|_| format!("fixture server published non-numeric port in {line:?}"))?;
            port
        };
        // Health wait: fail fast (30s) rather than hang a suite.
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut healthy = false;
        while Instant::now() < deadline {
            if health_ok(port) {
                healthy = true;
                break;
            }
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("fixture server exited early: {status}"));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if !healthy {
            let _ = child.kill();
            return Err("fixture server /__healthz never became healthy within 30s".to_string());
        }
        Ok(FixtureServer {
            child,
            port,
            _stdout: stdout,
        })
    }

    pub fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for FixtureServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn health_ok(port: u16) -> bool {
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    if stream
        .write_all(b"GET /__healthz HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buf = [0u8; 512];
    match stream.read(&mut buf) {
        Ok(n) => String::from_utf8_lossy(&buf[..n]).contains(" 200 "),
        Err(_) => false,
    }
}

fn temp_workdir(tag: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "nyx-bench-{tag}-{}-{}",
        unix_now(),
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    Ok(dir)
}

fn cleanup_workdir(dir: &Path) {
    if std::env::var_os("NYX_BENCH_KEEP_TMP").is_none() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Per-host page count of the generated corpus (mirrors
/// `genmodel.per_host_len`): first `pages % hosts` hosts carry one extra.
fn per_host_len(host_index: usize, pages: usize, hosts: usize) -> usize {
    let base = pages / hosts;
    let rem = pages % hosts;
    base + usize::from(host_index < rem)
}

/// Canonical generated-corpus URLs (`https://fixture.nyx.test/gen/h<h>/<i>`).
fn expected_generated_urls(pages: usize, hosts: usize) -> Vec<String> {
    let mut urls = Vec::with_capacity(pages);
    for h in 0..hosts {
        for i in 0..per_host_len(h, pages, hosts) {
            urls.push(format!("https://fixture.nyx.test/gen/h{h}/{i}"));
        }
    }
    urls.sort();
    urls
}

/// `url_set_sha256` over sorted URLs, each followed by `\n` — must match
/// `generate_fixture.py`'s definition exactly.
fn url_set_sha256(urls: &[String]) -> String {
    let mut bytes = Vec::with_capacity(urls.iter().map(|u| u.len() + 1).sum());
    for url in urls {
        bytes.extend_from_slice(url.as_bytes());
        bytes.push(b'\n');
    }
    sha256_hex(&bytes)
}

/// Map a loopback crawl URL back to its canonical generated-corpus form
/// by replacing the ephemeral origin with `https://fixture.nyx.test`.
fn normalize_generated_url(url: &str, fixture_base: &str) -> String {
    match url.strip_prefix(fixture_base) {
        Some(rest) => format!("https://fixture.nyx.test{rest}"),
        None => url.to_string(),
    }
}

fn seeds_for(base: &str, hosts: usize) -> Vec<String> {
    (0..hosts).map(|h| format!("{base}/gen/h{h}/0")).collect()
}

fn bench_fetch_options() -> nyx_fetch::FetchOptions {
    nyx_fetch::FetchOptions {
        private_grants: vec![nyx_fetch::PrivateHostGrant {
            hosts: vec!["127.0.0.1".to_string()],
            reason: "NyxBench loopback fixture (hermetic)".to_string(),
        }],
        ..nyx_fetch::FetchOptions::default()
    }
}

fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        Some(sorted[mid])
    } else {
        Some((sorted[mid - 1] + sorted[mid]) / 2.0)
    }
}

fn mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        None
    } else {
        Some(values.iter().sum::<f64>() / values.len() as f64)
    }
}

// ---------------------------------------------------------------------------
// crawl100k
// ---------------------------------------------------------------------------

/// Parameters for the `crawl100k` suite (real `nyx crawl` subprocess).
pub struct Crawl100kParams {
    pub pages: usize,
    pub hosts: usize,
    pub kill_at: Option<usize>,
    pub binary: PathBuf,
    pub server_py: PathBuf,
    pub expected: Option<PathBuf>,
    pub out: PathBuf,
    pub workers: usize,
    /// Overall completion deadline; 0 = none (the CI job timeout is the bound).
    pub timeout_secs: u64,
}

/// `crawl100k` suite: spawn the fixture server, drive the REAL CLI
/// binary crawl (NYX_DB=temp store, stable `--job-id`, zero-delay
/// profile published in methodology), optionally SIGKILL at
/// `kill_at` dataset items and restart identically, then assert set
/// equality against the generator's reachable set.
pub async fn run_crawl100k(p: &Crawl100kParams) -> Result<i32, String> {
    let started = unix_now();
    let suite_started = Instant::now();
    if p.pages == 0 || p.hosts == 0 {
        return Err("crawl100k: --pages/--hosts must be positive".to_string());
    }
    let expected_urls = expected_generated_urls(p.pages, p.hosts);
    let expected_hash = url_set_sha256(&expected_urls);
    if let Some(path) = &p.expected {
        let bytes =
            std::fs::read(path).map_err(|e| format!("read expected {}: {e}", path.display()))?;
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| format!("parse {}: {e}", path.display()))?;
        let file_pages = value.get("pages").and_then(|v| v.as_u64());
        let file_hosts = value.get("hosts").and_then(|v| v.as_u64());
        if file_pages != Some(p.pages as u64) || file_hosts != Some(p.hosts as u64) {
            // Small/custom profiles legitimately differ from the committed
            // 100k expected file; the computed set is authoritative then.
            eprintln!(
                "warning: expected file describes pages={file_pages:?} hosts={file_hosts:?}, \
                 suite configured pages={} hosts={}; ignoring file hash",
                p.pages, p.hosts
            );
        } else {
            let file_hash = value
                .get("url_set_sha256")
                .and_then(|v| v.as_str())
                .ok_or("expected file missing url_set_sha256")?;
            if file_hash != expected_hash {
                return Err(format!(
                    "computed url_set_sha256 {expected_hash} != expected file {file_hash} (invalid run)"
                ));
            }
        }
    }

    let server = FixtureServer::spawn(&p.server_py, p.pages, p.hosts)?;
    let base = server.base();
    let workdir = temp_workdir("crawl100k")?;
    let db_path = workdir.join("nyx.db");
    let job_id = format!("bench-crawl100k-{started}");
    let dataset = "fixture100k".to_string();
    let seeds = seeds_for(&base, p.hosts);

    let log_path = workdir.join("crawl-child.log");
    let spawn_child = |log_path: &Path| -> Result<Child, String> {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
            .map_err(|e| format!("open child log: {e}"))?;
        Command::new(&p.binary)
            .arg("crawl")
            .args(seeds.iter().map(String::as_str))
            .args([
                "--max-pages",
                &p.pages.to_string(),
                "--depth",
                &p.pages.to_string(),
                "--dataset",
                &dataset,
                "--workers",
                &p.workers.to_string(),
                "--job-id",
                &job_id,
                "--politeness-delay-secs",
                "0",
                "--allow-private-host",
                "127.0.0.1",
                "--allow-private-reason",
                "NyxBench crawl100k loopback fixture",
                "--json",
            ])
            .env("NYX_DB", &db_path)
            .stdout(Stdio::from(
                log.try_clone()
                    .map_err(|e| format!("child log clone: {e}"))?,
            ))
            .stderr(Stdio::from(log))
            .spawn()
            .map_err(|e| format!("spawn nyx crawl ({}): {e}", p.binary.display()))
    };

    let deadline =
        (p.timeout_secs > 0).then(|| Instant::now() + Duration::from_secs(p.timeout_secs));
    let expired = |deadline: Option<Instant>| deadline.is_some_and(|d| Instant::now() >= d);

    // Read-back store for kill polling + final assertions (WAL reader;
    // connect itself performs no writes).
    let store = Store::connect(&db_path)
        .await
        .map_err(|e| format!("connect read store: {e}"))?;

    let mut child_statuses: Vec<String> = Vec::new();
    let mut killed = false;
    let mut counts_at_kill: Option<serde_json::Value> = None;

    let mut child = spawn_child(&log_path)?;
    if let Some(kill_at) = p.kill_at.filter(|n| *n > 0) {
        loop {
            if expired(deadline) {
                let _ = child.kill();
                let _ = child.wait();
                cleanup_workdir(&workdir);
                return Err("crawl100k: overall deadline expired before kill threshold".to_string());
            }
            let count = store
                .dataset_count_for(&job_id, &dataset)
                .await
                .unwrap_or(0);
            if count as usize >= kill_at {
                let frontier = store.frontier_counts(&job_id).await.ok();
                counts_at_kill = Some(serde_json::json!({
                    "dataset_items": count,
                    "frontier": frontier.map(|c| serde_json::json!({
                        "queued": c.queued, "fetching": c.fetching,
                        "done": c.done, "failed": c.failed,
                    })),
                }));
                // Child::kill is SIGKILL on Unix (the v0 kill-9 semantics).
                child.kill().map_err(|e| format!("kill crawl child: {e}"))?;
                let status = child.wait().map_err(|e| format!("reap crawl child: {e}"))?;
                child_statuses.push(format!("killed: {status}"));
                killed = true;
                break;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    child_statuses.push(format!("exited-before-kill: {status}"));
                    break;
                }
                Ok(None) => tokio::time::sleep(Duration::from_millis(250)).await,
                Err(e) => return Err(format!("poll crawl child: {e}")),
            }
        }
        if killed {
            // Restart the identical command (same store/job/dataset).
            if expired(deadline) {
                cleanup_workdir(&workdir);
                return Err("crawl100k: deadline expired before restart".to_string());
            }
            child = spawn_child(&log_path)?;
        } else {
            // Child already finished; fall through to assertions with
            // whatever it produced (gates will judge).
            let _ = &child;
            return finish_crawl100k(Crawl100kFinish {
                p,
                started,
                suite_started,
                base,
                job_id,
                dataset,
                expected_hash,
                store: &store,
                child_statuses,
                killed,
                counts_at_kill,
                workdir: &workdir,
            })
            .await;
        }
    }

    // Await completion (deadline-bounded).
    loop {
        if expired(deadline) {
            let _ = child.kill();
            let _ = child.wait();
            cleanup_workdir(&workdir);
            return Err("crawl100k: overall timeout expired (harness watchdog)".to_string());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                child_statuses.push(format!("{status}"));
                break;
            }
            Ok(None) => tokio::time::sleep(Duration::from_millis(250)).await,
            Err(e) => return Err(format!("poll crawl child: {e}")),
        }
    }

    finish_crawl100k(Crawl100kFinish {
        p,
        started,
        suite_started,
        base,
        job_id,
        dataset,
        expected_hash,
        store: &store,
        child_statuses,
        killed,
        counts_at_kill,
        workdir: &workdir,
    })
    .await
}

struct Crawl100kFinish<'a> {
    p: &'a Crawl100kParams,
    started: i64,
    suite_started: Instant,
    base: String,
    job_id: String,
    dataset: String,
    expected_hash: String,
    store: &'a Store,
    child_statuses: Vec<String>,
    killed: bool,
    counts_at_kill: Option<serde_json::Value>,
    workdir: &'a Path,
}

#[allow(clippy::too_many_arguments)]
async fn finish_crawl100k(f: Crawl100kFinish<'_>) -> Result<i32, String> {
    let p = f.p;
    let dataset_urls_raw = f
        .store
        .sorted_dataset_urls(&f.job_id, &f.dataset)
        .await
        .map_err(|e| format!("read dataset urls: {e}"))?;
    let mut dataset_urls: Vec<String> = dataset_urls_raw
        .iter()
        .map(|u| normalize_generated_url(u, &f.base))
        .collect();
    dataset_urls.sort();
    let page_urls = f
        .store
        .sorted_page_urls(&f.job_id)
        .await
        .map_err(|e| format!("read page urls: {e}"))?;
    let failed_pages = f
        .store
        .sorted_failed_page_urls(&f.job_id)
        .await
        .map_err(|e| format!("read failed pages: {e}"))?;
    let failure_counts = f
        .store
        .page_failure_counts(&f.job_id)
        .await
        .map_err(|e| format!("read failure counts: {e}"))?;
    let frontier = f
        .store
        .frontier_counts(&f.job_id)
        .await
        .map_err(|e| format!("read frontier counts: {e}"))?;
    let integrity = f
        .store
        .integrity_check()
        .await
        .map_err(|e| format!("integrity check: {e}"))?;

    let distinct = dataset_urls.iter().collect::<HashSet<_>>().len();
    let observed_hash = url_set_sha256(&dataset_urls);
    let hash_match = observed_hash == f.expected_hash;
    let total_failed: i64 = failure_counts.iter().map(|(_, n)| *n).sum();
    let set_ok = dataset_urls.len() == p.pages
        && page_urls.len() == p.pages
        && distinct == p.pages
        && hash_match
        && integrity == "ok"
        && frontier.queued == 0
        && frontier.fetching == 0
        && total_failed == 0;

    // Per-page rows: every pages-table URL, failed ones classified by
    // error_kind, the rest ok (documented limitation: no per-page
    // timings exist for the CLI-subprocess path).
    let failed_map: BTreeMap<&str, &str> = failed_pages
        .iter()
        .map(|(url, kind)| (url.as_str(), kind.as_str()))
        .collect();
    let mut pages: Vec<PageResult> = Vec::with_capacity(page_urls.len());
    for url in &page_urls {
        let taxonomy = match failed_map.get(url.as_str()) {
            Some(kind) => Taxonomy::from_error_kind(kind),
            None => Taxonomy::Ok,
        };
        pages.push(PageResult::new(url, "generated", taxonomy, 0));
    }

    let failure_taxonomy = taxonomy_counts(&pages);
    // Raw error_kind rows (brief): also in aggregates below.

    let mut gates = vec![Gate {
        criterion: "phase1-3".to_string(),
        suite: "crawl100k".to_string(),
        threshold: format!(
            "dataset == reachable set ({} pages, distinct, url_set_sha256 match, integrity ok, frontier drained)",
            p.pages
        ),
        observed: format!(
            "dataset={} pages={} distinct={} hash_match={} integrity={} queued={} fetching={} failed={}",
            dataset_urls.len(),
            page_urls.len(),
            distinct,
            hash_match,
            integrity,
            frontier.queued,
            frontier.fetching,
            total_failed
        ),
        tier: "blocking".to_string(),
        verdict: if set_ok { "pass" } else { "fail" }.to_string(),
    }];
    if p.kill_at.is_some() {
        let resume_ok = f.killed && set_ok;
        gates.push(Gate {
            criterion: "phase1-3b".to_string(),
            suite: "crawl100k".to_string(),
            threshold: format!(
                "SIGKILL at >= {:?} items then identical restart completes the set",
                p.kill_at
            ),
            observed: format!(
                "killed={} at={} final_set_ok={}",
                f.killed,
                f.counts_at_kill
                    .as_ref()
                    .and_then(|v| v.get("dataset_items"))
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "none".to_string()),
                set_ok
            ),
            tier: "blocking".to_string(),
            verdict: if resume_ok { "pass" } else { "fail" }.to_string(),
        });
    }
    let failed_any = gates.iter().any(|g| g.verdict == "fail");

    let record = RunRecord {
        schema: "nyxbench-result-v1",
        run_id: run_id("crawl100k", f.started),
        suite: "crawl100k".to_string(),
        started_at: f.started,
        duration_secs: f.suite_started.elapsed().as_secs_f64(),
        git_sha: bench_git_sha(),
        scorer: SCORER_VERSION,
        host: host_info(),
        corpus_manifest_sha256: None,
        aggregates: serde_json::json!({
            "pages_expected": p.pages,
            "hosts": p.hosts,
            "workers": p.workers,
            "dataset": f.dataset,
            "job_id": f.job_id,
            "dataset_items": dataset_urls.len(),
            "pages_rows": page_urls.len(),
            "distinct_urls": distinct,
            "url_set_sha256_observed": observed_hash,
            "url_set_sha256_expected": f.expected_hash,
            "url_set_match": hash_match,
            "failure_by_error_kind": failure_counts.iter()
                .map(|(kind, n)| serde_json::json!({"error_kind": kind, "count": n}))
                .collect::<Vec<_>>(),
            "frontier": {
                "queued": frontier.queued, "fetching": frontier.fetching,
                "done": frontier.done, "failed": frontier.failed,
            },
            "integrity_check": integrity,
            "kill_at": p.kill_at,
            "killed": f.killed,
            "counts_at_kill": f.counts_at_kill,
            "child_statuses": f.child_statuses,
            "politeness_delay_secs": 0,
            "child_log_last_lines": read_tail(&f.workdir.join("crawl-child.log"), 20),
        }),
        failure_taxonomy,
        gates,
        fairness_notes: vec![
            "Real CLI subprocess (`nyx crawl`, one process per crawl, identical args on restart) so SIGKILL is honest; NYX_DB points at a fresh temp store.".to_string(),
            "Zero-delay politeness profile (politeness_delay_secs=0) published here: all generated hosts are path segments on ONE loopback origin, so the production 1s/host floor would cap the suite at ~1 page/s by construction. Robots still honoured (fixture allow-all).".to_string(),
            "Set hash compares origin-normalised URLs (ephemeral loopback port replaced by https://fixture.nyx.test) against the generator definition in generate_fixture.py.".to_string(),
        ],
        limitations: vec![
            "Per-page rows carry duration_ms=0: the CLI crawl path records no per-page timings (counts/taxonomy come from the store). Temp store removed after assertions unless NYX_BENCH_KEEP_TMP is set; child log tail is in aggregates.".to_string(),
            "throughput under the zero-delay profile measures engine+fixture, not production politeness behaviour.".to_string(),
        ],
    };
    write_run(&p.out, &record, &pages)?;
    cleanup_workdir(f.workdir);
    Ok(if failed_any { 1 } else { 0 })
}

fn read_tail(path: &Path, max_lines: usize) -> Vec<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => text
            .lines()
            .rev()
            .take(max_lines)
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect(),
        Err(_) => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// throughput
// ---------------------------------------------------------------------------

/// Parameters for the `throughput` suite.
pub struct ThroughputParams {
    pub duration_secs: u64,
    pub warmup_secs: u64,
    pub reps: usize,
    pub pages: usize,
    pub hosts: usize,
    pub workers: usize,
    /// Exit mode: median pps below 40 fails (blocking). Probe (default):
    /// warning-tier row only, job passes.
    pub exit_mode: bool,
    pub server_py: PathBuf,
    pub out: PathBuf,
}

const THROUGHPUT_GATE_PPS: f64 = 40.0;

/// `throughput` suite: in-process `run_crawl` (8 workers default,
/// politeness 0, robots honoured) bounded by the driver's cooperative
/// deadline; `--reps` fresh stores, verdict on the median.
pub async fn run_throughput(p: &ThroughputParams) -> Result<i32, String> {
    let started = unix_now();
    let suite_started = Instant::now();
    let reps = p.reps.max(1);
    let server = FixtureServer::spawn(&p.server_py, p.pages, p.hosts)?;
    let base = server.base();
    let seeds = seeds_for(&base, p.hosts);

    let mut rep_rows: Vec<serde_json::Value> = Vec::new();
    let mut pps_values: Vec<f64> = Vec::new();
    let mut pages: Vec<PageResult> = Vec::new();

    for rep in 0..reps {
        let workdir = temp_workdir(&format!("throughput-{rep}"))?;
        let db_path = workdir.join("nyx.db");
        let store = Store::connect(&db_path)
            .await
            .map_err(|e| format!("rep {rep} connect: {e}"))?;
        store
            .init_schema()
            .await
            .map_err(|e| format!("rep {rep} init schema: {e}"))?;
        let job_id = format!("bench-throughput-{started}-{rep}");
        let base_cfg = nyx_crawl::driver::CrawlConfig {
            max_pages: p.pages,
            max_depth: p.pages,
            politeness_delay_secs: 0,
            workers: p.workers,
            dataset: Some("bench-throughput".to_string()),
            fetch: bench_fetch_options(),
            ..nyx_crawl::driver::CrawlConfig::default()
        };
        let mut warmup_done = 0usize;
        if p.warmup_secs > 0 {
            let mut cfg = base_cfg.clone();
            cfg.deadline_unix_secs = Some(unix_now() + p.warmup_secs as i64);
            let warm =
                nyx_crawl::driver::run_crawl(&store, &job_id, &seeds, &cfg, "bench-throughput")
                    .await
                    .map_err(|e| format!("rep {rep} warmup: {e}"))?;
            warmup_done = warm.pages_done;
        }
        let window_start = Instant::now();
        let mut cfg = base_cfg;
        cfg.deadline_unix_secs = Some(unix_now() + p.duration_secs as i64);
        let stats = nyx_crawl::driver::run_crawl(&store, &job_id, &seeds, &cfg, "bench-throughput")
            .await
            .map_err(|e| format!("rep {rep} window: {e}"))?;
        let elapsed = window_start.elapsed().as_secs_f64();
        let pps = if elapsed > 0.0 {
            stats.pages_done as f64 / elapsed
        } else {
            0.0
        };
        let frontier = store
            .frontier_counts(&job_id)
            .await
            .map_err(|e| format!("rep {rep} counts: {e}"))?;
        let exhausted = frontier.done as usize >= p.pages;
        pps_values.push(pps);
        rep_rows.push(serde_json::json!({
            "rep": rep,
            "pages_done": stats.pages_done,
            "pages_failed": stats.pages_failed,
            "dataset_items": stats.dataset_items,
            "phase_ms": {
                "fetch": stats.fetch_ms,
                "extract": stats.extract_ms,
                "store": stats.store_ms,
                "other": stats.other_ms,
                "blob": stats.blob_ms,
                "tx": stats.tx_ms,
                "claim": stats.claim_ms,
            },
            "warmup_pages_done": warmup_done,
            "window_elapsed_secs": elapsed,
            "pps": pps,
            "corpus_exhausted": exhausted,
        }));
        pages.push(PageResult::new(
            &format!("rep-{rep}"),
            "throughput",
            if stats.pages_done > 0 {
                Taxonomy::Ok
            } else {
                Taxonomy::HarnessError
            },
            (elapsed * 1000.0) as u64,
        ));
        cleanup_workdir(&workdir);
    }

    let median_pps = median(&pps_values).unwrap_or(0.0);
    let (tier, verdict, failed) = if p.exit_mode {
        (
            "blocking",
            if median_pps >= THROUGHPUT_GATE_PPS {
                "pass"
            } else {
                "fail"
            },
            median_pps < THROUGHPUT_GATE_PPS,
        )
    } else {
        (
            "warning",
            if median_pps >= THROUGHPUT_GATE_PPS {
                "pass"
            } else {
                "warn"
            },
            false,
        )
    };
    let phase_totals = |key: &str| -> u64 {
        rep_rows
            .iter()
            .filter_map(|r| {
                r.get("phase_ms")
                    .and_then(|v| v.get(key))
                    .and_then(|v| v.as_u64())
            })
            .sum()
    };
    let (pf, pe, ps, po, pb, pt, pc) = (
        phase_totals("fetch"),
        phase_totals("extract"),
        phase_totals("store"),
        phase_totals("other"),
        phase_totals("blob"),
        phase_totals("tx"),
        phase_totals("claim"),
    );
    let record = RunRecord {
        schema: "nyxbench-result-v1",
        run_id: run_id("throughput", started),
        suite: "throughput".to_string(),
        started_at: started,
        duration_secs: suite_started.elapsed().as_secs_f64(),
        git_sha: bench_git_sha(),
        scorer: SCORER_VERSION,
        host: host_info(),
        corpus_manifest_sha256: None,
        aggregates: serde_json::json!({
            "reps": rep_rows,
            "median_pps": median_pps,
            "gate_pps": THROUGHPUT_GATE_PPS,
            "exit_mode": p.exit_mode,
            "duration_secs_requested": p.duration_secs,
            "warmup_secs": p.warmup_secs,
            "workers": p.workers,
            "pages_corpus": p.pages,
            "hosts": p.hosts,
            "politeness_delay_secs": 0,
            "politeness_profile": "zero-delay bench profile (see fairness notes); robots honoured",
            "phase_ms_totals": {
                "fetch": pf,
                "extract": pe,
                "store": ps,
                "other": po,
                "blob": pb,
                "tx": pt,
                "claim": pc,
            },
        }),
        failure_taxonomy: taxonomy_counts(&pages),
        gates: vec![Gate {
            criterion: "phase1-2".to_string(),
            suite: "throughput".to_string(),
            threshold: format!(
                "median >= {THROUGHPUT_GATE_PPS} pages/s over completed (fetched+extracted) pages \
                 ({} mode)",
                if p.exit_mode { "exit" } else { "nightly probe" }
            ),
            observed: format!("median {median_pps:.2} pps over {reps} rep(s)"),
            tier: tier.to_string(),
            verdict: verdict.to_string(),
        }],
        fairness_notes: vec![
            "Zero-delay politeness profile (politeness_delay_secs=0, published): with the production 1s/host floor over ONE loopback origin the suite would measure the knob, not the engine. Robots allow-all honoured; production politeness is covered by driver unit tests.".to_string(),
            "pps counts only completed pages (frontier done in the measured window); failures excluded from the numerator by construction.".to_string(),
            "All generated hosts are path segments on a single loopback fixture origin (one Python ThreadingHTTPServer); if the fixture is the bottleneck the number understates the engine — see limitations.".to_string(),
        ],
        limitations: vec![
            "No server-ceiling preflight in this suite (500-GET ceiling probe is plan §3.3 step 6, not yet implemented): a low pps may be fixture-bound, a high pps is still engine evidence.".to_string(),
            "Window is deadline-bounded via the driver (in-flight fetch finishes past the deadline, bounded by the 20s fetch timeout); elapsed is the honest measured window.".to_string(),
            "Shared CI runners are noisy; the exit claim rests on median-of-3 at exit (C2), not one probe.".to_string(),
        ],
    };
    write_run(&p.out, &record, &pages)?;
    if median_pps < THROUGHPUT_GATE_PPS && !p.exit_mode {
        println!(
            "::warning::throughput probe below gate: median {median_pps:.2} pps < {THROUGHPUT_GATE_PPS} (warning tier, job passes)"
        );
    }
    Ok(if failed { 1 } else { 0 })
}

// ---------------------------------------------------------------------------
// soak
// ---------------------------------------------------------------------------

/// Parameters for the `soak` suite.
pub struct SoakParams {
    pub duration_secs: u64,
    pub pages: usize,
    pub hosts: usize,
    pub server_py: PathBuf,
    pub out: PathBuf,
}

/// Post-warmup exclusion before the leak verdict (seconds). The first
/// minute absorbs allocator/pool warm-up transients that are not leaks.
pub const SOAK_WARMUP_EXCLUDE_SECS: u64 = 60;
/// Leak bound: post-warmup RSS slope (MiB/min). 1 MiB/min sustained is
/// ~60 MiB/h — generous headroom over measurement noise on a shared
/// runner while still catching true unbounded growth within the hour.
pub const SOAK_MAX_SLOPE_MIB_PER_MIN: f64 = 1.0;
/// Leak bound: final-vs-start RSS growth after warmup (MiB). 256 MiB
/// absorbs legitimate cache growth (SQLite page cache, robots cache)
/// over a 1h run without masking an unbounded leak.
pub const SOAK_MAX_GROWTH_MIB: f64 = 256.0;
/// RSS sampling cadence (seconds).
pub const SOAK_SAMPLE_INTERVAL_SECS: u64 = 10;

#[derive(Debug, Clone)]
struct SoakSample {
    t_secs: f64,
    rss_mib: Option<f64>,
    cumulative_pages: usize,
    iteration: usize,
}

/// Process RSS in MiB from `/proc/self/status` (Linux); `None` elsewhere
/// (reported honestly as an unavailable metric, never fabricated).
#[cfg(target_os = "linux")]
fn process_rss_mib() -> Option<f64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kib: f64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kib / 1024.0);
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn process_rss_mib() -> Option<f64> {
    None
}

/// Least-squares slope of (t_minutes, rss_mib) over post-warmup samples.
fn rss_slope_mib_per_min(samples: &[SoakSample]) -> Option<f64> {
    let pts: Vec<(f64, f64)> = samples
        .iter()
        .filter(|s| s.t_secs >= SOAK_WARMUP_EXCLUDE_SECS as f64)
        .filter_map(|s| s.rss_mib.map(|rss| (s.t_secs / 60.0, rss)))
        .collect();
    if pts.len() < 2 {
        return None;
    }
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let mut num = 0.0;
    let mut den = 0.0;
    for (x, y) in &pts {
        num += (x - mx) * (y - my);
        den += (x - mx) * (x - mx);
    }
    (den > 0.0).then_some(num / den)
}

/// `soak` suite: repeated crawl-lite iterations (fresh job per
/// iteration over the generated fixture) for `duration_secs`, sampling
/// process RSS every 10s to `samples.jsonl`; leak verdict = post-warmup
/// slope + final-vs-start growth within the published constants
/// (warning tier until S5 sets the numeric NFR-5 target, plan §3.1).
pub async fn run_soak(p: &SoakParams) -> Result<i32, String> {
    let started = unix_now();
    let suite_started = Instant::now();
    std::fs::create_dir_all(&p.out).map_err(|e| format!("create {}: {e}", p.out.display()))?;
    let samples_path = p.out.join("samples.jsonl");
    let _ = std::fs::remove_file(&samples_path);

    let server = FixtureServer::spawn(&p.server_py, p.pages, p.hosts)?;
    let base = server.base();
    let seeds = seeds_for(&base, p.hosts);
    let workdir = temp_workdir("soak")?;
    let db_path = workdir.join("nyx.db");
    let store = Store::connect(&db_path)
        .await
        .map_err(|e| format!("soak connect: {e}"))?;
    store
        .init_schema()
        .await
        .map_err(|e| format!("soak init schema: {e}"))?;

    let deadline = unix_now() + p.duration_secs as i64;
    let mut samples: Vec<SoakSample> = Vec::new();
    let mut cumulative_pages = 0usize;
    let mut iteration = 0usize;
    let mut next_sample_at = 0.0f64;

    let cfg = nyx_crawl::driver::CrawlConfig {
        max_pages: 25,
        max_depth: 10_000,
        politeness_delay_secs: 0,
        workers: 4,
        dataset: Some("bench-soak".to_string()),
        deadline_unix_secs: Some(deadline),
        fetch: bench_fetch_options(),
        ..nyx_crawl::driver::CrawlConfig::default()
    };

    while unix_now() < deadline {
        let job_id = format!("bench-soak-{started}-{iteration}");
        let stats = nyx_crawl::driver::run_crawl(&store, &job_id, &seeds, &cfg, "bench-soak")
            .await
            .map_err(|e| format!("soak iteration {iteration}: {e}"))?;
        cumulative_pages += stats.pages_done;
        iteration += 1;
        let t = suite_started.elapsed().as_secs_f64();
        if t >= next_sample_at {
            let sample = SoakSample {
                t_secs: t,
                rss_mib: process_rss_mib(),
                cumulative_pages,
                iteration,
            };
            append_sample(&samples_path, &sample)?;
            samples.push(sample);
            next_sample_at = t + SOAK_SAMPLE_INTERVAL_SECS as f64;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let slope = rss_slope_mib_per_min(&samples);
    let post: Vec<f64> = samples
        .iter()
        .filter(|s| s.t_secs >= SOAK_WARMUP_EXCLUDE_SECS as f64)
        .filter_map(|s| s.rss_mib)
        .collect();
    let (start_mean, final_mean) = if post.is_empty() {
        (None, None)
    } else {
        let head: Vec<f64> = post.iter().take(5).copied().collect();
        let tail: Vec<f64> = post.iter().rev().take(5).copied().collect();
        (mean(&head), mean(&tail))
    };
    let growth = match (start_mean, final_mean) {
        (Some(a), Some(b)) => Some(b - a),
        _ => None,
    };
    let rss_available = samples.iter().any(|s| s.rss_mib.is_some());
    let leak_pass = matches!(slope, Some(s) if s < SOAK_MAX_SLOPE_MIB_PER_MIN)
        && matches!(growth, Some(g) if g < SOAK_MAX_GROWTH_MIB);
    let verdict = if !rss_available {
        "warn"
    } else if leak_pass {
        "pass"
    } else {
        "warn"
    };

    let observed = if !rss_available {
        "rss unavailable on this platform (metric not fabricated)".to_string()
    } else {
        format!(
            "slope={:?} MiB/min growth={:?} MiB (bounds {} MiB/min, {} MiB)",
            slope.map(|v| format!("{v:.3}")),
            growth.map(|v| format!("{v:.1}")),
            SOAK_MAX_SLOPE_MIB_PER_MIN,
            SOAK_MAX_GROWTH_MIB
        )
    };
    let pages = vec![PageResult::new(
        "soak-run",
        "soak",
        Taxonomy::Ok,
        (suite_started.elapsed().as_secs_f64() * 1000.0) as u64,
    )];
    let record = RunRecord {
        schema: "nyxbench-result-v1",
        run_id: run_id("soak", started),
        suite: "soak".to_string(),
        started_at: started,
        duration_secs: suite_started.elapsed().as_secs_f64(),
        git_sha: bench_git_sha(),
        scorer: SCORER_VERSION,
        host: host_info(),
        corpus_manifest_sha256: None,
        aggregates: serde_json::json!({
            "duration_secs_requested": p.duration_secs,
            "iterations": iteration,
            "total_pages_done": cumulative_pages,
            "samples": samples.len(),
            "rss_available": rss_available,
            "rss_slope_mib_per_min_post_warmup": slope,
            "rss_growth_mib_post_warmup": growth,
            "warmup_exclude_secs": SOAK_WARMUP_EXCLUDE_SECS,
            "max_slope_mib_per_min": SOAK_MAX_SLOPE_MIB_PER_MIN,
            "max_growth_mib": SOAK_MAX_GROWTH_MIB,
            "sample_interval_secs": SOAK_SAMPLE_INTERVAL_SECS,
            "workers_per_iteration": 4,
            "max_pages_per_iteration": 25,
            "politeness_delay_secs": 0,
            "samples_file": "samples.jsonl",
        }),
        failure_taxonomy: taxonomy_counts(&pages),
        gates: vec![Gate {
            criterion: "phase1-2b".to_string(),
            suite: "soak".to_string(),
            threshold: format!(
                "post-warmup RSS slope < {} MiB/min AND final-vs-start growth < {} MiB (first {}s excluded)",
                SOAK_MAX_SLOPE_MIB_PER_MIN, SOAK_MAX_GROWTH_MIB, SOAK_WARMUP_EXCLUDE_SECS
            ),
            observed,
            tier: "warning".to_string(),
            verdict: verdict.to_string(),
        }],
        fairness_notes: vec![
            "Repeated crawl-lite iterations (fresh job each, 25 pages/iteration, 4 workers, zero-delay profile) over the loopback fixture for the full duration; RSS sampled from /proc/self/status every 10s into samples.jsonl (the evidence artefact).".to_string(),
            "Leak bounds are published constants in code (bench_suites.rs SOAK_*): slope < 1 MiB/min and growth < 256 MiB after a 60s warmup exclusion — interim values until S5 sets the numeric NFR-5 target (plan §3.1).".to_string(),
        ],
        limitations: vec![
            "RSS sampling is Linux-only (/proc/self/status VmRSS). On macOS/Windows the metric is reported unavailable and the verdict is warn — never fabricated from another process metric.".to_string(),
            "Fresh-job iterations accumulate store rows by design (bounded by duration × rate); DB growth is workload, not leak evidence in this suite.".to_string(),
            "Warning tier until S5 lands the numeric NFR-5 target (plan §3.1); soak is dispatch-only in C1 (no schedule).".to_string(),
        ],
    };
    write_run(&p.out, &record, &pages)?;
    cleanup_workdir(&workdir);
    Ok(0)
}

fn append_sample(path: &Path, sample: &SoakSample) -> Result<(), String> {
    let line = serde_json::json!({
        "t_secs": sample.t_secs,
        "rss_mib": sample.rss_mib,
        "cumulative_pages": sample.cumulative_pages,
        "iteration": sample.iteration,
    });
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    writeln!(file, "{line}").map_err(|e| format!("write sample: {e}"))?;
    file.flush().map_err(|e| format!("flush sample: {e}"))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// compete
// ---------------------------------------------------------------------------

/// Parameters for the `compete` suite (scorer-side comparison loader).
pub struct CompeteParams {
    pub competitor_jsonl: PathBuf,
    pub manifest: PathBuf,
    pub ledger: Option<PathBuf>,
    pub base: String,
    pub out: PathBuf,
}

#[derive(Debug, Clone, Default)]
struct CompetitorRow {
    markdown: String,
    error: String,
}

fn url_path(url: &str) -> String {
    match url.split_once("://") {
        Some((_, rest)) => match rest.find('/') {
            Some(i) => rest[i..].split('?').next().unwrap_or("/").to_string(),
            None => "/".to_string(),
        },
        None => url.split('?').next().unwrap_or(url).to_string(),
    }
}

/// `compete` suite: read the competitor JSONL (`{url, markdown, error}`
/// per line, produced by `bench/competitors/crawl4ai_run.py`), score
/// fresh Nyx extraction over the same manifest URLs against the same
/// goldens with the same scorer, and emit the paired comparison
/// (overall/held-out/per-class means, win/lose/tie, failure counts).
pub async fn run_compete(p: &CompeteParams) -> Result<i32, String> {
    let started = unix_now();
    let suite_started = Instant::now();
    let (manifest, corpora_dir, manifest_sha) = load_validated(&p.manifest, p.ledger.as_deref())?;
    let base = p.base.trim_end_matches('/').to_string();

    // Competitor rows keyed by full URL and by path suffix.
    let text = std::fs::read_to_string(&p.competitor_jsonl)
        .map_err(|e| format!("read {}: {e}", p.competitor_jsonl.display()))?;
    let mut by_url: BTreeMap<String, CompetitorRow> = BTreeMap::new();
    let mut by_path: BTreeMap<String, CompetitorRow> = BTreeMap::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let value: serde_json::Value =
            serde_json::from_str(line).map_err(|e| format!("competitor jsonl parse: {e}"))?;
        let url = value
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let row = CompetitorRow {
            markdown: value
                .get("markdown")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            error: value
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
        };
        by_path.insert(url_path(&url), row.clone());
        by_url.insert(url, row);
    }

    let cache = std::sync::Arc::new(nyx_fetch::RobotsCache::new());
    let opts = bench_fetch_options();
    let mut pages: Vec<PageResult> = Vec::new();
    let mut comparison: Vec<serde_json::Value> = Vec::new();
    let mut nyx_values: Vec<f64> = Vec::new();
    let mut comp_values: Vec<f64> = Vec::new();
    let mut held_nyx: Vec<f64> = Vec::new();
    let mut held_comp: Vec<f64> = Vec::new();
    let mut per_class: BTreeMap<String, (Vec<f64>, Vec<f64>)> = BTreeMap::new();
    let (mut wins, mut losses, mut ties) = (0usize, 0usize, 0usize);
    let (mut nyx_failures, mut comp_failures) = (0usize, 0usize);

    for page in manifest.pages.iter().filter(|pg| pg.expected == "scored") {
        let url = format!("{base}/{}", page.path.trim_start_matches('/'));
        let golden = match &page.golden {
            Some(g) => std::fs::read_to_string(corpora_dir.join(g))
                .map_err(|e| format!("read golden {}: {e}", g))?,
            None => String::new(),
        };
        // Nyx side: fresh fetch + extract over the same URL today.
        let (nyx_score, nyx_taxonomy, nyx_failed) =
            match nyx_fetch::fetch_url_with_cache(&url, &opts, &cache).await {
                Ok(fetched) => {
                    let html = String::from_utf8_lossy(&fetched.body);
                    let extraction = nyx_extract::extract(
                        &html,
                        Some(&fetched.final_url),
                        &nyx_extract::ExtractOptions::default(),
                    );
                    let score = score_page(
                        &golden,
                        &extraction.markdown,
                        &page.boilerplate_markers,
                        Some(&base),
                    );
                    let tax = if extraction.markdown.trim().is_empty() && !golden.trim().is_empty()
                    {
                        Taxonomy::ParseFailure
                    } else if score.composite < 0.90 {
                        Taxonomy::ScoreBelowThreshold
                    } else {
                        Taxonomy::Ok
                    };
                    let v = score.composite;
                    pages.push(PageResult::scored(&page.id, &page.class, tax, score, 0));
                    (v, tax, false)
                }
                Err(e) => {
                    let tax = Taxonomy::from_fetch_error(&e);
                    pages.push(PageResult::new(&page.id, &page.class, tax, 0));
                    (0.0, tax, true)
                }
            };
        if nyx_failed {
            nyx_failures += 1;
        }
        // Competitor side.
        let comp_row = by_url.get(&url).or_else(|| by_path.get(&url_path(&url)));
        let (comp_score, comp_failed) = match comp_row {
            Some(row) if row.error.is_empty() => (
                score_page(
                    &golden,
                    &row.markdown,
                    &page.boilerplate_markers,
                    Some(&base),
                )
                .composite,
                false,
            ),
            _ => (0.0, true),
        };
        if comp_failed {
            comp_failures += 1;
        }
        nyx_values.push(nyx_score);
        comp_values.push(comp_score);
        if page.held_out {
            held_nyx.push(nyx_score);
            held_comp.push(comp_score);
        }
        per_class
            .entry(page.class.clone())
            .or_default()
            .0
            .push(nyx_score);
        per_class
            .entry(page.class.clone())
            .or_default()
            .1
            .push(comp_score);
        let outcome = if nyx_score > comp_score + 1e-9 {
            wins += 1;
            "win"
        } else if comp_score > nyx_score + 1e-9 {
            losses += 1;
            "lose"
        } else {
            ties += 1;
            "tie"
        };
        comparison.push(serde_json::json!({
            "id": page.id,
            "class": page.class,
            "held_out": page.held_out,
            "url": url,
            "nyx_score": nyx_score,
            "competitor_score": comp_score,
            "outcome": outcome,
            "nyx_failed": nyx_failed,
            "competitor_failed": comp_failed,
            "competitor_error": comp_row.map(|r| r.error.clone()).unwrap_or_else(|| "missing".to_string()),
            "nyx_taxonomy": nyx_taxonomy.as_str(),
        }));
    }

    let nyx_mean = mean(&nyx_values).unwrap_or(0.0);
    let comp_mean = mean(&comp_values).unwrap_or(0.0);
    let held_nyx_mean = mean(&held_nyx);
    let held_comp_mean = mean(&held_comp);
    let mut per_class_json = serde_json::Map::new();
    let mut gates: Vec<Gate> = Vec::new();
    for (class, (nv, cv)) in &per_class {
        let n = mean(nv).unwrap_or(0.0);
        let c = mean(cv).unwrap_or(0.0);
        per_class_json.insert(
            class.clone(),
            serde_json::json!({"nyx": n, "competitor": c, "pages": nv.len()}),
        );
        gates.push(Gate {
            criterion: format!("phase1-1-class:{class}"),
            suite: "compete".to_string(),
            threshold: "nyx class mean >= competitor class mean - 0.10".to_string(),
            observed: format!("nyx {n:.4} vs competitor {c:.4}"),
            tier: "blocking".to_string(),
            verdict: if n + 0.10 >= c { "pass" } else { "fail" }.to_string(),
        });
    }
    gates.push(Gate {
        criterion: "phase1-1".to_string(),
        suite: "compete".to_string(),
        threshold: "nyx overall mean >= competitor overall mean".to_string(),
        observed: format!("nyx {nyx_mean:.4} vs competitor {comp_mean:.4}"),
        tier: "blocking".to_string(),
        verdict: if nyx_mean >= comp_mean {
            "pass"
        } else {
            "fail"
        }
        .to_string(),
    });
    match (held_nyx_mean, held_comp_mean) {
        (Some(n), Some(c)) => gates.push(Gate {
            criterion: "phase1-1-held-out".to_string(),
            suite: "compete".to_string(),
            threshold: "nyx held-out mean >= competitor held-out mean".to_string(),
            observed: format!("nyx {n:.4} vs competitor {c:.4}"),
            tier: "blocking".to_string(),
            verdict: if n >= c { "pass" } else { "fail" }.to_string(),
        }),
        _ => gates.push(Gate {
            criterion: "phase1-1-held-out".to_string(),
            suite: "compete".to_string(),
            threshold: "nyx held-out mean >= competitor held-out mean".to_string(),
            observed: "no held-out pages in scored set".to_string(),
            tier: "warning".to_string(),
            verdict: "warn".to_string(),
        }),
    }
    let failed_any = gates.iter().any(|g| g.verdict == "fail");

    let record = RunRecord {
        schema: "nyxbench-result-v1",
        run_id: run_id("compete", started),
        suite: "compete".to_string(),
        started_at: started,
        duration_secs: suite_started.elapsed().as_secs_f64(),
        git_sha: bench_git_sha(),
        scorer: SCORER_VERSION,
        host: host_info(),
        corpus_manifest_sha256: Some(manifest_sha),
        aggregates: serde_json::json!({
            "pages_compared": comparison.len(),
            "nyx_mean": nyx_mean,
            "competitor_mean": comp_mean,
            "held_out": {"nyx": held_nyx_mean, "competitor": held_comp_mean, "pages": held_nyx.len()},
            "per_class": per_class_json,
            "wins": wins, "losses": losses, "ties": ties,
            "nyx_failures": nyx_failures,
            "competitor_failures": comp_failures,
            "competitor_jsonl": p.competitor_jsonl.display().to_string(),
        }),
        failure_taxonomy: taxonomy_counts(&pages),
        gates,
        fairness_notes: vec![
            "Identical manifest scored set and goldens for both sides; one shared scorer (fidelity-scorer-v1). Competitor execution failures and missing rows score 0.0 symmetrically with Nyx fetch failures.".to_string(),
            "Competitor markdown comes from bench/competitors/crawl4ai_run.py (pinned crawl4ai, see that file's header) run sequentially on the same host class; Nyx side is a fresh fetch+extract today against the same fixture server base.".to_string(),
            "Origin prefix (ephemeral fixture port) stripped identically for both sides before scoring.".to_string(),
        ],
        limitations: vec![
            "Comparison is only as fresh as the competitor JSONL: it must be produced against the same server bytes (fixture sha256s are manifest-asserted on the Nyx side).".to_string(),
            "Render-required classes are excluded from criterion 1 in v0 (plan §3.5): this is an HTTP-slice fidelity comparison.".to_string(),
        ],
    };
    write_run(&p.out, &record, &pages)?;
    // Extended comparison report (paired per-page rows) alongside the
    // standard run artefacts.
    let comparison_path = p.out.join("comparison.json");
    let comparison_doc = serde_json::json!({
        "schema": "nyxbench-compete-v1",
        "competitor_jsonl": p.competitor_jsonl.display().to_string(),
        "base": base,
        "pages": comparison,
    });
    std::fs::write(
        &comparison_path,
        serde_json::to_string_pretty(&comparison_doc)
            .map_err(|e| format!("serialise comparison: {e}"))?,
    )
    .map_err(|e| format!("write {}: {e}", comparison_path.display()))?;
    Ok(if failed_any { 1 } else { 0 })
}

// ---------------------------------------------------------------------------
// extract-memory (Spike S5)
// ---------------------------------------------------------------------------

/// Parameters for the `extract-memory` suite.
pub struct ExtractMemoryParams {
    pub reps: usize,
    pub out: PathBuf,
}

/// Page-size classes profiled by Spike S5 (bytes).
pub const EXTRACT_MEMORY_SIZES: [usize; 4] = [128 * 1024, 1 << 20, 5 << 20, 10 << 20];

/// Deterministic generated HTML document of (at least) `size` bytes,
/// truncated to exactly `size` (ASCII only, so truncation is safe).
fn generated_html(size: usize) -> String {
    let mut s = String::with_capacity(size + 256);
    s.push_str(
        "<html><head><title>Memory Fixture</title></head><body><main><h1>Memory Fixture</h1>",
    );
    let block = "<p>The quick brown fox jumps over the lazy dog near the riverbank. \
         See <a href=\"https://example.com/x\">a reference link</a> for details.</p>\n";
    while s.len() < size {
        s.push_str(block);
    }
    s.push_str("</main></body></html>");
    s.truncate(size);
    s
}

/// Hidden worker: extract one generated document and report peak RSS.
/// Prints `NYX_EXTRACT_MD_CHARS=<n>` and `NYX_PEAK_RSS_KIB=<n|unavailable>`.
pub fn run_extract_memory_worker(size_bytes: usize) -> Result<i32, String> {
    let html = generated_html(size_bytes);
    let extraction = nyx_extract::extract(
        &html,
        Some("https://fixture.nyx.test/"),
        &nyx_extract::ExtractOptions::default(),
    );
    println!("NYX_EXTRACT_MD_CHARS={}", extraction.markdown.len());
    match peak_rss_kib() {
        Some(kib) => println!("NYX_PEAK_RSS_KIB={kib}"),
        None => println!("NYX_PEAK_RSS_KIB=unavailable"),
    }
    Ok(0)
}

#[cfg(target_os = "linux")]
fn peak_rss_kib() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn peak_rss_kib() -> Option<u64> {
    None
}

/// `extract-memory` suite (Spike S5): child-process-per-size/rep
/// measurement of peak RSS (VmHWM on Linux) for the DOM extraction
/// pipeline, median of reps. DOM-only profile: no streaming
/// (lol_html) comparison is measured — stated plainly in the
/// methodology rather than implied. Warning-tier gate.
pub fn run_extract_memory(p: &ExtractMemoryParams) -> Result<i32, String> {
    let started = unix_now();
    let suite_started = Instant::now();
    let self_exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let reps = p.reps.max(1);
    let mut rows: Vec<serde_json::Value> = Vec::new();
    let mut pages: Vec<PageResult> = Vec::new();
    let mut all_measured = true;

    for size in EXTRACT_MEMORY_SIZES {
        let mut peaks: Vec<f64> = Vec::new();
        let mut md_chars: Vec<usize> = Vec::new();
        for _rep in 0..reps {
            let t0 = Instant::now();
            let output = Command::new(&self_exe)
                .args(["extract-memory-worker", "--size-bytes", &size.to_string()])
                .output()
                .map_err(|e| format!("spawn extract-memory worker: {e}"))?;
            if !output.status.success() {
                return Err(format!(
                    "extract-memory worker failed for size {size}: {}",
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            let mut peak: Option<f64> = None;
            for line in stdout.lines() {
                if let Some(v) = line.strip_prefix("NYX_PEAK_RSS_KIB=") {
                    peak = v.trim().parse::<f64>().ok();
                }
                if let Some(v) = line.strip_prefix("NYX_EXTRACT_MD_CHARS=") {
                    md_chars.push(v.trim().parse().unwrap_or(0));
                }
            }
            match peak {
                Some(kib) => peaks.push(kib),
                None => all_measured = false,
            }
            pages.push(PageResult::new(
                &format!("size-{size}"),
                "extract-memory",
                if peak.is_some() {
                    Taxonomy::Ok
                } else {
                    Taxonomy::HarnessError
                },
                t0.elapsed().as_millis() as u64,
            ));
        }
        let med = median(&peaks);
        rows.push(serde_json::json!({
            "size_bytes": size,
            "peak_rss_kib_reps": peaks,
            "median_peak_rss_kib": med,
            "median_peak_rss_mib": med.map(|v| v / 1024.0),
            "rss_to_size_ratio": med.map(|v| (v * 1024.0) / size as f64),
            "markdown_chars": md_chars,
        }));
    }

    let verdict = if all_measured { "pass" } else { "warn" };
    let record = RunRecord {
        schema: "nyxbench-result-v1",
        run_id: run_id("extract-memory", started),
        suite: "extract-memory".to_string(),
        started_at: started,
        duration_secs: suite_started.elapsed().as_secs_f64(),
        git_sha: bench_git_sha(),
        scorer: SCORER_VERSION,
        host: host_info(),
        corpus_manifest_sha256: None,
        aggregates: serde_json::json!({
            "sizes": rows,
            "reps_per_size": reps,
            "pipeline": "nyx-extract DOM (scraper)",
            "streaming_comparison": "omitted (DOM-only profile; see limitations)",
            "metric": "VmHWM peak RSS KiB (Linux); unavailable elsewhere",
        }),
        failure_taxonomy: taxonomy_counts(&pages),
        gates: vec![Gate {
            criterion: "s5-memory-profile".to_string(),
            suite: "extract-memory".to_string(),
            threshold: "peak RSS measured per size class (warning tier; numeric NFR-5 bound derived in Spike S5)".to_string(),
            observed: rows
                .iter()
                .filter_map(|r| r.get("median_peak_rss_mib").and_then(|v| v.as_f64()))
                .map(|m| format!("{m:.1}MiB"))
                .collect::<Vec<_>>()
                .join("/")
                .to_string(),
            tier: "warning".to_string(),
            verdict: verdict.to_string(),
        }],
        fairness_notes: vec![
            "Child-process-per-size/rep: each measurement is a fresh allocator and process, so peaks are not contaminated by prior documents in the same process.".to_string(),
            "Documents are generated deterministically in-process (repeated article blocks, ASCII) at exactly the target byte sizes.".to_string(),
            "DOM-only profile: the scraper DOM pipeline is measured as-is; no streaming (lol_html) baseline is included in this suite.".to_string(),
        ],
        limitations: vec![
            "VmHWM is Linux-only; on macOS/Windows the metric is reported unavailable (verdict warn), never fabricated.".to_string(),
            "Peak RSS includes the harness binary's baseline footprint; per-page incremental cost is derived as (peak − 128KiB-class peak) in the Spike S5 analysis, not gated here.".to_string(),
        ],
    };
    write_run(&p.out, &record, &pages)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expected_urls_match_generator_shape() {
        // 200 pages / 4 hosts: 50 each; sorted; hash definition stable.
        let urls = expected_generated_urls(200, 4);
        assert_eq!(urls.len(), 200);
        assert!(urls.contains(&"https://fixture.nyx.test/gen/h3/49".to_string()));
        assert!(!urls.contains(&"https://fixture.nyx.test/gen/h3/50".to_string()));
        assert!(!urls.contains(&"https://fixture.nyx.test/gen/h4/0".to_string()));
        assert_eq!(per_host_len(0, 201, 4), 51);
        assert_eq!(per_host_len(3, 201, 4), 50);
        // Hash of the committed 100k/20 corpus must match the generator's
        // committed expected file definition (recomputed here would take
        // 100k URL builds — still cheap; pin the known value).
        let big = expected_generated_urls(100_000, 20);
        assert_eq!(big.len(), 100_000);
        assert_eq!(
            url_set_sha256(&big),
            "bb00d6e0d6172f1fca765c70b8ea233bf84c11ac3f910b0dc98556bbbd6a1bfc"
        );
    }

    #[test]
    fn median_of_reps() {
        assert_eq!(median(&[3.0]), Some(3.0));
        assert_eq!(median(&[1.0, 3.0, 2.0]), Some(2.0));
        assert_eq!(median(&[1.0, 2.0, 3.0, 4.0]), Some(2.5));
        assert_eq!(median(&[]), None);
    }

    #[test]
    fn soak_slope_detects_growth() {
        let mk = |t: f64, rss: f64| SoakSample {
            t_secs: t,
            rss_mib: Some(rss),
            cumulative_pages: 0,
            iteration: 0,
        };
        // Flat after warmup -> slope ~0.
        let flat: Vec<SoakSample> = (0..=12).map(|i| mk(i as f64 * 10.0, 100.0)).collect();
        let slope = rss_slope_mib_per_min(&flat).unwrap();
        assert!(slope.abs() < 1e-9, "slope={slope}");
        // +2 MiB/min after warmup -> slope ~2 (would fail the bound).
        let rising: Vec<SoakSample> = (0..=12)
            .map(|i| {
                let t = i as f64 * 10.0;
                mk(t, 100.0 + (t / 60.0) * 2.0)
            })
            .collect();
        let slope = rss_slope_mib_per_min(&rising).unwrap();
        assert!((slope - 2.0).abs() < 1e-6, "slope={slope}");
    }

    #[test]
    fn normalize_rewrites_ephemeral_origin() {
        assert_eq!(
            normalize_generated_url("http://127.0.0.1:54321/gen/h2/7", "http://127.0.0.1:54321"),
            "https://fixture.nyx.test/gen/h2/7"
        );
    }
}
