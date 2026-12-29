//! Phase 3 Batch 3: the frozen 60-target deterministic extraction
//! suite (exit criterion 1 machinery, `f1-definition-v1`).
//!
//! Definition (frozen 27 December 2026, before the first scoring
//! run — see `docs/phase3/PHASE3.md` Batch 3 status):
//! - Per target, a field is a true positive when it is present in
//!   both the gold record and the produced record with exactly
//!   equal value (post-coercion JSON equality).
//! - Headline precision/recall/F1 are **micro over fields** across
//!   all 60 targets (sum TP/FP/FN, then `F1 = 2PR/(P+R)`);
//!   per-class figures are micro within class; macro F1 (mean of
//!   per-target F1) is a secondary diagnostic only.
//! - FP = produced fields that are not TP (wrong value or absent
//!   from gold). **Invented fields** — produced keys with no gold
//!   counterpart — are counted separately and gated at zero.
//! - Produced records come from `strategy=auto` (the deterministic
//!   ladder) with the per-class recipe learned from the disjoint
//!   frozen training set pinned (`recipe_hash` in provenance and
//!   in the run's determinism inputs).
//! - Determinism proof: the whole suite is scored twice in one
//!   run; produced records (canonical JSON) and the recipe-hash
//!   set must be identical across runs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use nyx_extract::{extract_record_with_recipe, learn_recipe, snapshot_id_for_html, LearnInput};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Frozen scoring definition version stamped into every report.
pub const F1_DEFINITION: &str = "f1-definition-v1";
/// Exit-criterion-1 F1 threshold (roadmap Phase 3 criterion 1).
pub const F1_THRESHOLD: f64 = 0.95;
/// Expected frozen suite size.
pub const EXPECTED_TARGETS: usize = 60;

#[derive(Debug, Deserialize)]
struct Manifest {
    suite_id: String,
    #[allow(dead_code)]
    f1_definition: String,
    targets: Vec<ManifestTarget>,
    #[serde(default)]
    training: Vec<ManifestTarget>,
}

#[derive(Debug, Deserialize)]
struct ManifestTarget {
    id: String,
    #[serde(rename = "class")]
    class: String,
    path: String,
    #[serde(default)]
    gold: String,
    #[serde(default)]
    sha256: String,
    schema: serde_json::Value,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct FieldScore {
    /// Produced+gold fields with equal values.
    pub tp: usize,
    /// Produced fields that are not TP (wrong value or invented).
    pub fp: usize,
    /// Gold fields that are not TP (missing or wrong value).
    pub fn_: usize,
    pub precision: f64,
    pub recall: f64,
    pub f1: f64,
}

impl FieldScore {
    fn finish(&mut self) {
        let precision = if self.tp + self.fp == 0 {
            1.0
        } else {
            self.tp as f64 / (self.tp + self.fp) as f64
        };
        let recall = if self.tp + self.fn_ == 0 {
            1.0
        } else {
            self.tp as f64 / (self.tp + self.fn_) as f64
        };
        self.precision = precision;
        self.recall = recall;
        self.f1 = if precision + recall == 0.0 {
            0.0
        } else {
            2.0 * precision * recall / (precision + recall)
        };
    }

