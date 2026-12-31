//! Phase 3 Batch 6 session soak (segmented campaign harness).
//!
//! Drives the **real** in-process session stack —
//! `SessionService<AnyStore>` over `ChromiumDriverFactory` (the same
//! composition the session contract suites use) — because
//! `crash_session` / `recover_session` are service APIs with no REST
//! or MCP surface to drive them through. Workload per cycle: create
//! session (managed Chromium), navigate the soak fixture page, list,
//! click, fill a harmless literal, (at the pre-registered cadence:
//! crash + recover with gap assertions), navigate a rotating
//! docs/product/article fixture page, wait, deterministic extract,
//! screenshot only every Nth cycle (bounds snapshot-store growth),
//! close. A small worker pool recycles sessions continuously.
//!
//! Campaign shape (pre-registered in `docs/phase3/PHASE3.md` Batch 6
//! entry): GitHub-hosted jobs cap at 360 min, so the ≥24 h campaign
//! is **segmented** — 6 sequential 4 h segment jobs, each a fresh
//! process over a fresh temporary DB, carrying cumulative counters +
//! `samples.jsonl` forward by artefact (`--prior-state` /
//! `--state-out`). RSS/FD/descendant metrics are therefore
//! per-segment (a process restart resets them, stated honestly);
//! counters are cumulative. This is never an “uninterrupted 24h
//! process”.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nyx_auth::PrincipalService;
use nyx_iface::{
    CloseSessionRequest, CreateSessionRequest, Principal, SessionActRequest, SessionAction, Target,
};
use nyx_session::{ChromiumDriverFactory, PrincipalAuditSink, SessionConfig, SessionService};
use nyx_store::{AnyStore, SqliteStore, StateStore};

use crate::bench_suites::FixtureServer;
use crate::unix_now;

// ---------------------------------------------------------------------------
// Pre-registered budgets (docs/phase3/PHASE3.md Batch 6 entry, 29 Dec 2026).
// These mirror the published Phase 1 SOAK_* constants and add the fixed
// session budgets. They may not be loosened after scored dispatch.
// ---------------------------------------------------------------------------

/// Post-warmup exclusion (seconds) — published Phase 1 constant.
pub const SESSION_SOAK_WARMUP_EXCLUDE_SECS: u64 = 60;
/// Post-warmup RSS slope bound (MiB/min) — published Phase 1 constant.
pub const SESSION_SOAK_MAX_SLOPE_MIB_PER_MIN: f64 = 1.0;
/// Post-warmup RSS growth bound (MiB) — published Phase 1 constant.
pub const SESSION_SOAK_MAX_GROWTH_MIB: f64 = 256.0;
/// Sampling cadence (seconds).
pub const SESSION_SOAK_SAMPLE_INTERVAL_SECS: u64 = 10;
/// Self FD post-warmup growth bound per segment (last-5 mean − first-5 mean).
pub const SESSION_SOAK_MAX_FD_GROWTH: f64 = 64.0;
/// Browser descendant count must return to ≤ baseline + this tolerance.
pub const SESSION_SOAK_DESCENDANT_TOLERANCE: u64 = 2;
/// Summed descendant RSS growth bound vs baseline (MiB), judged on
/// the mean descendant RSS over drained samples only (P4R-2,
/// Phase 4 Batch 0: five drained samples collected by the drain
/// poll at segment end; workload samples with live descendants
/// never enter the statistic).
pub const SESSION_SOAK_MAX_DESCENDANT_RSS_GROWTH_MIB: f64 = 512.0;
/// Drained samples the drain poll retains before the segment ends
/// (consecutive polls at/below baseline + tolerance). Fewer than
/// five is honestly recorded (`descendant_rss_n`) when the drain
/// deadline fires first.
pub const SESSION_SOAK_DRAINED_SAMPLES_REQUIRED: usize = 5;
/// Drain-poll cadence (seconds).
pub const SESSION_SOAK_DRAIN_POLL_INTERVAL_SECS: u64 = 5;
/// Minimum sessions created per (scored) segment.
pub const SESSION_SOAK_MIN_SESSIONS_PER_SEGMENT: u64 = 500;
/// Minimum successful crash-recoveries per (scored) segment.
pub const SESSION_SOAK_MIN_RECOVERIES_PER_SEGMENT: u64 = 4;
/// Maximum cycle failure rate (failed / attempted cycles).
pub const SESSION_SOAK_MAX_FAILURE_RATE: f64 = 0.01;

// ---------------------------------------------------------------------------
// Parameters, state, samples, verdict (pure where it matters: every
// decision below is unit-testable without a browser).
// ---------------------------------------------------------------------------

/// Parameters for one `session-soak` segment run.
pub struct SessionSoakParams {
    /// Workload duration for this segment in seconds.
    pub duration_secs: u64,
    /// Segment index (0-based) within the segmented campaign.
    pub segment_index: u32,
    /// Concurrent worker pool size (continuous session recycling).
    pub workers: usize,
    /// Crash+recover once per N completed cycles per worker (0 = never).
    pub crash_every_cycles: u64,
    /// Screenshot once per N cycles per worker (0 = never).
    pub screenshot_every_cycles: u64,
    /// Path to bench/fixture-server/server.py.
    pub server_py: PathBuf,
    /// Chromium executable (default: $NYX_CHROMIUM_PATH / detection).
    pub chromium: Option<PathBuf>,
    /// Prior segment state JSON (cumulative counters carried forward).
    pub prior_state: Option<PathBuf>,
    /// Where to write this segment’s cumulative state JSON.
    pub state_out: PathBuf,
    /// Run output directory (methodology.md/samples.jsonl/counters.json).
    pub out: PathBuf,
}

/// Workload counters produced by one segment (also the per-segment delta
/// merged into cumulative [`SegmentState`]).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SegmentDelta {
    pub sessions_created: u64,
    pub cycles_attempted: u64,
    pub cycles_completed: u64,
    pub cycles_failed: u64,
    pub actions_by_kind: BTreeMap<String, u64>,
    pub crashes_injected: u64,
    pub recoveries_ok: u64,
    pub gap_assertions_ok: u64,
}

/// Cumulative campaign state carried between segment artefacts.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SegmentState {
    pub schema: u32,
    pub segments_completed: Vec<u32>,
    pub total_workload_secs: f64,
    pub sessions_created: u64,
    pub cycles_attempted: u64,
    pub cycles_completed: u64,
    pub cycles_failed: u64,
    pub actions_by_kind: BTreeMap<String, u64>,
    pub crashes_injected: u64,
    pub recoveries_ok: u64,
    pub gap_assertions_ok: u64,
    pub total_samples: u64,
}

impl Default for SegmentState {
    fn default() -> Self {
        SegmentState {
            schema: 1,
            segments_completed: Vec::new(),
            total_workload_secs: 0.0,
            sessions_created: 0,
            cycles_attempted: 0,
            cycles_completed: 0,
            cycles_failed: 0,
            actions_by_kind: BTreeMap::new(),
            crashes_injected: 0,
            recoveries_ok: 0,
            gap_assertions_ok: 0,
            total_samples: 0,
        }
    }
}

