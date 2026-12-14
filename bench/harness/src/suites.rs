//! Suite implementations: `fidelity` (embedded replay, the blocking
//! deterministic gate) and `scrape-smoke` (CLI subprocess taxonomy
//! smoke). Throughput/crawl/soak/competitor arrive in later slices
//! (bench-v0-plan §4.4) and are deliberately absent — an honest
//! partial nightly beats a green one that silently skips criteria.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde::Deserialize;

use crate::manifest::{load_ledger, sha256_hex, validate};
use crate::results::{run_id, taxonomy_counts, write_run, Gate, PageResult, RunRecord};
use crate::score::{score_page, SCORER_VERSION};
use crate::taxonomy::Taxonomy;
use crate::unix_now;

/// Fixed synthetic base for replay extraction (bench-v0-plan §1.3):
/// deterministic link absolutisation with no server in the loop.
const REPLAY_BASE: &str = "https://fixture.nyx.test/";

/// Committed regression baselines (`bench/corpora/baselines.json`).
#[derive(Debug, Clone, Deserialize)]
pub struct Baselines {
    /// Overall scored mean; `None` = report-only (no gate yet).
    #[serde(default)]
    pub overall_mean: Option<f64>,
    /// Per-class scored means (compared per class, QA P1).
    #[serde(default)]
    pub per_class: BTreeMap<String, f64>,
    /// Held-out subset mean (compared with the same bands).
    #[serde(default)]
    pub held_out_mean: Option<f64>,
}

pub(crate) fn git_sha() -> String {
    std::env::var("NYX_GIT_SHA").unwrap_or_else(|_| "unknown".to_string())
}

fn mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        None
    } else {
        Some(values.iter().sum::<f64>() / values.len() as f64)
    }
}

