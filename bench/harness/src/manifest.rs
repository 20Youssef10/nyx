//! Corpus manifest + rights-ledger loading and validation
//! (bench-v0-plan §2.2/§2.4). Validation failures are `harness_error`
//! (invalid run), never engine verdicts: a sha mismatch means the
//! corpus on disk is not the corpus that was scored.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

/// `bench/corpora/manifest.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    /// Corpus name (`nyxbench-fixture-v0-slice1` for the first slice).
    #[serde(default)]
    pub corpus: Option<String>,
    /// Scorer version this corpus was authored against.
    #[serde(default)]
    pub scorer: Option<String>,
    /// Registered pages.
    pub pages: Vec<ManifestPage>,
}

/// One manifest page row.
#[derive(Debug, Clone, Deserialize)]
pub struct ManifestPage {
    /// Stable page id (also the golden file stem convention).
    pub id: String,
    /// Corpus class (static-article, docs, listing-template, …).
    #[serde(rename = "class")]
    pub class: String,
    /// Path under `fixture-site/`.
    pub path: String,
    /// Golden markdown path under the corpora dir; `None` for
    /// expected-outcome (non-scored) pages.
    #[serde(default)]
    pub golden: Option<String>,
    /// sha256 hex of the served page bytes.
    pub sha256: String,
    /// `scored|render_required|target_block|robots_block|ssrf_blocked`.
    pub expected: String,
    /// Render expectation (mirrors `expected == "render_required"`).
    #[serde(default)]
    pub render_required: bool,
    /// Held-out split flag (separate aggregate; §2.2).
    #[serde(default)]
    pub held_out: bool,
    /// Boilerplate marker strings that must not leak into output.
    #[serde(default)]
    pub boilerplate_markers: Vec<String>,
    /// Rights-ledger entry id covering this page.
    pub rights_ledger_id: String,
}

/// `bench/corpora/rights-ledger.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct LedgerFile {
    /// Ledger entries, one per committed artefact.
    pub entries: Vec<LedgerEntry>,
}

/// One rights-ledger entry. All §2.4 fields are required keys in the
/// JSON (serde rejects a missing key at load); `captured_at` may be
/// JSON `null` for authored/synthetic artefacts but the key must be
/// present. Non-blank values are validated in [`validate`].
#[derive(Debug, Clone, Deserialize)]
pub struct LedgerEntry {
    /// Entry id referenced by manifest pages.
    pub id: String,
    /// Artefact path (`bench/corpora/…` or corpora-relative).
    pub artefact: String,
    /// `hand-authored|synthetic-generated|…`.
    pub source_type: String,
    /// Origin description.
    pub origin: String,
    /// Licence (never inferred from robots status).
    pub licence: String,
    /// Permission basis.
    pub permission_basis: String,
    /// Capture date, or `null` for authored/generated artefacts.
    pub captured_at: Option<serde_json::Value>,
    /// Robots status recorded at capture.
    pub robots_status_at_capture: String,
    /// `allowed|hash-only|internal-only`.
    pub redistribution: String,
    /// sha256 hex of artefact bytes, when bytes are committed.
    #[serde(default)]
    pub sha256: Option<String>,
    /// Takedown path.
    pub takedown: String,
}

/// sha256 hex of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

/// Resolve a ledger artefact path to a filesystem path under the
/// corpora dir (accepts both `bench/corpora/…` and corpora-relative).
fn resolve_artefact(corpora_dir: &Path, artefact: &str) -> PathBuf {
    let rel = artefact.strip_prefix("bench/corpora/").unwrap_or(artefact);
    corpora_dir.join(rel)
}

/// Load `manifest.json` from `path`.
pub fn load_manifest(path: &Path) -> Result<Manifest, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("parse {}: {e}", path.display()))
}

/// Load `rights-ledger.json` from `path`.
pub fn load_ledger(path: &Path) -> Result<LedgerFile, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("parse {}: {e}", path.display()))
}

