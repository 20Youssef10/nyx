//! Run-record types and writers (bench-v0-plan §1.5): `results.json`,
//! `per-page.jsonl`, and generated `methodology.md` per run directory.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

use crate::score::PageScore;
use crate::taxonomy::Taxonomy;

/// One gate row in `results.json`.
#[derive(Debug, Clone, Serialize)]
pub struct Gate {
    /// Criterion id (`regression`, `phase1-1`, …).
    pub criterion: String,
    /// Suite that produced the verdict.
    pub suite: String,
    /// Human-readable threshold.
    pub threshold: String,
    /// Human-readable observed value.
    pub observed: String,
    /// `blocking|warning`.
    pub tier: String,
    /// `pass|warn|fail|invalid`.
    pub verdict: String,
}

/// One row of `per-page.jsonl`.
#[derive(Debug, Clone, Serialize)]
pub struct PageResult {
    /// Manifest page id.
    pub id: String,
    /// Corpus class.
    pub class: String,
    /// Taxonomy key.
    pub taxonomy: String,
    /// Score components when the page was scored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<PageScore>,
    /// Wall-clock milliseconds spent on this page.
    pub duration_ms: u64,
}

impl PageResult {
    /// Convenience constructor from a taxonomy value.
    pub fn new(id: &str, class: &str, taxonomy: Taxonomy, duration_ms: u64) -> Self {
        PageResult {
            id: id.to_string(),
            class: class.to_string(),
            taxonomy: taxonomy.as_str().to_string(),
            score: None,
            duration_ms,
        }
    }

    /// Constructor for a scored page.
    pub fn scored(
        id: &str,
        class: &str,
        taxonomy: Taxonomy,
        score: PageScore,
        duration_ms: u64,
    ) -> Self {
        PageResult {
            id: id.to_string(),
            class: class.to_string(),
            taxonomy: taxonomy.as_str().to_string(),
            score: Some(score),
            duration_ms,
        }
    }
}

/// Top-level `results.json` record (schema `nyxbench-result-v1`).
#[derive(Debug, Clone, Serialize)]
pub struct RunRecord {
    /// Schema id.
    pub schema: &'static str,
    /// `<unix-secs>-<suite>`.
    pub run_id: String,
    /// Suite name (`fidelity-replay`, `scrape-smoke`, …).
    pub suite: String,
    /// Start time (unix seconds).
    pub started_at: i64,
    /// Wall-clock duration of the suite.
    pub duration_secs: f64,
    /// Git sha the binary was built from (`unknown` when unstamped).
    pub git_sha: String,
    /// Scorer definition version.
    pub scorer: &'static str,
    /// Host info block (§1.5/§3.3 step 7): os/arch/cpu/runner/kernel.
    pub host: serde_json::Value,
    /// Corpus identity (manifest sha256 over the manifest file bytes).
    pub corpus_manifest_sha256: Option<String>,
    /// Aggregate metrics (suite-specific JSON object).
    pub aggregates: serde_json::Value,
    /// Failure-taxonomy counts over all pages.
    pub failure_taxonomy: BTreeMap<String, usize>,
    /// Gate rows.
    pub gates: Vec<Gate>,
    /// Fairness notes rendered verbatim into methodology.md.
    pub fairness_notes: Vec<String>,
    /// Known limitations of this run/slice.
    pub limitations: Vec<String>,
}

/// Best-effort host info block for `results.json` (§3.3 step 7):
/// std-only (no `uname` syscall dependency beyond `/proc` reads on
/// Linux, degrading to `unknown`/`0` elsewhere), plus CI runner
/// environment when present (`RUNNER_*`/`GITHUB_RUN_ID`).
pub fn host_info() -> serde_json::Value {
    #[cfg(target_os = "linux")]
    let (cpu_model, ram_mb, kernel) = (
        procfile_value("/proc/cpuinfo", "model name"),
        procfile_kib_as_mb("/proc/meminfo", "MemTotal:"),
        std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "unknown".to_string()),
    );
    #[cfg(not(target_os = "linux"))]
    let (cpu_model, ram_mb, kernel) = ("unknown".to_string(), 0u64, "unknown".to_string());
    let env_or = |key: &str| std::env::var(key).unwrap_or_else(|_| "unknown".to_string());
    serde_json::json!({
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "cpu_count": std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(0),
        "cpu_model": cpu_model,
        "ram_mb": ram_mb,
        "kernel": kernel,
        "runner_os": env_or("RUNNER_OS"),
        "runner_arch": env_or("RUNNER_ARCH"),
        "runner_name": env_or("RUNNER_NAME"),
        "github_run_id": env_or("GITHUB_RUN_ID"),
        "shared_ci_runner": std::env::var_os("GITHUB_ACTIONS").is_some(),
    })
}

#[cfg(target_os = "linux")]
fn procfile_value(path: &str, key: &str) -> String {
    match std::fs::read_to_string(path) {
        Ok(text) => text
            .lines()
            .find_map(|line| {
                line.split_once(':')
                    .and_then(|(k, v)| (k.trim() == key).then(|| v.trim().to_string()))
            })
            .unwrap_or_else(|| "unknown".to_string()),
        Err(_) => "unknown".to_string(),
    }
}