/// Load manifest + ledger and validate the corpus on disk.
/// `Err` means the run is invalid (exit 3), never an engine verdict.
pub(crate) fn load_validated(
    manifest_path: &Path,
    ledger_path: Option<&Path>,
) -> Result<(crate::manifest::Manifest, PathBuf, String), String> {
    let corpora_dir = manifest_path
        .parent()
        .ok_or_else(|| format!("manifest path {} has no parent", manifest_path.display()))?
        .to_path_buf();
    let manifest_bytes = std::fs::read(manifest_path).map_err(|e| format!("read manifest: {e}"))?;
    let manifest_sha = sha256_hex(&manifest_bytes);
    let manifest: crate::manifest::Manifest =
        serde_json::from_slice(&manifest_bytes).map_err(|e| format!("parse manifest: {e}"))?;
    let ledger_path = ledger_path
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| corpora_dir.join("rights-ledger.json"));
    let ledger = load_ledger(&ledger_path)?;
    if let Err(errors) = validate(&corpora_dir, &manifest, &ledger) {
        return Err(format!(
            "corpus validation failed:\n{}",
            errors
                .iter()
                .map(|e| format!("- {e}"))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    Ok((manifest, corpora_dir, manifest_sha))
}

/// Fidelity replay suite. Returns the process exit code (0 pass /
/// 1 blocking gate failed); `Err` is an invalid run (exit 3 upstream).
pub fn run_fidelity(
    manifest_path: &Path,
    ledger_path: Option<&Path>,
    baselines_path: Option<&Path>,
    out_dir: &Path,
    exclude_held_out: bool,
) -> Result<i32, String> {
    let started = unix_now();
    let suite_started = Instant::now();
    let (manifest, corpora_dir, manifest_sha) = load_validated(manifest_path, ledger_path)?;

    let baselines: Option<Baselines> = match baselines_path {
        Some(path) => {
            let bytes = std::fs::read(path).map_err(|e| format!("read baselines: {e}"))?;
            Some(serde_json::from_slice(&bytes).map_err(|e| format!("parse baselines: {e}"))?)
        }
        None => None,
    };

    let mut pages: Vec<PageResult> = Vec::new();
    let mut scored_values: Vec<f64> = Vec::new();
    let mut per_class: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut held_out_values: Vec<f64> = Vec::new();
    let mut tuning_values: Vec<f64> = Vec::new();

    for page in &manifest.pages {
        let page_started = Instant::now();
        match page.expected.as_str() {
            "scored" => {
                if exclude_held_out && page.held_out {
                    pages.push(PageResult {
                        taxonomy: "held_out_excluded".to_string(),
                        ..PageResult::new(
                            &page.id,
                            &page.class,
                            Taxonomy::Ok,
                            page_started.elapsed().as_millis() as u64,
                        )
                    });
                    continue;
                }
                let page_path = corpora_dir.join("fixture-site").join(&page.path);
                let bytes = std::fs::read(&page_path)
                    .map_err(|e| format!("read {}: {e}", page_path.display()))?;
                let html = String::from_utf8_lossy(&bytes);
                let extraction = nyx_extract::extract(
                    &html,
                    Some(REPLAY_BASE),
                    &nyx_extract::ExtractOptions::default(),
                );
                let golden = match &page.golden {
                    Some(g) => {
                        let golden_path = corpora_dir.join(g);
                        std::fs::read_to_string(&golden_path)
                            .map_err(|e| format!("read golden {}: {e}", golden_path.display()))?
                    }
                    None => String::new(),
                };
                let score = score_page(
                    &golden,
                    &extraction.markdown,
                    &page.boilerplate_markers,
                    None,
                );
                let taxonomy = if extraction.markdown.trim().is_empty() && !golden.trim().is_empty()
                {
                    Taxonomy::ParseFailure
                } else if score.composite < 0.90 {
                    Taxonomy::ScoreBelowThreshold
                } else {
                    Taxonomy::Ok
                };
                scored_values.push(score.composite);
                per_class
                    .entry(page.class.clone())
                    .or_default()
                    .push(score.composite);
                if page.held_out {
                    held_out_values.push(score.composite);
                } else {
                    tuning_values.push(score.composite);
                }
                pages.push(PageResult::scored(
                    &page.id,
                    &page.class,
                    taxonomy,
                    score,
                    page_started.elapsed().as_millis() as u64,
                ));
            }
            "render_required" => {
                pages.push(PageResult::new(
                    &page.id,
                    &page.class,
                    Taxonomy::RenderRequired,
                    page_started.elapsed().as_millis() as u64,
                ));
            }
            other => {
                // Expected-outcome rows outside the replay set are
                // classified, never scored (bench-v0-plan §4.3).
                let taxonomy = match other {
                    "target_block" => Taxonomy::TargetBlock,
                    "robots_block" => Taxonomy::RobotsBlock,
                    "ssrf_blocked" => Taxonomy::SsrfBlocked,
                    _ => Taxonomy::HarnessError,
                };
                pages.push(PageResult::new(
                    &page.id,
                    &page.class,
                    taxonomy,
                    page_started.elapsed().as_millis() as u64,
                ));
            }
        }
    }

    let overall = mean(&scored_values);
    let per_class_mean: BTreeMap<String, f64> = per_class
        .iter()
        .filter_map(|(class, values)| mean(values).map(|m| (class.clone(), m)))
        .collect();
    let pct_ge_090 = if scored_values.is_empty() {
        0.0
    } else {
        scored_values.iter().filter(|v| **v >= 0.90).count() as f64 / scored_values.len() as f64
    };

    let (mut gates, failed) = regression_gates(
        baselines.as_ref(),
        overall,
        &per_class_mean,
        mean(&held_out_values),
    );
    // Boilerplate-leakage gate row (QA P1 / plan §3.2): warning-tier,
    // per-class leakage is listed in methodology via per-page rows.
    let (pages_with_leakage, max_leakage) = leakage_summary(&pages);
    gates.push(Gate {
        criterion: "boilerplate-leakage".to_string(),
        suite: "fidelity-replay".to_string(),
        threshold: "0 scored pages with leakage > 0".to_string(),
        observed: format!("{pages_with_leakage} pages leaked, max {max_leakage:.4}"),
        tier: "warning".to_string(),
        verdict: if pages_with_leakage > 0 {
            "warn"
        } else {
            "pass"
        }
        .to_string(),
    });
    let record = RunRecord {
        schema: "nyxbench-result-v1",
        run_id: run_id("fidelity-replay", started),
        suite: "fidelity-replay".to_string(),
        started_at: started,
        duration_secs: suite_started.elapsed().as_secs_f64(),
        git_sha: git_sha(),
        scorer: SCORER_VERSION,
        host: crate::results::host_info(),
        corpus_manifest_sha256: Some(manifest_sha),
        aggregates: serde_json::json!({
            "pages_scored": scored_values.len(),
            "overall_mean": overall,
            "per_class_mean": per_class_mean,
            "held_out_mean": mean(&held_out_values),
            "tuning_mean": mean(&tuning_values),
            "pct_at_or_above_0_90": pct_ge_090,
            "pages_with_leakage": pages_with_leakage,
            "max_boilerplate_leakage": max_leakage,
        }),
        failure_taxonomy: taxonomy_counts(&pages),
        gates,
        fairness_notes: vec![
            "Replay reads committed bytes from disk (no server in the loop); goldens are intent-authored references, never engine snapshots.".to_string(),
            "Synthetic/hand-authored corpus only: no external-validity claim to the public web.".to_string(),
            "Render-required pages are classified, not scored, until the render adapter lands.".to_string(),
        ],
        limitations: vec![
            "Scorer v1: NFC normalisation deferred (ASCII corpus by construction).".to_string(),
            "Held-out split guards only against accidental hard-coding in this in-repo corpus (Phase 3 concern, bench-v0-plan §2.2).".to_string(),
        ],
    };
    write_run(out_dir, &record, &pages)?;
    Ok(if failed { 1 } else { 0 })
}

/// (scored pages with leakage > 0, max leakage) over page results.
fn leakage_summary(pages: &[PageResult]) -> (usize, f64) {
    let mut count = 0usize;
    let mut max = 0.0f64;
    for page in pages {
        if let Some(score) = &page.score {
            if score.boilerplate_leakage > 0.0 {
                count += 1;
                max = max.max(score.boilerplate_leakage);
            }
        }
    }
    (count, max)
}

/// One banded comparison row: drop ≤ 0 passes, drop ≤ `warn_drop`
/// warns, drop ≤ `block_drop` warns (sign-off band), beyond blocks
/// (plan §3.1: >0.02 warn, >0.05 block for overall/held-out).
/// Returns the gate row and whether it blocks.
fn band_gate(
    criterion: &str,
    baseline: f64,
    now: Option<f64>,
    warn_drop: f64,
    block_drop: f64,
    blocking_tier: bool,
) -> (Gate, bool) {
    let observed = now
        .map(|v| format!("{v:.4}"))
        .unwrap_or_else(|| "no current value".to_string());
    let threshold = format!(
        "drop <= {warn_drop:.2} pass, <= {block_drop:.2} warn, > {block_drop:.2} block (baseline {baseline:.4})"
    );
    match now {
        None => (
            Gate {
                criterion: criterion.to_string(),
                suite: "fidelity-replay".to_string(),
                threshold,
                observed,
                tier: "warning".to_string(),
                verdict: "warn".to_string(),
            },
            false,
        ),
        Some(value) => {
            let drop = baseline - value;
            let (verdict, tier, blocks) = if drop <= warn_drop {
                (
                    "pass",
                    if blocking_tier { "blocking" } else { "warning" },
                    false,
                )
            } else if drop <= block_drop {
                ("warn", "warning", false)
            } else {
                ("fail", "blocking", true)
            };
            (
                Gate {
                    criterion: criterion.to_string(),
                    suite: "fidelity-replay".to_string(),
                    threshold,
                    observed,
                    tier: tier.to_string(),
                    verdict: verdict.to_string(),
                },
                blocks,
            )
        }
    }
}

/// Regression gates vs committed baselines (QA P1 bands): overall and
/// held-out means banded at 0.02/0.05 (blocking tier), per-class means
/// banded at warn-on-any-drop / block > 0.10 (warning tier unless
/// blocking). No baseline at all → single report-only warn row.
/// Returns (rows, any_blocking_failed).
fn regression_gates(
    baselines: Option<&Baselines>,
    overall: Option<f64>,
    per_class_mean: &BTreeMap<String, f64>,
    held_out_mean: Option<f64>,
) -> (Vec<Gate>, bool) {
    let mut gates = Vec::new();
    let mut blocked = false;
    let Some(baselines) = baselines else {
        gates.push(Gate {
            criterion: "regression".to_string(),
            suite: "fidelity-replay".to_string(),
            threshold: "report-only (no committed baseline yet)".to_string(),
            observed: overall
                .map(|v| format!("{v:.4}"))
                .unwrap_or_else(|| "no scored pages".to_string()),
            tier: "warning".to_string(),
            verdict: "warn".to_string(),
        });
        return (gates, blocked);
    };
    if let Some(baseline) = baselines.overall_mean {
        // Plan §3.1 bands: any drop warns (sign-off beyond 0.02),
        // drop > 0.05 blocks.
        let (gate, blocks) = band_gate("regression", baseline, overall, 0.0, 0.05, true);
        blocked |= blocks;
        gates.push(gate);
    }
    if let Some(baseline) = baselines.held_out_mean {
        let (gate, blocks) = band_gate(
            "regression-held-out",
            baseline,
            held_out_mean,
            0.0,
            0.05,
            true,
        );
        blocked |= blocks;
        gates.push(gate);
    }
    for (class, baseline) in &baselines.per_class {
        let now = per_class_mean.get(class).copied();
        let (gate, blocks) = band_gate(
            &format!("regression-class:{class}"),
            *baseline,
            now,
            0.0,
            0.10,
            false,
        );
        blocked |= blocks;
        gates.push(gate);
    }
    if gates.is_empty() {
        gates.push(Gate {
            criterion: "regression".to_string(),
            suite: "fidelity-replay".to_string(),
            threshold: "report-only (baseline file has no means yet)".to_string(),
            observed: overall
                .map(|v| format!("{v:.4}"))
                .unwrap_or_else(|| "no scored pages".to_string()),
            tier: "warning".to_string(),
            verdict: "warn".to_string(),
        });
    }
    (gates, blocked)
}

/// CLI scrape-smoke suite: drives the real `nyx scrape --json`
/// subprocess per scored page against a running fixture server and
/// asserts taxonomy outcomes (never a throughput number, §1.3).
pub fn run_scrape_smoke(
    base: &str,
    manifest_path: &Path,
    ledger_path: Option<&Path>,
    binary: &Path,
    out_dir: &Path,
) -> Result<i32, String> {
    let started = unix_now();
    let suite_started = Instant::now();
    let (manifest, _corpora_dir, manifest_sha) = load_validated(manifest_path, ledger_path)?;
    let base = base.trim_end_matches('/');
    let mut pages: Vec<PageResult> = Vec::new();
    let mut ok_count = 0usize;
    let targets: Vec<&crate::manifest::ManifestPage> = manifest
        .pages
        .iter()
        .filter(|p| p.expected == "scored")
        .take(20)
        .collect();
    for page in &targets {
        let page_started = Instant::now();
        let url = format!("{base}/{}", page.path.trim_start_matches('/'));
        let output = Command::new(binary)
            .args([
                "scrape",
                &url,
                "--json",
                "--allow-private-host",
                "127.0.0.1",
                "--allow-private-reason",
                "NyxBench loopback fixture smoke",
            ])
            .output();
        let (taxonomy, ok) = match output {
            Ok(out) => classify_smoke_output(&out),
            Err(_) => (Taxonomy::HarnessError, false),
        };
        if ok {
            ok_count += 1;
        }
        pages.push(PageResult::new(
            &page.id,
            &page.class,
            taxonomy,
            page_started.elapsed().as_millis() as u64,
        ));
    }
    let all_ok = ok_count == targets.len() && !targets.is_empty();
    let record = RunRecord {
        schema: "nyxbench-result-v1",
        run_id: run_id("scrape-smoke", started),
        suite: "scrape-smoke".to_string(),
        started_at: started,
        duration_secs: suite_started.elapsed().as_secs_f64(),
        git_sha: git_sha(),
        scorer: SCORER_VERSION,
        host: crate::results::host_info(),
        corpus_manifest_sha256: Some(manifest_sha),
        aggregates: serde_json::json!({
            "pages_attempted": targets.len(),
            "pages_ok": ok_count,
        }),
        failure_taxonomy: taxonomy_counts(&pages),
        gates: vec![Gate {
            criterion: "scrape-smoke".to_string(),
            suite: "scrape-smoke".to_string(),
            threshold: "every smoke page scrapes with status 200 and non-empty markdown".to_string(),
            observed: format!("{ok_count}/{} ok", targets.len()),
            tier: "blocking".to_string(),
            verdict: if all_ok { "pass" } else { "fail" }.to_string(),
        }],
        fairness_notes: vec![
            "CLI subprocess per page (real user path incl. SSRF grants + robots); spawn overhead included — smoke only, never a throughput number.".to_string(),
        ],
        limitations: vec![
            "Smoke asserts outcomes/taxonomy only; fidelity scoring is the replay suite's job.".to_string(),
        ],
    };
    write_run(out_dir, &record, &pages)?;
    Ok(if all_ok { 0 } else { 1 })
}

fn classify_smoke_output(out: &std::process::Output) -> (Taxonomy, bool) {
    if out.status.success() {
        let stdout = String::from_utf8_lossy(&out.stdout);
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&stdout) {
            let status_ok = value.get("status").and_then(|v| v.as_u64()) == Some(200);
            let markdown_ok = value
                .get("markdown")
                .and_then(|v| v.as_str())
                .is_some_and(|md| !md.trim().is_empty());
            if status_ok && markdown_ok {
                return (Taxonomy::Ok, true);
            }
            if status_ok {
                return (Taxonomy::ParseFailure, false);
            }
            return (Taxonomy::HttpError, false);
        }
        return (Taxonomy::HarnessError, false);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    // CLI prints failures as `nyx: scrape failed [<code>]: ...`.
    if let Some(start) = stderr.find("scrape failed [") {
        let rest = &stderr[start + "scrape failed [".len()..];
        if let Some(end) = rest.find(']') {
            return (Taxonomy::from_scrape_code(&rest[..end]), false);
        }
    }
    (Taxonomy::HttpError, false)
}