impl SegmentState {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("read prior state {}: {e}", path.display()))?;
        serde_json::from_str(&text)
            .map_err(|e| format!("parse prior state {}: {e}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("create {}: {e}", parent.display()))?;
            }
        }
        let text =
            serde_json::to_string_pretty(self).map_err(|e| format!("encode segment state: {e}"))?;
        std::fs::write(path, format!("{text}\n"))
            .map_err(|e| format!("write {}: {e}", path.display()))
    }

    /// Merge one segment’s delta into the cumulative state.
    pub fn add_delta(
        &mut self,
        segment_index: u32,
        delta: &SegmentDelta,
        workload_secs: f64,
        samples: u64,
    ) {
        if !self.segments_completed.contains(&segment_index) {
            self.segments_completed.push(segment_index);
            self.segments_completed.sort_unstable();
        }
        self.total_workload_secs += workload_secs;
        self.sessions_created += delta.sessions_created;
        self.cycles_attempted += delta.cycles_attempted;
        self.cycles_completed += delta.cycles_completed;
        self.cycles_failed += delta.cycles_failed;
        for (kind, n) in &delta.actions_by_kind {
            *self.actions_by_kind.entry(kind.clone()).or_insert(0) += *n;
        }
        self.crashes_injected += delta.crashes_injected;
        self.recoveries_ok += delta.recoveries_ok;
        self.gap_assertions_ok += delta.gap_assertions_ok;
        self.total_samples += samples;
    }
}

/// One 10 s sample row (segment-relative time; counters cumulative).
#[derive(Debug, Clone, serde::Serialize)]
pub struct SoakSampleRow {
    pub t_secs: f64,
    pub segment_index: u32,
    pub rss_mib: Option<f64>,
    pub fd_count: Option<u64>,
    pub descendant_count: u64,
    pub descendant_rss_mib: Option<f64>,
    /// Drain-poll sample taken at/below baseline + tolerance
    /// (segment end only; workload samples are never `drained`).
    pub drained: bool,
    pub sessions_created_cumulative: u64,
    pub cycles_completed_cumulative: u64,
    pub crashes_cumulative: u64,
    pub recoveries_cumulative: u64,
}

/// Per-segment verdict against the pre-registered budgets.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SegmentVerdict {
    pub pass: bool,
    pub reasons: Vec<String>,
    pub rss_slope_mib_per_min: Option<f64>,
    pub rss_growth_mib: Option<f64>,
    pub fd_growth: Option<f64>,
    pub rss_available: bool,
    pub samples: usize,
    pub post_warmup_samples: usize,
    pub descendant_baseline: u64,
    pub descendant_final: Option<u64>,
    pub descendant_rss_baseline_mib: Option<f64>,
    pub descendant_rss_growth_mib: Option<f64>,
    /// Drain-poll samples at/below baseline + tolerance.
    pub drained_samples: usize,
    /// Mean descendant RSS (MiB) over drained samples only.
    pub descendant_rss_drained_mean_mib: Option<f64>,
    /// Drained samples that carried an RSS value (the `n` behind
    /// `descendant_rss_drained_mean_mib`; five on a completed drain).
    pub descendant_rss_n: usize,
}

/// Least-squares slope over `(x, y)` points; `None` with <2 points or a
/// degenerate (constant-x) series.
pub fn least_squares_slope(pts: &[(f64, f64)]) -> Option<f64> {
    if pts.len() < 2 {
        return None;
    }
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let mut num = 0.0;
    let mut den = 0.0;
    for (x, y) in pts {
        num += (x - mx) * (y - my);
        den += (x - mx) * (x - mx);
    }
    (den > 0.0).then_some(num / den)
}

/// Growth = mean(last 5) − mean(first 5) (the Phase 1 soak convention).
pub fn head_tail_growth(vals: &[f64]) -> Option<f64> {
    if vals.len() < 2 {
        return None;
    }
    let head: Vec<f64> = vals.iter().take(5).copied().collect();
    let tail: Vec<f64> = vals.iter().rev().take(5).copied().collect();
    let mean = |xs: &[f64]| xs.iter().sum::<f64>() / xs.len() as f64;
    Some(mean(&tail) - mean(&head))
}

