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
/// JSON (serde rejects a missing key at load) except `captured_at`,
/// whose `Option` type makes a missing key parse as `None` exactly
/// like explicit JSON `null` (tolerated: authored artefacts have no
/// capture date either way). Non-blank values are validated in
/// [`validate`].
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
    /// Serde treats `Option` fields as implicitly optional: a missing
    /// key parses as `None` exactly like an explicit `null`, so key
    /// presence is **not** enforced for this field (all other fields
    /// above are required keys). Tolerated deliberately: authored
    /// fixtures have no capture date either way.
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

    fn entry_json(captured_at: Option<serde_json::Value>) -> String {
        let mut entry = serde_json::json!({
            "id": "e1",
            "artefact": "fixture-site/x.html",
            "source_type": "hand-authored",
            "origin": "in-repo",
            "licence": "Apache-2.0",
            "permission_basis": "project-authored",
            "robots_status_at_capture": "n/a",
            "redistribution": "allowed",
            "takedown": "open issue",
        });
        if let Some(value) = captured_at {
            entry["captured_at"] = value;
        }
        serde_json::to_string(&serde_json::json!({"entries": [entry]})).unwrap()
    }

    #[test]
    fn captured_at_null_and_missing_both_parse() {
        // QA §B5: serde Option fields default missing -> None, exactly
        // like explicit null (tolerated for authored artefacts).
        let null_case = entry_json(Some(serde_json::Value::Null));
        let missing_case = entry_json(None);
        assert!(
            serde_json::from_str::<LedgerFile>(&null_case).is_ok(),
            "captured_at null should parse"
        );
        assert!(
            serde_json::from_str::<LedgerFile>(&missing_case).is_ok(),
            "captured_at missing should parse as None (Option default)"
        );
    }

    #[test]
    fn missing_licence_key_fails_load() {
        // Entry JSON without the licence key at all must not parse.
        let json = r#"{"entries":[{"id":"e1","artefact":"fixture-site/x.html","source_type":"hand-authored","origin":"in-repo","permission_basis":"project-authored","robots_status_at_capture":"n/a","redistribution":"allowed","takedown":"open issue"}]}"#;
        assert!(
            serde_json::from_str::<LedgerFile>(json).is_err(),
            "missing licence key must fail deserialisation"
        );
    }

    #[test]
    fn blank_required_fields_fail_validation() {
        let dir =
            std::env::temp_dir().join(format!("nyx-bench-ledger-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = Manifest {
            corpus: None,
            scorer: None,
            pages: Vec::new(),
        };
        for field in ["licence", "permission_basis", "takedown"] {
            let mut entry = LedgerEntry {
                id: "e1".to_string(),
                artefact: "fixture-site/x.html".to_string(),
                source_type: "hand-authored".to_string(),
                origin: "in-repo".to_string(),
                licence: "Apache-2.0".to_string(),
                permission_basis: "project-authored".to_string(),
                captured_at: None,
                robots_status_at_capture: "n/a".to_string(),
                redistribution: "allowed".to_string(),
                sha256: None,
                takedown: "open issue".to_string(),
            };
            match field {
                "licence" => entry.licence = String::new(),
                "permission_basis" => entry.permission_basis = "  ".to_string(),
                _ => entry.takedown = String::new(),
            }
            let ledger = LedgerFile {
                entries: vec![entry],
            };
            let errors = validate(&dir, &manifest, &ledger).unwrap_err();
            assert!(
                errors.iter().any(|e| e.contains(field)),
                "blank {field} should fail validation, got: {errors:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