    fn add(&mut self, other: &FieldScore) {
        self.tp += other.tp;
        self.fp += other.fp;
        self.fn_ += other.fn_;
    }
}

/// Full suite score report (serialised to `scores.json` artefacts).
#[derive(Debug, Serialize)]
pub struct F1SuiteReport {
    pub suite_id: String,
    pub f1_definition: String,
    pub targets: usize,
    /// Headline micro-over-fields score.
    pub micro: FieldScore,
    /// Secondary diagnostic: mean per-target F1.
    pub macro_f1: f64,
    /// Per-class micro scores (sorted by class name).
    pub per_class: BTreeMap<String, FieldScore>,
    /// Produced keys with no gold counterpart (gate: zero).
    pub invented_fields: usize,
    /// Per-target invented field names (empty when the gate passes).
    pub invented_by_target: BTreeMap<String, Vec<String>>,
    /// Recipe hashes pinned during scoring (sorted, unique).
    pub recipe_hashes: Vec<String>,
    /// Double-run byte-identical outputs + recipe-hash set.
    pub determinism: bool,
    /// The frozen threshold the headline must meet.
    pub threshold: f64,
}

fn sha256_id(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::from("sha256:");
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Score the frozen suite rooted at `suite_root` (the directory
/// holding `targets.json`). Errors are fatal strings: a suite
/// whose bytes drifted from the manifest, or a train/eval overlap,
/// must never produce a score.
pub fn score_suite(suite_root: &Path) -> Result<F1SuiteReport, String> {
    let manifest_path = suite_root.join("targets.json");
    let manifest_text = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("cannot read {}: {e}", manifest_path.display()))?;
    let declared_definition = serde_json::from_str::<serde_json::Value>(&manifest_text)
        .ok()
        .and_then(|v| {
            v.get("f1_definition")
                .and_then(|d| d.as_str())
                .map(str::to_string)
        });
    if declared_definition.as_deref() != Some(F1_DEFINITION) {
        return Err(format!(
            "suite manifest must declare the frozen {F1_DEFINITION} definition (found {declared_definition:?})"
        ));
    }
    let manifest: Manifest = serde_json::from_str(&manifest_text)
        .map_err(|e| format!("suite manifest does not parse: {e}"))?;
    if manifest.targets.len() != EXPECTED_TARGETS {
        return Err(format!(
            "frozen suite must contain exactly {EXPECTED_TARGETS} targets, manifest has {}",
            manifest.targets.len()
        ));
    }
    // Leakage guard: training and eval sets are disjoint by id and path.
    let target_ids: BTreeSet<&str> = manifest.targets.iter().map(|t| t.id.as_str()).collect();
    let target_paths: BTreeSet<&str> = manifest.targets.iter().map(|t| t.path.as_str()).collect();
    for train in &manifest.training {
        if target_ids.contains(train.id.as_str()) || target_paths.contains(train.path.as_str()) {
            return Err(format!(
                "leakage: training entry {} overlaps the eval suite",
                train.id
            ));
        }
    }

    // Learn one pinned recipe per class from the frozen training set.
    let mut training_by_class: BTreeMap<String, Vec<LearnInput>> = BTreeMap::new();
    let mut schema_by_class: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for train in &manifest.training {
        let bytes = std::fs::read(suite_root.join(&train.path))
            .map_err(|e| format!("cannot read training page {}: {e}", train.path))?;
        if !train.sha256.is_empty() && sha256_id(&bytes) != train.sha256 {
            return Err(format!(
                "training page {} sha256 drifted from manifest",
                train.id
            ));
        }
        let html = String::from_utf8_lossy(&bytes).into_owned();
        let snapshot_id = snapshot_id_for_html(&html);
        training_by_class
            .entry(train.class.clone())
            .or_default()
            .push(LearnInput { snapshot_id, html });
        schema_by_class
            .entry(train.class.clone())
            .or_insert_with(|| train.schema.clone());
    }
    let mut recipe_by_class: BTreeMap<String, nyx_extract::Recipe> = BTreeMap::new();
    for (class, inputs) in &training_by_class {
        let schema = &schema_by_class[class];
        let recipe = learn_recipe(inputs, schema)
            .map_err(|e| format!("learning for class '{class}' failed: {e}"))?;
        recipe_by_class.insert(class.clone(), recipe);
    }
    let recipe_hashes: Vec<String> = recipe_by_class
        .values()
        .map(|r| r.recipe_hash.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    let run_once = |manifest: &Manifest| -> Result<BTreeMap<String, serde_json::Value>, String> {
        let mut produced_by_target: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        for target in &manifest.targets {
            let bytes = std::fs::read(suite_root.join(&target.path))
                .map_err(|e| format!("cannot read target page {}: {e}", target.path))?;
            if sha256_id(&bytes) != target.sha256 {
                return Err(format!(
                    "target {} sha256 drifted from frozen manifest",
                    target.id
                ));
            }
            let html = String::from_utf8_lossy(&bytes).into_owned();
            let recipe = recipe_by_class.get(&target.class);
            let outcome = extract_record_with_recipe(&html, None, &target.schema, "auto", recipe);
            let data = outcome
                .records
                .first()
                .map(|r| r.data.clone())
                .unwrap_or_else(|| serde_json::json!({}));
            produced_by_target.insert(target.id.clone(), data);
        }
        Ok(produced_by_target)
    };

    let produced_first = run_once(&manifest)?;
    let produced_second = run_once(&manifest)?;
    let determinism = recipe_hashes
        == recipe_by_class
            .values()
            .map(|r| r.recipe_hash.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
        && produced_first == produced_second
        && serde_json::to_string(&produced_first).unwrap_or_default()
            == serde_json::to_string(&produced_second).unwrap_or_default();

    let mut micro = FieldScore::default();
    let mut per_class: BTreeMap<String, FieldScore> = BTreeMap::new();
    let mut invented_fields = 0usize;
    let mut invented_by_target: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut per_target_f1_sum = 0.0f64;

    for target in &manifest.targets {
        let gold_text = std::fs::read_to_string(suite_root.join(&target.gold))
            .map_err(|e| format!("cannot read gold for {}: {e}", target.id))?;
        let gold_doc: serde_json::Value = serde_json::from_str(&gold_text)
            .map_err(|e| format!("gold for {} does not parse: {e}", target.id))?;
        let gold = gold_doc
            .get("fields")
            .and_then(|f| f.as_object())
            .ok_or_else(|| format!("gold for {} has no fields object", target.id))?
            .clone();
        let produced = produced_first
            .get(&target.id)
            .and_then(|d| d.as_object())
            .cloned()
            .unwrap_or_default();

        let mut score = FieldScore::default();
        let mut invented: Vec<String> = Vec::new();
        for (key, gold_value) in &gold {
            match produced.get(key) {
                Some(value) if value == gold_value => score.tp += 1,
                _ => score.fn_ += 1,
            }
        }
        for (key, value) in &produced {
            match gold.get(key) {
                Some(gold_value) if gold_value == value => {}
                Some(_) => score.fp += 1,
                None => {
                    score.fp += 1;
                    invented.push(key.clone());
                }
            }
        }
        invented.sort();
        invented_fields += invented.len();
        if !invented.is_empty() {
            invented_by_target.insert(target.id.clone(), invented);
        }
        score.finish();
        per_target_f1_sum += score.f1;
        per_class
            .entry(target.class.clone())
            .or_default()
            .add(&score);
        micro.add(&score);
    }
    micro.finish();
    for class_score in per_class.values_mut() {
        class_score.finish();
    }
    let macro_f1 = per_target_f1_sum / manifest.targets.len().max(1) as f64;

    Ok(F1SuiteReport {
        suite_id: manifest.suite_id.clone(),
        f1_definition: F1_DEFINITION.to_string(),
        targets: manifest.targets.len(),
        micro,
        macro_f1,
        per_class,
        invented_fields,
        invented_by_target,
        recipe_hashes,
        determinism,
        threshold: F1_THRESHOLD,
    })
}

/// CLI entry: score the suite, write `scores.json` +
/// `methodology.md` artefacts, print the headline line.
/// Exit-code contract: 0 = gate passes (invented = 0, micro
/// F1 >= threshold, deterministic); 1 = gate fails (the score is
/// still written and printed honestly); 3 = invalid run.
pub fn run_f1_suite(suite_root: &Path, out: &Path) -> Result<i32, String> {
    let report = score_suite(suite_root)?;
    std::fs::create_dir_all(out)
        .map_err(|e| format!("cannot create output dir {}: {e}", out.display()))?;
    let scores = serde_json::to_string_pretty(&report)
        .map_err(|e| format!("scores serialisation failed: {e}"))?;
    std::fs::write(out.join("scores.json"), format!("{scores}\n"))
        .map_err(|e| format!("cannot write scores.json: {e}"))?;
    let mut methodology = format!(
        "# F1 suite scoring — {} ({})\n\n",
        report.suite_id, report.f1_definition
    );
    methodology.push_str(&format!(
        "- targets: {}\n- micro precision/recall/F1: {:.6} / {:.6} / {:.6} (threshold {})\n",
        report.targets,
        report.micro.precision,
        report.micro.recall,
        report.micro.f1,
        report.threshold
    ));
    methodology.push_str(&format!(
        "- macro F1 (diagnostic): {:.6}\n",
        report.macro_f1
    ));
    methodology.push_str(&format!(
        "- invented fields: {} (gate: zero)\n- determinism (double run identical): {}\n",
        report.invented_fields,
        if report.determinism { "yes" } else { "NO" }
    ));
    methodology.push_str("- per-class micro F1:\n");
    for (class, score) in &report.per_class {
        methodology.push_str(&format!(
            "  - {class}: F1 {:.6} (tp {}, fp {}, fn {})\n",
            score.f1, score.tp, score.fp, score.fn_
        ));
    }
    methodology.push_str("- learned recipe hashes:\n");
    for hash in &report.recipe_hashes {
        methodology.push_str(&format!("  - {hash}\n"));
    }
    std::fs::write(out.join("methodology.md"), methodology)
        .map_err(|e| format!("cannot write methodology.md: {e}"))?;
    println!(
        "f1-suite: micro F1={:.6} precision={:.6} recall={:.6} invented={} determinism={}",
        report.micro.f1,
        report.micro.precision,
        report.micro.recall,
        report.invented_fields,
        report.determinism
    );
    let passes =
        report.invented_fields == 0 && report.determinism && report.micro.f1 >= report.threshold;
    Ok(if passes { 0 } else { 1 })
}

/// Repo-root-relative default suite location for the CLI.
pub fn default_suite_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("bench/corpora/f1-suite")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exit-criterion-1 gate on the frozen definition (runs in
    /// the normal workspace test job): 60 targets, zero invented
    /// fields, micro F1 ≥ 0.95, byte-identical double run.
    #[test]
    fn frozen_suite_scores_above_threshold_with_zero_invented() {
        let report = score_suite(&default_suite_root()).expect("score frozen suite");
        assert_eq!(report.targets, EXPECTED_TARGETS);
        assert_eq!(
            report.invented_fields, 0,
            "invented fields must be zero: {:?}",
            report.invented_by_target
        );
        assert!(report.determinism, "double-run outputs must be identical");
        assert!(
            report.micro.f1 >= F1_THRESHOLD,
            "micro F1 {} below frozen threshold {} (per-class: {:?})",
            report.micro.f1,
            F1_THRESHOLD,
            report
                .per_class
                .iter()
                .map(|(c, s)| (c.clone(), s.f1))
                .collect::<Vec<_>>()
        );
    }
}