/// Evaluate one segment against every pre-registered budget. Every
/// failed check contributes a reason string (evidence, not just a bool).
pub fn evaluate_segment_verdict(
    samples: &[SoakSampleRow],
    baseline_descendants: u64,
    baseline_descendant_rss_mib: Option<f64>,
    delta: &SegmentDelta,
) -> SegmentVerdict {
    let warmup = SESSION_SOAK_WARMUP_EXCLUDE_SECS as f64;
    let post: Vec<&SoakSampleRow> = samples.iter().filter(|s| s.t_secs >= warmup).collect();

    let rss_pts: Vec<(f64, f64)> = post
        .iter()
        .filter_map(|s| s.rss_mib.map(|rss| (s.t_secs / 60.0, rss)))
        .collect();
    let slope = least_squares_slope(&rss_pts);
    let rss_vals: Vec<f64> = rss_pts.iter().map(|p| p.1).collect();
    let growth = head_tail_growth(&rss_vals);
    let rss_available = samples.iter().any(|s| s.rss_mib.is_some());

    let fd_vals: Vec<f64> = post
        .iter()
        .filter_map(|s| s.fd_count.map(|f| f as f64))
        .collect();
    let fd_growth = head_tail_growth(&fd_vals);

    let descendant_final = samples.last().map(|s| s.descendant_count);
    // P4R-2: descendant RSS is judged on the mean over drained
    // samples only (drain-poll rows flagged `drained`), never on
    // the final row or on workload-contaminated literal last-5
    // rows. The number of drained samples is recorded honestly;
    // a drain that timed out before five yields n < 5 here.
    let drained_rss: Vec<f64> = samples
        .iter()
        .filter(|s| s.drained)
        .filter_map(|s| s.descendant_rss_mib)
        .collect();
    let drained_samples = samples.iter().filter(|s| s.drained).count();
    let descendant_rss_drained_mean_mib = if drained_rss.is_empty() {
        None
    } else {
        Some(drained_rss.iter().sum::<f64>() / drained_rss.len() as f64)
    };
    let descendant_rss_growth = match (baseline_descendant_rss_mib, descendant_rss_drained_mean_mib)
    {
        (Some(base), Some(mean)) => Some(mean - base),
        _ => None,
    };

    let mut reasons: Vec<String> = Vec::new();
    if !rss_available {
        reasons.push("rss unavailable on this platform (metric not fabricated)".to_string());
    }
    if post.len() < 2 {
        reasons.push(format!(
            "insufficient post-warmup samples ({}) to judge any leak bound",
            post.len()
        ));
    }
    match slope {
        Some(s) if s < SESSION_SOAK_MAX_SLOPE_MIB_PER_MIN => {}
        Some(s) => reasons.push(format!(
            "rss slope {s:.3} MiB/min >= bound {} MiB/min",
            SESSION_SOAK_MAX_SLOPE_MIB_PER_MIN
        )),
        None if rss_available && post.len() >= 2 => {
            reasons.push("rss slope not computable (degenerate sample series)".to_string())
        }
        None => {}
    }
    match growth {
        Some(g) if g < SESSION_SOAK_MAX_GROWTH_MIB => {}
        Some(g) => reasons.push(format!(
            "rss growth {g:.1} MiB >= bound {} MiB",
            SESSION_SOAK_MAX_GROWTH_MIB
        )),
        None => {}
    }
    match fd_growth {
        Some(g) if g < SESSION_SOAK_MAX_FD_GROWTH => {}
        Some(g) => reasons.push(format!(
            "self fd growth {g:.0} >= bound {} per segment",
            SESSION_SOAK_MAX_FD_GROWTH
        )),
        None if post.len() >= 2 => {
            reasons.push("fd count unavailable post-warmup (cannot judge fd bound)".to_string())
        }
        None => {}
    }
    match descendant_final {
        Some(final_count) if final_count <= baseline_descendants + SESSION_SOAK_DESCENDANT_TOLERANCE => {}
        Some(final_count) => reasons.push(format!(
            "browser descendant count {final_count} did not return to baseline {baseline_descendants} (+{} tolerance)",
            SESSION_SOAK_DESCENDANT_TOLERANCE
        )),
        None => reasons.push("no samples recorded (descendant return unverifiable)".to_string()),
    }
    if baseline_descendant_rss_mib.is_some() && drained_samples == 0 {
        reasons.push(
            "no drained samples recorded (descendant RSS unverifiable; drain poll never reached baseline + tolerance)"
                .to_string(),
        );
    }
    match descendant_rss_growth {
        Some(g) if g < SESSION_SOAK_MAX_DESCENDANT_RSS_GROWTH_MIB => {}
        Some(g) => reasons.push(format!(
            "descendant rss growth {g:.1} MiB >= bound {} MiB vs baseline",
            SESSION_SOAK_MAX_DESCENDANT_RSS_GROWTH_MIB
        )),
        None => {}
    }
    if delta.sessions_created < SESSION_SOAK_MIN_SESSIONS_PER_SEGMENT {
        reasons.push(format!(
            "segment minimum workload unmet: {} sessions created < {} minimum",
            delta.sessions_created, SESSION_SOAK_MIN_SESSIONS_PER_SEGMENT
        ));
    }
    if delta.recoveries_ok < SESSION_SOAK_MIN_RECOVERIES_PER_SEGMENT {
        reasons.push(format!(
            "segment minimum crash-recoveries unmet: {} < {} minimum",
            delta.recoveries_ok, SESSION_SOAK_MIN_RECOVERIES_PER_SEGMENT
        ));
    }
    if delta.crashes_injected != delta.recoveries_ok {
        reasons.push(format!(
            "recovery success is not total: {} crashes injected, {} recoveries ok",
            delta.crashes_injected, delta.recoveries_ok
        ));
    }
    if delta.gap_assertions_ok != delta.recoveries_ok {
        reasons.push(format!(
            "recovery gap assertions failed for some recoveries: {} gap-ok of {} recoveries",
            delta.gap_assertions_ok, delta.recoveries_ok
        ));
    }
    let attempted = delta.cycles_attempted.max(1) as f64;
    let failure_rate = delta.cycles_failed as f64 / attempted;
    if failure_rate > SESSION_SOAK_MAX_FAILURE_RATE {
        reasons.push(format!(
            "cycle failure rate {failure_rate:.4} > bound {} ({} failed / {} attempted)",
            SESSION_SOAK_MAX_FAILURE_RATE, delta.cycles_failed, delta.cycles_attempted
        ));
    }

    SegmentVerdict {
        pass: reasons.is_empty(),
        reasons,
        rss_slope_mib_per_min: slope,
        rss_growth_mib: growth,
        fd_growth,
        rss_available,
        samples: samples.len(),
        post_warmup_samples: post.len(),
        descendant_baseline: baseline_descendants,
        descendant_final,
        descendant_rss_baseline_mib: baseline_descendant_rss_mib,
        descendant_rss_growth_mib: descendant_rss_growth,
        drained_samples,
        descendant_rss_drained_mean_mib,
        descendant_rss_n: drained_rss.len(),
    }
}

/// Copy a prior segment’s `samples.jsonl` (sibling of its state file)
/// into this segment’s output so the campaign samples file is cumulative
/// across artefacts. Returns the number of lines carried (0 when no
/// prior samples file exists).
pub fn carry_prior_samples(prior_state: &Path, out_samples: &Path) -> Result<u64, String> {
    let Some(dir) = prior_state.parent() else {
        return Ok(0);
    };
    let prior_samples = dir.join("samples.jsonl");
    if !prior_samples.exists() {
        return Ok(0);
    }
    let text = std::fs::read_to_string(&prior_samples)
        .map_err(|e| format!("read prior samples {}: {e}", prior_samples.display()))?;
    let lines = text.lines().count() as u64;
    if lines == 0 {
        return Ok(0);
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_samples)
        .map_err(|e| format!("open {}: {e}", out_samples.display()))?;
    for line in text.lines() {
        writeln!(file, "{line}").map_err(|e| format!("carry samples: {e}"))?;
    }
    file.flush().map_err(|e| format!("flush samples: {e}"))?;
    Ok(lines)
}

// ---------------------------------------------------------------------------
// /proc sampling helpers (Linux; honest `None`/`0` elsewhere).
// ---------------------------------------------------------------------------

/// Parent pid from one `/proc/<pid>/stat` line. Pure (unit-tested): the
/// comm field may contain spaces/parens, so parse after the last `)`.
pub fn parse_ppid(stat_line: &str) -> Option<u32> {
    let close = stat_line.rfind(')')?;
    let rest = stat_line.get(close + 2..)?;
    // rest: "state ppid pgrp ..."
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// All descendants of `root` given a pid→ppid map (pure, unit-tested).
pub fn descendants_of(root: u32, parents: &HashMap<u32, u32>) -> HashSet<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, ppid) in parents {
        children.entry(*ppid).or_default().push(*pid);
    }
    let mut seen: HashSet<u32> = HashSet::new();
    let mut stack: Vec<u32> = children.get(&root).cloned().unwrap_or_default();
    while let Some(pid) = stack.pop() {
        if seen.insert(pid) {
            if let Some(kids) = children.get(&pid) {
                stack.extend(kids.iter().copied());
            }
        }
    }
    seen
}

#[cfg(target_os = "linux")]
fn self_rss_mib() -> Option<f64> {
    proc_rss_mib(std::process::id())
}