/// Load and validate manifest + ledger against the corpora on disk.
/// Returns every problem found (never panics on bad input).
pub fn validate(
    corpora_dir: &Path,
    manifest: &Manifest,
    ledger: &LedgerFile,
) -> Result<(), Vec<String>> {
    let mut errors: Vec<String> = Vec::new();
    // Required-field presence (testing §3.1.4): licence, permission
    // basis, origin, robots status and takedown must be non-blank on
    // every entry — a missing key already fails deserialisation, an
    // empty value fails here.
    for entry in &ledger.entries {
        for (field, value) in [
            ("source_type", &entry.source_type),
            ("origin", &entry.origin),
            ("licence", &entry.licence),
            ("permission_basis", &entry.permission_basis),
            ("robots_status_at_capture", &entry.robots_status_at_capture),
            ("takedown", &entry.takedown),
        ] {
            if value.trim().is_empty() {
                errors.push(format!(
                    "ledger {}: required field {field} is empty",
                    entry.id
                ));
            }
        }
    }
    // Every ledger entry with a committed-bytes hash must match its file
    // (covers golden artefacts, which no page references directly).
    for entry in &ledger.entries {
        if let Some(expected) = &entry.sha256 {
            let artefact_path = resolve_artefact(corpora_dir, &entry.artefact);
            match std::fs::read(&artefact_path) {
                Ok(bytes) => {
                    let actual = sha256_hex(&bytes);
                    if actual != *expected {
                        errors.push(format!(
                            "ledger {}: sha256 mismatch for {} (ledger {expected}, file {actual})",
                            entry.id,
                            artefact_path.display()
                        ));
                    }
                }
                Err(e) => errors.push(format!(
                    "ledger {}: artefact {} unreadable: {e}",
                    entry.id,
                    artefact_path.display()
                )),
            }
        }
        if entry.redistribution != "allowed" && entry.sha256.is_some() {
            errors.push(format!(
                "ledger {}: redistribution {:?} with committed bytes must be \"allowed\"",
                entry.id, entry.redistribution
            ));
        }
    }
    let mut seen_ids: HashSet<&str> = HashSet::new();
    for page in &manifest.pages {
        if !seen_ids.insert(page.id.as_str()) {
            errors.push(format!("duplicate manifest page id: {}", page.id));
        }
        // Rights: every page resolves to an allowed ledger entry.
        let Some(entry) = ledger
            .entries
            .iter()
            .find(|e| e.id == page.rights_ledger_id)
        else {
            errors.push(format!(
                "{}: rights_ledger_id {} has no ledger entry",
                page.id, page.rights_ledger_id
            ));
            continue;
        };
        if entry.redistribution != "allowed" {
            errors.push(format!(
                "{}: ledger entry {} redistribution is {:?}, must be \"allowed\" for committed bytes",
                page.id, entry.id, entry.redistribution
            ));
        }
        // Page bytes + manifest hash.
        let page_path = corpora_dir.join("fixture-site").join(&page.path);
        match std::fs::read(&page_path) {
            Ok(bytes) => {
                let actual = sha256_hex(&bytes);
                if actual != page.sha256 {
                    errors.push(format!(
                        "{}: manifest sha256 mismatch for {} (manifest {}, file {})",
                        page.id,
                        page_path.display(),
                        page.sha256,
                        actual
                    ));
                }
            }
            Err(e) => errors.push(format!(
                "{}: page file {} unreadable: {e}",
                page.id,
                page_path.display()
            )),
        }
        // Scored pages need an existing golden.
        if page.expected == "scored" {
            match &page.golden {
                Some(golden) => {
                    let golden_path = corpora_dir.join(golden);
                    if !golden_path.is_file() {
                        errors.push(format!(
                            "{}: golden {} missing for scored page",
                            page.id,
                            golden_path.display()
                        ));
                    }
                }
                None => errors.push(format!(
                    "{}: scored page has no golden path in manifest",
                    page.id
                )),
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_known_vector() {
        assert_eq!(
            sha256_hex(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }
}