#[cfg(target_os = "linux")]
fn procfile_kib_as_mb(path: &str, key: &str) -> u64 {
    match std::fs::read_to_string(path) {
        Ok(text) => text
            .lines()
            .find_map(|line| {
                line.strip_prefix(key)
                    .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
            })
            .map(|kib| kib / 1024)
            .unwrap_or(0),
        Err(_) => 0,
    }
}

/// `<unix-secs>-<suite>` run id (no clock-format dependency in v0).
pub fn run_id(suite: &str, started_unix: i64) -> String {
    format!("{started_unix}-{suite}")
}

/// Count taxonomy keys over page results.
pub fn taxonomy_counts(pages: &[PageResult]) -> BTreeMap<String, usize> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for page in pages {
        *counts.entry(page.taxonomy.clone()).or_insert(0) += 1;
    }
    counts
}

/// Render `methodology.md` from a run record: exact inputs, gates,
/// taxonomy, fairness notes (the §3.3 “what could make this unfair”
/// section is mandatory in spirit — always emitted).
pub fn render_methodology(record: &RunRecord) -> String {
    let mut s = String::new();
    s.push_str(&format!("# NyxBench run {}\n\n", record.run_id));
    s.push_str(&format!("- Suite: `{}`\n", record.suite));
    s.push_str(&format!("- Started (unix): `{}`\n", record.started_at));
    s.push_str(&format!(
        "- Duration (secs): `{:.3}`\n",
        record.duration_secs
    ));
    s.push_str(&format!("- Git sha: `{}`\n", record.git_sha));
    s.push_str(&format!("- Scorer: `{}`\n", record.scorer));
    s.push_str(&format!(
        "- Host: `{}` (shared CI runner: {})\n",
        record
            .host
            .get("os")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown"),
        record
            .host
            .get("shared_ci_runner")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    ));
    if let Some(sha) = &record.corpus_manifest_sha256 {
        s.push_str(&format!("- Corpus manifest sha256: `{sha}`\n"));
    }
    s.push_str("\n## Aggregates\n\n```json\n");
    s.push_str(&serde_json::to_string_pretty(&record.aggregates).unwrap_or_else(|_| "{}".into()));
    s.push_str("\n```\n\n## Failure taxonomy\n\n");
    if record.failure_taxonomy.is_empty() {
        s.push_str("(none)\n");
    } else {
        s.push_str("| Outcome | Pages |\n|---|---|\n");
        for (kind, n) in &record.failure_taxonomy {
            s.push_str(&format!("| {kind} | {n} |\n"));
        }
    }
    s.push_str("\n## Gates\n\n");
    if record.gates.is_empty() {
        s.push_str("(none)\n");
    } else {
        s.push_str(
            "| Criterion | Threshold | Observed | Tier | Verdict |\n|---|---|---|---|---|\n",
        );
        for gate in &record.gates {
            s.push_str(&format!(
                "| {} | {} | {} | {} | {} |\n",
                gate.criterion, gate.threshold, gate.observed, gate.tier, gate.verdict
            ));
        }
    }
    s.push_str("\n## Fairness notes — what could make this unfair\n\n");
    for note in &record.fairness_notes {
        s.push_str(&format!("- {note}\n"));
    }
    s.push_str("\n## Limitations\n\n");
    for note in &record.limitations {
        s.push_str(&format!("- {note}\n"));
    }
    s
}

/// Write `results.json`, `per-page.jsonl`, and `methodology.md` into
/// `out_dir` (created if absent). Returns an error string on IO or
/// serialisation failure.
pub fn write_run(out_dir: &Path, record: &RunRecord, pages: &[PageResult]) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("create {}: {e}", out_dir.display()))?;
    let results_json = serde_json::to_string_pretty(&serde_json::json!({
        "schema": record.schema,
        "run_id": record.run_id,
        "suite": record.suite,
        "started_at": record.started_at,
        "duration_secs": record.duration_secs,
        "git_sha": record.git_sha,
        "scorer": record.scorer,
        "host": record.host,
        "corpus_manifest_sha256": record.corpus_manifest_sha256,
        "aggregates": record.aggregates,
        "failure_taxonomy": record.failure_taxonomy,
        "gates": record.gates,
        "fairness_notes": record.fairness_notes,
        "limitations": record.limitations,
        "pages": pages,
    }))
    .map_err(|e| format!("serialise results: {e}"))?;
    std::fs::write(out_dir.join("results.json"), results_json)
        .map_err(|e| format!("write results.json: {e}"))?;
    let mut jsonl = String::new();
    for page in pages {
        let line = serde_json::to_string(page).map_err(|e| format!("serialise page: {e}"))?;
        jsonl.push_str(&line);
        jsonl.push('\n');
    }
    std::fs::write(out_dir.join("per-page.jsonl"), jsonl)
        .map_err(|e| format!("write per-page.jsonl: {e}"))?;
    std::fs::write(out_dir.join("methodology.md"), render_methodology(record))
        .map_err(|e| format!("write methodology.md: {e}"))?;
    Ok(())
}