#[cfg(target_os = "linux")]
fn proc_rss_mib(pid: u32) -> Option<f64> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kib: f64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kib / 1024.0);
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn self_rss_mib() -> Option<f64> {
    None
}

#[cfg(target_os = "linux")]
fn self_fd_count() -> Option<u64> {
    std::fs::read_dir("/proc/self/fd")
        .ok()
        .map(|rd| rd.count() as u64)
}

#[cfg(not(target_os = "linux"))]
fn self_fd_count() -> Option<u64> {
    None
}

/// (descendant count, summed descendant RSS MiB) via a /proc ppid scan.
#[cfg(target_os = "linux")]
fn descendant_stats() -> (u64, Option<f64>) {
    let root = std::process::id();
    let mut parents: HashMap<u32, u32> = HashMap::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return (0, None);
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if pid == root {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        if let Some(ppid) = parse_ppid(&stat) {
            parents.insert(pid, ppid);
        }
    }
    let descendants = descendants_of(root, &parents);
    let mut rss_sum = 0.0f64;
    let mut any = false;
    for pid in &descendants {
        if let Some(rss) = proc_rss_mib(*pid) {
            rss_sum += rss;
            any = true;
        }
    }
    (descendants.len() as u64, any.then_some(rss_sum))
}

#[cfg(not(target_os = "linux"))]
fn descendant_stats() -> (u64, Option<f64>) {
    (0, None)
}

// ---------------------------------------------------------------------------
// Workload: one worker repeatedly recycling real sessions.
// ---------------------------------------------------------------------------

type SharedCounters = Arc<tokio::sync::Mutex<SegmentDelta>>;

fn act_request(session_id: &str, actions: Vec<SessionAction>) -> SessionActRequest {
    SessionActRequest {
        session_id: Some(session_id.to_string()),
        actions,
        on_failure: Some("continue".to_string()),
    }
}

/// Run one action batch; count every attempted action by kind; succeed
/// only when the service call succeeds and every result is `"ok"`.
async fn act_counted(
    service: &SessionService<AnyStore>,
    principal: &Principal,
    session_id: &str,
    actions: Vec<SessionAction>,
    counters: &SharedCounters,
) -> Result<(), String> {
    {
        let mut c = counters.lock().await;
        for action in &actions {
            *c.actions_by_kind
                .entry(action.kind().to_string())
                .or_insert(0) += 1;
        }
    }
    let results = service
        .act(principal, &act_request(session_id, actions))
        .await
        .map_err(|e| e.to_string())?;
    for r in &results {
        if r.status != "ok" {
            return Err(format!("action {} status {}", r.action, r.status));
        }
    }
    Ok(())
}

struct WorkerCtx {
    service: Arc<SessionService<AnyStore>>,
    principal: Principal,
    base: String,
    end: Instant,
    crash_every_cycles: u64,
    screenshot_every_cycles: u64,
    counters: SharedCounters,
}

/// Rotating second-navigation targets (docs / product / article).
const ROTATING_PAGES: [&str; 3] = [
    "docs/getting-started.html",
    "product/widget.html",
    "static-article/guide.html",
];

async fn run_cycle(ctx: &WorkerCtx, worker_id: usize, cycle: u64) -> Result<(), String> {
    let info = ctx
        .service
        .create_session(&ctx.principal, &CreateSessionRequest::default())
        .await
        .map_err(|e| format!("create: {e}"))?;
    {
        let mut c = ctx.counters.lock().await;
        c.sessions_created += 1;
    }
    let sid = info.id;
    let inner: Result<(), String> = async {
        // Navigate the interactive soak fixture, list, click, fill a
        // harmless literal (the fill row is what crash-recovery must
        // record as a gap and never replay).
        act_counted(
            &ctx.service,
            &ctx.principal,
            &sid,
            vec![SessionAction::Navigate {
                url: format!("{}/soak.html", ctx.base),
                timeout_ms: None,
            }],
            &ctx.counters,
        )
        .await?;
        act_counted(
            &ctx.service,
            &ctx.principal,
            &sid,
            vec![SessionAction::List {
                interactive_only: true,
            }],
            &ctx.counters,
        )
        .await?;
        act_counted(
            &ctx.service,
            &ctx.principal,
            &sid,
            vec![SessionAction::Click {
                target: Some(Target::Css {
                    selector: "#action-btn".into(),
                }),
                selector: None,
                mode: nyx_iface::ClickMode::Dom,
            }],
            &ctx.counters,
        )
        .await?;
        act_counted(
            &ctx.service,
            &ctx.principal,
            &sid,
            vec![SessionAction::Fill {
                target: Some(Target::Css {
                    selector: "#name-input".into(),
                }),
                selector: None,
                value: Some(nyx_iface::FillValue::Text {
                    text: "soak-harmless".into(),
                }),
                text: None,
            }],
            &ctx.counters,
        )
        .await?;

        // Crash injection at the pre-registered cadence: crash the
        // live driver, then recover through the journal. Assertions:
        // recovery succeeds, `fill` is a replay gap (never replayed),
        // and no fill kind appears in the replayed set.
        if ctx.crash_every_cycles > 0 && cycle.is_multiple_of(ctx.crash_every_cycles) {
            ctx.service
                .crash_session(&ctx.principal, &sid)
                .await
                .map_err(|e| format!("crash: {e}"))?;
            {
                let mut c = ctx.counters.lock().await;
                c.crashes_injected += 1;
            }
            let report = ctx
                .service
                .recover_session(&ctx.principal, &sid)
                .await
                .map_err(|e| format!("recover: {e}"))?;
            let fill_is_gap = report.gaps.iter().any(|g| g.kind == "fill");
            let fill_replayed = report.replayed_kinds.iter().any(|k| k == "fill");
            {
                let mut c = ctx.counters.lock().await;
                c.recoveries_ok += 1;
                if fill_is_gap && !fill_replayed {
                    c.gap_assertions_ok += 1;
                }
            }
            if !fill_is_gap || fill_replayed {
                return Err(format!(
                    "recovery gap assertion failed: fill_is_gap={fill_is_gap} fill_replayed={fill_replayed}"
                ));
            }
        }

        let page = ROTATING_PAGES[(worker_id + cycle as usize) % ROTATING_PAGES.len()];
        act_counted(
            &ctx.service,
            &ctx.principal,
            &sid,
            vec![SessionAction::Navigate {
                url: format!("{}/{page}", ctx.base),
                timeout_ms: None,
            }],
            &ctx.counters,
        )
        .await?;
        act_counted(
            &ctx.service,
            &ctx.principal,
            &sid,
            vec![SessionAction::WaitFor {
                selector: None,
                spec: Some(nyx_iface::WaitSpec::Selector {
                    target: Target::Css {
                        selector: "h1".into(),
                    },
                }),
                timeout_ms: Some(5_000),
            }],
            &ctx.counters,
        )
        .await?;
        act_counted(
            &ctx.service,
            &ctx.principal,
            &sid,
            vec![SessionAction::Extract {
                schema: None,
                strategy: "auto".into(),
                into_dataset: None,
            }],
            &ctx.counters,
        )
        .await?;
        if ctx.screenshot_every_cycles > 0 && cycle.is_multiple_of(ctx.screenshot_every_cycles) {
            act_counted(
                &ctx.service,
                &ctx.principal,
                &sid,
                vec![SessionAction::Screenshot {
                    full: false,
                    format: "png".into(),
                    target: None,
                }],
                &ctx.counters,
            )
            .await?;
        }
        Ok(())
    }
    .await;
    // Always attempt close (recovered or not) so browsers recycle.
    let _ = ctx
        .service
        .close_session(&ctx.principal, &sid, &CloseSessionRequest::default())
        .await;
    inner
}

async fn worker_loop(ctx: Arc<WorkerCtx>, worker_id: usize) {
    let mut cycle: u64 = 0;
    while Instant::now() < ctx.end {
        cycle += 1;
        {
            let mut c = ctx.counters.lock().await;
            c.cycles_attempted += 1;
        }
        match run_cycle(&ctx, worker_id, cycle).await {
            Ok(()) => {
                let mut c = ctx.counters.lock().await;
                c.cycles_completed += 1;
            }
            Err(_e) => {
                let mut c = ctx.counters.lock().await;
                c.cycles_failed += 1;
            }
        }
    }
}

fn temp_db_dir(tag: &str) -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    Ok(dir)
}

fn append_sample(path: &Path, row: &SoakSampleRow) -> Result<(), String> {
    let line = serde_json::to_string(row).map_err(|e| format!("encode sample: {e}"))?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    writeln!(file, "{line}").map_err(|e| format!("write sample: {e}"))?;
    file.flush().map_err(|e| format!("flush sample: {e}"))?;
    Ok(())
}

/// Run one soak segment. Exit-code semantics mirror the other suites:
/// `0` = segment verdict pass, `1` = verdict fail (evidence recorded,
/// never hidden), `Err` = invalid run (harness exit 3 upstream).
pub async fn run_session_soak(p: &SessionSoakParams) -> Result<i32, String> {
    let started_at = unix_now();
    std::fs::create_dir_all(&p.out).map_err(|e| format!("create {}: {e}", p.out.display()))?;
    let samples_path = p.out.join("samples.jsonl");
    let _ = std::fs::remove_file(&samples_path);

    // Cumulative state: prior segment (if any) + this segment’s delta.
    let mut cumulative = match &p.prior_state {
        Some(path) => SegmentState::load(path)?,
        None => SegmentState::default(),
    };
    let prior_samples_carried = match &p.prior_state {
        Some(path) => carry_prior_samples(path, &samples_path)?,
        None => 0,
    };

    let server = FixtureServer::spawn(&p.server_py, 2_000, 20)?;
    let base = server.base();

    let workdir = temp_db_dir("session-soak")?;
    let db_path = workdir.join("nyx.db");
    let store = Arc::new(AnyStore::Sqlite(
        SqliteStore::connect(&db_path)
            .await
            .map_err(|e| format!("session-soak connect: {e}"))?,
    ));
    store
        .init_schema()
        .await
        .map_err(|e| format!("session-soak init schema: {e}"))?;
    let auth = Arc::new(PrincipalService::new(Arc::clone(&store)));
    let owner = auth
        .bootstrap_owner(unix_now())
        .await
        .map_err(|e| format!("session-soak owner bootstrap: {e}"))?;
    let audit = Arc::new(PrincipalAuditSink::new(Arc::clone(&auth)));

    let executable = p.chromium.clone().or_else(|| {
        std::env::var_os("NYX_CHROMIUM_PATH")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });
    let no_sandbox = std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1");
    let mut factory = ChromiumDriverFactory::new(executable, no_sandbox);
    for scheme in ["http", "https"] {
        factory.private_grants.push(nyx_render::RenderGrant {
            scheme: scheme.to_string(),
            host: "127.0.0.1".to_string(),
            port: None,
            reason: "session soak loopback fixture grant (Batch 6)".to_string(),
        });
    }
    let service = Arc::new(SessionService::new(
        Arc::clone(&store),
        Arc::clone(&auth),
        audit,
        Arc::new(factory),
        SessionConfig::default(),
    ));

    // Baseline descendant stats: fixture + service up, pool not started.
    let (baseline_descendants, baseline_descendant_rss) = descendant_stats();

    let counters: SharedCounters = Arc::new(tokio::sync::Mutex::new(SegmentDelta::default()));
    let end = Instant::now() + Duration::from_secs(p.duration_secs);
    let ctx = Arc::new(WorkerCtx {
        service: Arc::clone(&service),
        principal: owner,
        base,
        end,
        crash_every_cycles: p.crash_every_cycles,
        screenshot_every_cycles: p.screenshot_every_cycles,
        counters: Arc::clone(&counters),
    });
    let mut handles = Vec::new();
    for worker_id in 0..p.workers.max(1) {
        let worker_ctx = Arc::clone(&ctx);
        handles.push(tokio::spawn(async move {
            worker_loop(worker_ctx, worker_id).await;
        }));
    }

    let suite_started = Instant::now();
    let mut samples: Vec<SoakSampleRow> = Vec::new();
    let mut next_sample_at = 0.0f64;
    loop {
        let t = suite_started.elapsed().as_secs_f64();
        if t >= p.duration_secs as f64 {
            break;
        }
        if t >= next_sample_at {
            let (desc_count, desc_rss) = descendant_stats();
            let snap = counters.lock().await.clone();
            let row = SoakSampleRow {
                t_secs: t,
                segment_index: p.segment_index,
                rss_mib: self_rss_mib(),
                fd_count: self_fd_count(),
                descendant_count: desc_count,
                descendant_rss_mib: desc_rss,
                drained: false,
                sessions_created_cumulative: cumulative.sessions_created + snap.sessions_created,
                cycles_completed_cumulative: cumulative.cycles_completed + snap.cycles_completed,
                crashes_cumulative: cumulative.crashes_injected + snap.crashes_injected,
                recoveries_cumulative: cumulative.recoveries_ok + snap.recoveries_ok,
            };
            append_sample(&samples_path, &row)?;
            samples.push(row);
            next_sample_at = t + SESSION_SOAK_SAMPLE_INTERVAL_SECS as f64;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    for handle in handles {
        let _ = handle.await;
    }

    // Drain poll (≤60 s, every 5 s): retain SESSION_SOAK_DRAINED_SAMPLES_REQUIRED
    // consecutive drained samples (descendant count at/below baseline + tol)
    // before ending the segment (P4R-2). If the deadline fires first,
    // whatever drained samples exist are recorded honestly (verdict
    // `drained_samples` / `descendant_rss_n` fields carry the count).
    let drain_deadline = Instant::now() + Duration::from_secs(60);
    let mut consecutive_drained = 0usize;
    loop {
        let (desc_count, desc_rss) = descendant_stats();
        let snap = counters.lock().await.clone();
        let row = SoakSampleRow {
            t_secs: suite_started.elapsed().as_secs_f64(),
            segment_index: p.segment_index,
            rss_mib: self_rss_mib(),
            fd_count: self_fd_count(),
            descendant_count: desc_count,
            descendant_rss_mib: desc_rss,
            drained: desc_count <= baseline_descendants + SESSION_SOAK_DESCENDANT_TOLERANCE,
            sessions_created_cumulative: cumulative.sessions_created + snap.sessions_created,
            cycles_completed_cumulative: cumulative.cycles_completed + snap.cycles_completed,
            crashes_cumulative: cumulative.crashes_injected + snap.crashes_injected,
            recoveries_cumulative: cumulative.recoveries_ok + snap.recoveries_ok,
        };
        let drained = row.drained;
        append_sample(&samples_path, &row)?;
        samples.push(row);
        if drained {
            consecutive_drained += 1;
        } else {
            consecutive_drained = 0;
        }
        if consecutive_drained >= SESSION_SOAK_DRAINED_SAMPLES_REQUIRED
            || Instant::now() >= drain_deadline
        {
            break;
        }
        tokio::time::sleep(Duration::from_secs(SESSION_SOAK_DRAIN_POLL_INTERVAL_SECS)).await;
    }

    let delta = counters.lock().await.clone();
    let workload_secs = suite_started.elapsed().as_secs_f64();
    let verdict = evaluate_segment_verdict(
        &samples,
        baseline_descendants,
        baseline_descendant_rss,
        &delta,
    );

    cumulative.add_delta(p.segment_index, &delta, workload_secs, samples.len() as u64);
    cumulative.save(&p.state_out)?;

    let counters_json = serde_json::json!({
        "suite": "session-soak",
        "segment_index": p.segment_index,
        "started_at_unix": started_at,
        "duration_secs_requested": p.duration_secs,
        "workload_secs_measured": workload_secs,
        "workers": p.workers.max(1),
        "crash_every_cycles": p.crash_every_cycles,
        "screenshot_every_cycles": p.screenshot_every_cycles,
        "prior_samples_carried": prior_samples_carried,
        "segment_delta": delta,
        "cumulative_state": cumulative,
        "verdict": verdict,
        "budgets": {
            "warmup_exclude_secs": SESSION_SOAK_WARMUP_EXCLUDE_SECS,
            "max_slope_mib_per_min": SESSION_SOAK_MAX_SLOPE_MIB_PER_MIN,
            "max_growth_mib": SESSION_SOAK_MAX_GROWTH_MIB,
            "max_fd_growth_per_segment": SESSION_SOAK_MAX_FD_GROWTH,
            "descendant_tolerance": SESSION_SOAK_DESCENDANT_TOLERANCE,
            "max_descendant_rss_growth_mib": SESSION_SOAK_MAX_DESCENDANT_RSS_GROWTH_MIB,
            "drained_samples_required": SESSION_SOAK_DRAINED_SAMPLES_REQUIRED,
            "descendant_rss_statistic": "mean descendant RSS over drained samples only (drain-poll rows at/below baseline + tolerance), minus baseline; n recorded as descendant_rss_n",
            "min_sessions_per_segment": SESSION_SOAK_MIN_SESSIONS_PER_SEGMENT,
            "min_recoveries_per_segment": SESSION_SOAK_MIN_RECOVERIES_PER_SEGMENT,
            "max_failure_rate": SESSION_SOAK_MAX_FAILURE_RATE,
            "sample_interval_secs": SESSION_SOAK_SAMPLE_INTERVAL_SECS,
        },
        "segmented_campaign_note": "Segmented campaign per PHASE3 Batch 6 pre-registration: fresh process + fresh temporary DB per segment; counters and samples.jsonl carry across segment artefacts; RSS/FD/descendant metrics are per-segment. Not an uninterrupted 24h process.",
    });
    let counters_path = p.out.join("counters.json");
    std::fs::write(
        &counters_path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&counters_json).unwrap_or_default()
        ),
    )
    .map_err(|e| format!("write {}: {e}", counters_path.display()))?;

    let verdict_word = if verdict.pass { "PASS" } else { "FAIL" };
    let methodology = format!(
        "# session-soak segment {idx} — methodology\n\n\
         Segmented Phase 3 Batch 6 campaign segment {idx} (fresh process, fresh temporary DB; \
         cumulative counters + samples.jsonl carried by artefact from segment artefacts). \
         This is a segmented campaign totalling ≥24h of workload across 6×4h segments — \
         **not an uninterrupted 24h process**.\n\n\
         Workload: {workers} workers continuously recycling real sessions over the in-process \
         `SessionService` + `ChromiumDriverFactory` stack against the loopback fixture server \
         (soak.html controls page + rotating docs/product/article pages): create → navigate → \
         list → click → fill (harmless literal) → [crash+recover every {crash_every} cycles/worker] \
         → navigate → wait → deterministic extract → [screenshot every {shot_every} cycles] → close. \
         Owner principal (owner-local host; agent-scoped session paths are covered by the Batch 1\n\
         contract suites). Samples every {interval}s: self RSS (/proc/self/status), self FD count \
         (/proc/self/fd), browser descendant count + summed RSS (ppid scan from the harness pid), \
         cumulative counters.\n\n\
         Budgets (pre-registered 29 Dec 2026, docs/phase3/PHASE3.md Batch 6 entry): slope < {slope} \
         MiB/min, growth < {growth} MiB (60s warmup exclusion), FD growth < {fd} per segment, \
         descendants return to baseline +{tol}, descendant RSS growth < {drrss} MiB judged on the mean over drained samples only (five consecutive drain-poll samples at/below baseline +{tol} retained at segment end; workload samples with live descendants never enter the statistic; the drained count n is recorded in the verdict), ≥{minsess} \
         sessions and ≥{minrec} recoveries per segment, failure rate ≤ {maxfail}.\n\n\
         ## Verdict: {verdict_word}\n\n\
         - rss slope (MiB/min): {slope_obs:?}\n\
         - rss growth (MiB): {growth_obs:?}\n\
         - fd growth: {fd_obs:?}\n\
         - descendants: baseline {dbase}, final {dfinal:?}\n\
         - descendant rss growth (MiB, drained-mean − baseline): {drss_obs:?} (drained mean {drss_mean:?} MiB over n={drss_n} drained samples; {drained} drained samples recorded)\n\
         - sessions created (segment): {sess}\n\
         - cycles attempted/completed/failed (segment): {att}/{comp}/{fail}\n\
         - crashes injected / recoveries ok / gap assertions ok (segment): {crash}/{rec}/{gap}\n\
         - actions by kind (segment): {actions}\n\
         - samples: {nsamples} (post-warmup {npost}), prior samples carried: {carried}\n\
         - cumulative sessions/cycles: {csess}/{ccyc} over {cworkload:.0}s workload in segments {segs:?}\n\n\
         {reasons}\n",
        idx = p.segment_index,
        workers = p.workers.max(1),
        crash_every = p.crash_every_cycles,
        shot_every = p.screenshot_every_cycles,
        interval = SESSION_SOAK_SAMPLE_INTERVAL_SECS,
        slope = SESSION_SOAK_MAX_SLOPE_MIB_PER_MIN,
        growth = SESSION_SOAK_MAX_GROWTH_MIB,
        fd = SESSION_SOAK_MAX_FD_GROWTH,
        tol = SESSION_SOAK_DESCENDANT_TOLERANCE,
        drrss = SESSION_SOAK_MAX_DESCENDANT_RSS_GROWTH_MIB,
        minsess = SESSION_SOAK_MIN_SESSIONS_PER_SEGMENT,
        minrec = SESSION_SOAK_MIN_RECOVERIES_PER_SEGMENT,
        maxfail = SESSION_SOAK_MAX_FAILURE_RATE,
        verdict_word = verdict_word,
        slope_obs = verdict.rss_slope_mib_per_min,
        growth_obs = verdict.rss_growth_mib,
        fd_obs = verdict.fd_growth,
        dbase = verdict.descendant_baseline,
        dfinal = verdict.descendant_final,
        drss_obs = verdict.descendant_rss_growth_mib,
        drss_mean = verdict.descendant_rss_drained_mean_mib,
        drss_n = verdict.descendant_rss_n,
        drained = verdict.drained_samples,
        sess = delta.sessions_created,
        att = delta.cycles_attempted,
        comp = delta.cycles_completed,
        fail = delta.cycles_failed,
        crash = delta.crashes_injected,
        rec = delta.recoveries_ok,
        gap = delta.gap_assertions_ok,
        actions = serde_json::to_string(&delta.actions_by_kind).unwrap_or_default(),
        nsamples = verdict.samples,
        npost = verdict.post_warmup_samples,
        carried = prior_samples_carried,
        csess = cumulative.sessions_created,
        ccyc = cumulative.cycles_completed,
        cworkload = cumulative.total_workload_secs,
        segs = cumulative.segments_completed,
        reasons = if verdict.reasons.is_empty() {
            "All pre-registered segment budgets held.".to_string()
        } else {
            verdict
                .reasons
                .iter()
                .map(|r| format!("- FAIL: {r}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
    );
    let methodology_path = p.out.join("methodology.md");
    std::fs::write(&methodology_path, methodology)
        .map_err(|e| format!("write {}: {e}", methodology_path.display()))?;

    let _ = std::fs::remove_dir_all(&workdir);
    Ok(if verdict.pass { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(t: f64, rss: f64, fd: u64, descendants: u64) -> SoakSampleRow {
        SoakSampleRow {
            t_secs: t,
            segment_index: 0,
            rss_mib: Some(rss),
            fd_count: Some(fd),
            descendant_count: descendants,
            descendant_rss_mib: Some(300.0),
            // Tests use baseline 1 + tolerance 2: rows at/below 3 count drained.
            drained: descendants <= 3,
            sessions_created_cumulative: 0,
            cycles_completed_cumulative: 0,
            crashes_cumulative: 0,
            recoveries_cumulative: 0,
        }
    }

    fn passing_delta() -> SegmentDelta {
        SegmentDelta {
            sessions_created: 600,
            cycles_attempted: 600,
            cycles_completed: 600,
            cycles_failed: 0,
            actions_by_kind: BTreeMap::new(),
            crashes_injected: 6,
            recoveries_ok: 6,
            gap_assertions_ok: 6,
        }
    }

    fn flat_samples() -> Vec<SoakSampleRow> {
        (0..20)
            .map(|i| row(i as f64 * 10.0, 100.0, 50, 1))
            .collect()
    }

    #[test]
    fn slope_flat_and_rising() {
        let flat: Vec<(f64, f64)> = (0..10).map(|i| (i as f64, 100.0)).collect();
        assert!(least_squares_slope(&flat).unwrap().abs() < 1e-9);
        let rising: Vec<(f64, f64)> = (0..10)
            .map(|i| (i as f64, 100.0 + 2.0 * i as f64))
            .collect();
        assert!((least_squares_slope(&rising).unwrap() - 2.0).abs() < 1e-9);
        assert!(least_squares_slope(&[(1.0, 2.0)]).is_none());
        assert!(least_squares_slope(&[(1.0, 2.0), (1.0, 3.0)]).is_none());
    }

    #[test]
    fn head_tail_growth_cases() {
        assert_eq!(head_tail_growth(&[]), None);
        assert_eq!(head_tail_growth(&[5.0]), None);
        let vals: Vec<f64> = (0..10).map(|i| i as f64).collect();
        // head mean(0..5)=2, tail mean(5..10)=7 → growth 5.
        assert!((head_tail_growth(&vals).unwrap() - 5.0).abs() < 1e-9);
    }

    #[test]
    fn parse_ppid_handles_spaces_in_comm() {
        // comm containing a space: "123 (my chrome) S 456 123 ..."
        assert_eq!(parse_ppid("123 (my chrome) S 456 123 0"), Some(456));
        assert_eq!(parse_ppid("7 (chrome) R 1 7 0"), Some(1));
        assert_eq!(parse_ppid("garbage"), None);
    }

    #[test]
    fn descendants_bfs_finds_transitive_only() {
        let parents: HashMap<u32, u32> = [
            (10, 1),  // child of root 1
            (11, 10), // grandchild
            (12, 11), // great-grandchild
            (20, 2),  // unrelated tree
            (1, 0),
        ]
        .iter()
        .copied()
        .collect();
        let found = descendants_of(1, &parents);
        assert_eq!(found, HashSet::from([10, 11, 12]));
        assert!(descendants_of(99, &parents).is_empty());
    }

    #[test]
    fn verdict_passes_on_flat_evidence() {
        let v = evaluate_segment_verdict(&flat_samples(), 1, Some(300.0), &passing_delta());
        assert!(v.pass, "reasons: {:?}", v.reasons);
        assert!(v.rss_slope_mib_per_min.unwrap().abs() < 1e-9);
    }

    #[test]
    fn verdict_fails_on_rising_rss() {
        // +3 MiB/min after warmup: slope 3.0 > 1.0 bound.
        let samples: Vec<SoakSampleRow> = (0..20)
            .map(|i| {
                let t = i as f64 * 10.0;
                let rss = if t < 60.0 {
                    100.0
                } else {
                    100.0 + (t - 60.0) / 60.0 * 3.0
                };
                row(t, rss, 50, 1)
            })
            .collect();
        let v = evaluate_segment_verdict(&samples, 1, Some(300.0), &passing_delta());
        assert!(!v.pass);
        assert!(
            v.reasons.iter().any(|r| r.contains("slope")),
            "{:?}",
            v.reasons
        );
    }

    #[test]
    fn verdict_fails_on_fd_growth_and_descendant_leak() {
        let mut samples = flat_samples();
        for (i, s) in samples.iter_mut().enumerate() {
            if i >= 15 {
                s.fd_count = Some(500);
                s.descendant_count = 9;
                s.descendant_rss_mib = Some(2000.0);
            }
        }
        let v = evaluate_segment_verdict(&samples, 1, Some(300.0), &passing_delta());
        assert!(!v.pass);
        assert!(
            v.reasons.iter().any(|r| r.contains("fd growth")),
            "{:?}",
            v.reasons
        );
        assert!(
            v.reasons.iter().any(|r| r.contains("descendant")),
            "{:?}",
            v.reasons
        );
    }

    #[test]
    fn descendant_rss_judged_on_drained_mean_only() {
        // P4R-2: literal last rows are workload-contaminated
        // (live descendants, huge RSS) and must not enter the
        // statistic; only drained rows count, by mean.
        let mut samples = flat_samples();
        // Trailing workload rows: not drained, enormous RSS.
        for i in 0..5 {
            let mut r = row(200.0 + i as f64 * 10.0, 100.0, 50, 40);
            r.descendant_rss_mib = Some(3000.0);
            r.drained = false;
            samples.push(r);
        }
        // Five drained rows at the segment end, RSS 310..350.
        for i in 0..5 {
            let mut r = row(260.0 + i as f64 * 10.0, 100.0, 50, 1);
            r.descendant_rss_mib = Some(310.0 + i as f64 * 10.0);
            r.drained = true;
            samples.push(r);
        }
        let v = evaluate_segment_verdict(&samples, 1, Some(300.0), &passing_delta());
        assert!(v.pass, "reasons: {:?}", v.reasons);
        assert_eq!(
            v.descendant_rss_n, 25,
            "20 flat drained rows + 5 drain rows"
        );
        let mean = v.descendant_rss_drained_mean_mib.unwrap();
        let expected = (20.0 * 300.0 + (310.0 + 320.0 + 330.0 + 340.0 + 350.0)) / 25.0;
        assert!((mean - expected).abs() < 1e-9, "{mean} vs {expected}");
        assert!((v.descendant_rss_growth_mib.unwrap() - (expected - 300.0)).abs() < 1e-9);
        assert!(v.drained_samples >= 5);
    }

    #[test]
    fn descendant_rss_timeout_records_fewer_drained_and_growth_unverifiable() {
        // Drain never reached baseline + tolerance: no drained
        // rows, RSS growth recorded as unverifiable (a reason),
        // not silently passed on a contaminated final row.
        let mut samples = flat_samples();
        for s in samples.iter_mut() {
            s.drained = false;
        }
        let v = evaluate_segment_verdict(&samples, 1, Some(300.0), &passing_delta());
        assert!(!v.pass);
        assert_eq!(v.drained_samples, 0);
        assert_eq!(v.descendant_rss_n, 0);
        assert_eq!(v.descendant_rss_growth_mib, None);
        assert!(
            v.reasons.iter().any(|r| r.contains("no drained samples")),
            "{:?}",
            v.reasons
        );
    }

    #[test]
    fn verdict_fails_on_short_segment_and_low_workload() {
        let short: Vec<SoakSampleRow> =
            (0..3).map(|i| row(i as f64 * 10.0, 100.0, 50, 1)).collect();
        let mut delta = passing_delta();
        delta.sessions_created = 10;
        delta.recoveries_ok = 0;
        delta.crashes_injected = 0;
        delta.gap_assertions_ok = 0;
        let v = evaluate_segment_verdict(&short, 1, Some(300.0), &delta);
        assert!(!v.pass);
        assert!(
            v.reasons.iter().any(|r| r.contains("insufficient")),
            "{:?}",
            v.reasons
        );
        assert!(
            v.reasons.iter().any(|r| r.contains("minimum workload")),
            "{:?}",
            v.reasons
        );
        assert!(
            v.reasons.iter().any(|r| r.contains("crash-recoveries")),
            "{:?}",
            v.reasons
        );
    }

    #[test]
    fn verdict_fails_when_recovery_incomplete_or_gaps_missing() {
        let mut delta = passing_delta();
        delta.crashes_injected = 6;
        delta.recoveries_ok = 5;
        delta.gap_assertions_ok = 4;
        let v = evaluate_segment_verdict(&flat_samples(), 1, Some(300.0), &delta);
        assert!(!v.pass);
        assert!(
            v.reasons.iter().any(|r| r.contains("not total")),
            "{:?}",
            v.reasons
        );
        assert!(
            v.reasons.iter().any(|r| r.contains("gap assertions")),
            "{:?}",
            v.reasons
        );
    }

    #[test]
    fn segment_state_round_trip_and_delta_merge() {
        let mut state = SegmentState::default();
        let mut delta = passing_delta();
        delta.actions_by_kind.insert("navigate".to_string(), 1200);
        state.add_delta(0, &delta, 14400.0, 1440);
        let mut delta2 = passing_delta();
        delta2.actions_by_kind.insert("navigate".to_string(), 300);
        delta2.actions_by_kind.insert("fill".to_string(), 600);
        state.add_delta(1, &delta2, 14400.0, 1440);
        // Re-adding segment 1 must not double-count segment index entry
        // (counters still merge by design; index list stays unique).
        state.add_delta(1, &delta2, 0.0, 0);
        assert_eq!(state.segments_completed, vec![0, 1]);
        assert_eq!(state.actions_by_kind["navigate"], 1800);

        let dir = std::env::temp_dir().join(format!(
            "nyx-session-soak-state-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        state.save(&path).unwrap();
        let loaded = SegmentState::load(&path).unwrap();
        assert_eq!(loaded.segments_completed, vec![0, 1]);
        assert_eq!(loaded.sessions_created, state.sessions_created);
        assert_eq!(loaded.actions_by_kind, state.actions_by_kind);
        assert!((loaded.total_workload_secs - 28800.0).abs() < 1e-9);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn carry_prior_samples_appends_lines() {
        let dir = std::env::temp_dir().join(format!(
            "nyx-session-soak-carry-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let prior_state = dir.join("state.json");
        std::fs::write(&prior_state, "{}").unwrap();
        std::fs::write(dir.join("samples.jsonl"), "{\"a\":1}\n{\"b\":2}\n").unwrap();
        let out_samples = dir.join("seg2").join("samples.jsonl");
        std::fs::create_dir_all(out_samples.parent().unwrap()).unwrap();
        let carried = carry_prior_samples(&prior_state, &out_samples).unwrap();
        assert_eq!(carried, 2);
        let text = std::fs::read_to_string(&out_samples).unwrap();
        assert_eq!(text.lines().count(), 2);
        // Missing prior samples file carries zero and does not error.
        let dir2 = dir.join("empty");
        std::fs::create_dir_all(&dir2).unwrap();
        assert_eq!(
            carry_prior_samples(&dir2.join("state.json"), &out_samples).unwrap(),
            0
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
