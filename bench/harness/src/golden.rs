//! Phase 3 Batch 6 golden determinism replay (exit criterion 3).
//!
//! For each pre-registered exact Chromium version (see the Batch 6
//! entry pre-registration in `docs/phase3/PHASE3.md`): launch through
//! the production proxy-pointed `ChromiumCdpRuntime` path with that
//! executable, navigate a fixed list of committed fixture pages over
//! loopback, capture the snapshot DOM bytes (the adapter-exposed
//! `page_content` serialisation), hash them, and run deterministic
//! extraction only (no `llm:` / `plugin:` strategies; fixed options
//! and per-page schema). Pass = every page’s snapshot hashes equal
//! across versions **and** downstream artefacts (canonical record
//! JSON, markdown, links JSON) byte-equal given identical snapshot
//! bytes. Screenshot PNG hashes are recorded as diagnostics only
//! (font/antialiasing legitimately varies by build — stated exclusion
//! in the pre-registration). Any inequality is recorded verbatim in
//! the diff report; no post-hoc canonicalisation, no page dropping.
//!
//! The suite lives in `nyx-bench` (not an ignored test) following the
//! bench-harness precedent: it is a measurement/replay surface with
//! artefact outputs, and the dedicated `golden-determinism.yml`
//! workflow supplies exact browser binaries the PR gate never carries.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nyx_render::{BrowserRuntime, LaunchConfig, RenderPolicy};
use sha2::{Digest, Sha256};

/// One fixture page to replay.
#[derive(Debug, Clone)]
pub struct GoldenPage {
    /// Stable page id used in artefact paths and the diff report.
    pub id: String,
    /// URL path served by the harness-local fixture server.
    pub url_path: String,
    /// Committed HTML file on disk.
    pub file: PathBuf,
    /// Fixed extraction schema for this page.
    pub schema: serde_json::Value,
}

/// Parameters for the `golden-replay` suite.
pub struct GoldenReplayParams {
    /// (label, executable) pairs, e.g. ("159.0.8154.59", /path/chrome).
    pub browsers: Vec<(String, PathBuf)>,
    /// F1 suite root (targets.json + pages/).
    pub suite_dir: PathBuf,
    /// Fixture-site root (bench/corpora/fixture-site).
    pub fixture_site: PathBuf,
    /// Run output directory.
    pub out: PathBuf,
}

/// Parse one `--browser label=/path/to/chrome` argument.
pub fn parse_browser_arg(arg: &str) -> Result<(String, PathBuf), String> {
    let (label, path) = arg
        .split_once('=')
        .ok_or_else(|| format!("browser '{}' is not label=path", arg))?;
    if label.trim().is_empty() || path.trim().is_empty() {
        return Err(format!("browser '{}' is not label=path", arg));
    }
    Ok((label.trim().to_string(), PathBuf::from(path.trim())))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Canonical JSON: object keys sorted recursively, no insignificant
/// whitespace. (Serde map order depends on feature unification; this
/// is the byte-stable form the replay compares.)
pub fn canonical_json(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|k| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(*k).unwrap_or_else(|_| "\"\"".to_string()),
                        canonical_json(&map[*k])
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        serde_json::Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        other => other.to_string(),
    }
}

/// True when every version’s hash for one artefact is identical.
pub fn hashes_all_equal<'a>(hashes: impl Iterator<Item = &'a str>) -> bool {
    let mut iter = hashes;
    let Some(first) = iter.next() else {
        return true;
    };
    iter.all(|h| h == first)
}

/// Per-page comparison across versions.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PageComparison {
    pub page_id: String,
    pub snapshot_hashes: BTreeMap<String, String>,
    pub snapshot_equal: bool,
    /// artefact name → byte-equal across versions (only meaningful
    /// when `snapshot_equal`; recorded either way, never hidden).
    pub downstream_equal_by_artefact: BTreeMap<String, bool>,
    pub downstream_equal: bool,
}

/// Compare snapshot hashes + downstream artefact hashes across versions.
/// `artefacts[version][artefact_name] = sha256(file bytes)`.
pub fn compare_pages(
    snapshot_hashes: &BTreeMap<String, BTreeMap<String, String>>,
    artefacts: &BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>>,
) -> Vec<PageComparison> {
    let mut comparisons = Vec::new();
    let mut page_ids: Vec<String> = snapshot_hashes.keys().cloned().collect();
    page_ids.sort();
    for page_id in page_ids {
        let snaps = snapshot_hashes.get(&page_id).cloned().unwrap_or_default();
        let snapshot_equal = hashes_all_equal(snaps.values().map(|s| s.as_str()));
        // artefact names = union across versions for this page.
        let mut names: Vec<String> = Vec::new();
        if let Some(per_version) = artefacts.get(&page_id) {
            for by_name in per_version.values() {
                for name in by_name.keys() {
                    if !names.contains(name) {
                        names.push(name.clone());
                    }
                }
            }
        }
        names.sort();
        let mut downstream_equal_by_artefact = BTreeMap::new();
        for name in &names {
            let equal = artefacts.get(&page_id).map_or(true, |per_version| {
                let hashes: Vec<&str> = per_version
                    .values()
                    .filter_map(|by_name| by_name.get(name).map(|s| s.as_str()))
                    .collect();
                // A version missing the artefact entirely is an inequality.
                let count = hashes.len();
                hashes_all_equal(hashes.into_iter()) && count == per_version.len()
            });
            downstream_equal_by_artefact.insert(name.clone(), equal);
        }
        let downstream_equal = downstream_equal_by_artefact.values().all(|v| *v);
        comparisons.push(PageComparison {
            page_id,
            snapshot_hashes: snaps,
            snapshot_equal,
            downstream_equal_by_artefact,
            downstream_equal,
        });
    }
    comparisons
}

/// Generic schema for the fixture-site golden pages (fixed here, part
/// of the pre-registered comparison inputs).
fn fixture_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "required": ["title"],
        "properties": {
            "title": {"type": "string", "x-css": "h1"},
            "name": {"type": "string", "x-css": "h1"}
        }
    })
}

/// The pre-registered 12-page set: first two F1 targets per class
/// (docs-like / product-detail / article, targets.json order) + six
/// fixture-site golden pages.
pub fn golden_pages(suite_dir: &Path, fixture_site: &Path) -> Result<Vec<GoldenPage>, String> {
    let targets_path = suite_dir.join("targets.json");
    let text = std::fs::read_to_string(&targets_path)
        .map_err(|e| format!("read {}: {e}", targets_path.display()))?;
    let targets: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("parse {}: {e}", targets_path.display()))?;
    let list = targets
        .get("targets")
        .and_then(|t| t.as_array())
        .ok_or_else(|| format!("{}: no targets array", targets_path.display()))?;
    let wanted = ["docs-like", "product-detail", "article"];
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut pages: Vec<GoldenPage> = Vec::new();
    for target in list {
        let class = target.get("class").and_then(|c| c.as_str()).unwrap_or("");
        if !wanted.contains(&class) {
            continue;
        }
        let taken = counts.entry(class).or_insert(0);
        if *taken >= 2 {
            continue;
        }
        *taken += 1;
        let id = target
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "target without id".to_string())?
            .to_string();
        let rel = target
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("target {id} without path"))?;
        let schema = target
            .get("schema")
            .cloned()
            .ok_or_else(|| format!("target {id} without schema"))?;
        pages.push(GoldenPage {
            url_path: format!("/f1/{id}.html"),
            id,
            file: suite_dir.join(rel),
            schema,
        });
    }
    let fixture_pages: [(&str, &str); 6] = [
        ("fixture-docs-getting-started", "docs/getting-started.html"),
        ("fixture-docs-api", "docs/api.html"),
        ("fixture-docs-faq", "docs/faq.html"),
        ("fixture-product-widget", "product/widget.html"),
        ("fixture-product-gadget", "product/gadget.html"),
        ("fixture-article-guide", "static-article/guide.html"),
    ];
    for (id, rel) in fixture_pages {
        pages.push(GoldenPage {
            url_path: format!("/{rel}"),
            id: id.to_string(),
            file: fixture_site.join(rel),
            schema: fixture_schema(),
        });
    }
    if pages.len() != 12 {
        return Err(format!(
            "golden page set must be 12 pages, resolved {}",
            pages.len()
        ));
    }
    Ok(pages)
}

/// Tiny loopback static server over an in-memory path→bytes map
/// (harness-local; no external fixture process needed).
fn serve_pages(files: &BTreeMap<String, Vec<u8>>) -> Result<String, String> {
    let listener =
        TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind fixture listener: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("fixture listener addr: {e}"))?
        .port();
    let files = Arc::new(files.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let files = Arc::clone(&files);
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .split('?')
                    .next()
                    .unwrap_or("/")
                    .to_string();
                let (status, body): (&str, Vec<u8>) = if path == "/robots.txt" {
                    ("200 OK", b"User-agent: *\nAllow: /\n".to_vec())
                } else if let Some(bytes) = files.get(&path) {
                    ("200 OK", bytes.clone())
                } else {
                    ("404 Not Found", b"not found".to_vec())
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            });
        }
    });
    Ok(format!("http://127.0.0.1:{port}"))
}

fn browser_version_output(executable: &Path) -> Result<String, String> {
    let output = std::process::Command::new(executable)
        .arg("--version")
        .output()
        .map_err(|e| format!("run {} --version: {e}", executable.display()))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        return Err(format!(
            "{} --version produced no output",
            executable.display()
        ));
    }
    Ok(text)
}

fn loopback_policy() -> RenderPolicy {
    let mut grants = Vec::new();
    for scheme in ["http", "https"] {
        grants.push(nyx_render::RenderGrant {
            scheme: scheme.to_string(),
            host: "127.0.0.1".to_string(),
            port: None,
            reason: "golden replay loopback fixture grant (Batch 6)".to_string(),
        });
    }
    RenderPolicy {
        grants,
        ..RenderPolicy::default()
    }
}

/// Run the golden replay. Exit `0` = pass (all pages equal at both
/// layers), `1` = recorded unmet with diffs, `Err` = invalid run.
pub async fn run_golden_replay(p: &GoldenReplayParams) -> Result<i32, String> {
    if p.browsers.len() < 2 {
        return Err("golden replay needs at least two --browser label=path entries".to_string());
    }
    for (label, exe) in &p.browsers {
        if !exe.exists() {
            return Err(format!(
                "browser {label}: executable not found: {}",
                exe.display()
            ));
        }
    }
    std::fs::create_dir_all(&p.out).map_err(|e| format!("create {}: {e}", p.out.display()))?;
    let pages = golden_pages(&p.suite_dir, &p.fixture_site)?;
    let mut file_map: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for page in &pages {
        let bytes =
            std::fs::read(&page.file).map_err(|e| format!("read {}: {e}", page.file.display()))?;
        file_map.insert(page.url_path.clone(), bytes);
    }
    let base = serve_pages(&file_map)?;

    let no_sandbox = std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1");
    let mut version_outputs: BTreeMap<String, String> = BTreeMap::new();
    // snapshot_hashes[page][version], artefacts[page][version][name]
    let mut snapshot_hashes: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut artefacts: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>> =
        BTreeMap::new();
    let mut screenshot_hashes: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();

    for (label, exe) in &p.browsers {
        version_outputs.insert(label.clone(), browser_version_output(exe)?);
        let cfg = LaunchConfig {
            executable: Some(exe.clone()),
            no_sandbox,
            policy: loopback_policy(),
            ..LaunchConfig::default()
        };
        let mut runtime =
            nyx_render::ChromiumCdpRuntime::launch_config(cfg, nyx_render::discarding_audit())
                .await
                .map_err(|e| format!("launch {label} ({}): {e}", exe.display()))?;

        for page in &pages {
            let url = format!("{}{}", base, page.url_path);
            runtime
                .navigate(&url)
                .await
                .map_err(|e| format!("{label} navigate {}: {e}", page.id))?;
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            let html = runtime
                .page_content()
                .await
                .map_err(|e| format!("{label} page_content {}: {e}", page.id))?;
            let snapshot_hash = sha256_hex(html.as_bytes());

            // Downstream deterministic extraction (fixed options/schema).
            let extracted =
                nyx_extract::extract(&html, Some(&url), &nyx_extract::ExtractOptions::default());
            let outcome = nyx_extract::extract_record(&html, Some(&url), &page.schema, "auto");
            let record_value = serde_json::json!({
                "validation": outcome.validation,
                "records": outcome.records.iter().map(|r| serde_json::json!({
                    "data": r.data,
                    "validation": r.validation,
                    "provenance": {
                        "strategy": r.provenance.strategy,
                        "selector": r.provenance.selector,
                        "confidence": r.provenance.confidence,
                        "recipe_hash": r.provenance.recipe_hash,
                    },
                })).collect::<Vec<_>>(),
            });
            let record_json = canonical_json(&record_value);
            let links_json = canonical_json(&serde_json::Value::Array(
                extracted
                    .links
                    .iter()
                    .map(|l| serde_json::Value::String(l.clone()))
                    .collect(),
            ));
            let markdown = extracted.markdown.clone();

            // Screenshot: diagnostic only (excluded from pass definition).
            let shot_hash = match runtime.screenshot().await {
                Ok(png) => {
                    let dir = p.out.join(label).join(&page.id);
                    std::fs::create_dir_all(&dir)
                        .map_err(|e| format!("create {}: {e}", dir.display()))?;
                    std::fs::write(dir.join("screenshot.png"), &png)
                        .map_err(|e| format!("write screenshot {}: {e}", page.id))?;
                    sha256_hex(&png)
                }
                Err(_) => "unavailable".to_string(),
            };
            screenshot_hashes
                .entry(page.id.clone())
                .or_default()
                .insert(label.clone(), shot_hash);

            let dir = p.out.join(label).join(&page.id);
            std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
            std::fs::write(dir.join("snapshot.html"), html.as_bytes())
                .map_err(|e| format!("write snapshot {}: {e}", page.id))?;
            std::fs::write(dir.join("record.json"), format!("{record_json}\n"))
                .map_err(|e| format!("write record {}: {e}", page.id))?;
            std::fs::write(dir.join("markdown.md"), &markdown)
                .map_err(|e| format!("write markdown {}: {e}", page.id))?;
            std::fs::write(dir.join("links.json"), format!("{links_json}\n"))
                .map_err(|e| format!("write links {}: {e}", page.id))?;

            snapshot_hashes
                .entry(page.id.clone())
                .or_default()
                .insert(label.clone(), snapshot_hash);
            let per_version = artefacts.entry(page.id.clone()).or_default();
            per_version.insert(
                label.clone(),
                BTreeMap::from([
                    (
                        "record.json".to_string(),
                        sha256_hex(record_json.as_bytes()),
                    ),
                    ("markdown.md".to_string(), sha256_hex(markdown.as_bytes())),
                    ("links.json".to_string(), sha256_hex(links_json.as_bytes())),
                ]),
            );
        }
        // Dropping the runtime closes the browser (adapter Drop/tokio tasks).
        drop(runtime);
    }

    let comparisons = compare_pages(&snapshot_hashes, &artefacts);
    let all_snapshot_equal = comparisons.iter().all(|c| c.snapshot_equal);
    let all_downstream_equal = comparisons.iter().all(|c| c.downstream_equal);
    let pass = all_snapshot_equal && all_downstream_equal;

    let report = serde_json::json!({
        "suite": "golden-replay",
        "pass_definition": "every page: snapshot DOM bytes sha256 equal across versions AND downstream artefacts byte-equal given identical snapshot bytes; screenshot hashes diagnostic-only",
        "browser_versions": version_outputs,
        "browser_executables": p.browsers.iter().map(|(l, e)| (l.clone(), e.display().to_string())).collect::<BTreeMap<_,_>>(),
        "page_ids": pages.iter().map(|pg| pg.id.clone()).collect::<Vec<_>>(),
        "page_count": pages.len(),
        "comparisons": comparisons,
        "screenshot_hashes_diagnostic_only": screenshot_hashes,
        "all_snapshot_equal": all_snapshot_equal,
        "all_downstream_equal": all_downstream_equal,
        "verdict": if pass { "PASS" } else { "FAIL" },
    });
    let report_path = p.out.join("diff-report.json");
    std::fs::write(
        &report_path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        ),
    )
    .map_err(|e| format!("write {}: {e}", report_path.display()))?;

    let mut lines = String::new();
    lines.push_str("# golden-replay — methodology and diff summary\n\n");
    lines.push_str(&format!(
        "Exact pinned versions (pre-registered 29 Dec 2026): {}\n\n",
        p.browsers
            .iter()
            .map(|(l, _)| l.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    for (label, version) in &version_outputs {
        lines.push_str(&format!("- `{label}` → `--version`: {version}\n"));
    }
    lines.push_str(&format!("\nPages ({}):\n\n", pages.len()));
    for page in &pages {
        lines.push_str(&format!(
            "- `{}` ({}) ← `{}`\n",
            page.id,
            page.url_path,
            page.file.display()
        ));
    }
    lines.push_str("\n## Per-page equality\n\n");
    lines.push_str("| page | snapshot equal | downstream equal | snapshot sha256 per version |\n|---|---|---|---|\n");
    for c in &comparisons {
        let hashes: Vec<String> = c
            .snapshot_hashes
            .iter()
            .map(|(label, h)| format!("{label}={h}"))
            .collect();
        lines.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            c.page_id,
            c.snapshot_equal,
            c.downstream_equal,
            hashes.join("<br>")
        ));
    }
    lines.push_str(&format!(
        "\nVerdict: **{}** (all snapshot equal: {all_snapshot_equal}; all downstream equal: {all_downstream_equal}). \
         Screenshot PNG hashes are diagnostics only (font/antialiasing varies by build) and are not part of the pass definition. \
         Full per-artefact hashes: diff-report.json.\n",
        if pass { "PASS" } else { "FAIL" }
    ));
    let methodology_path = p.out.join("methodology.md");
    std::fs::write(&methodology_path, lines)
        .map_err(|e| format!("write {}: {e}", methodology_path.display()))?;

    Ok(if pass { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_browser_arg_cases() {
        let (label, path) = parse_browser_arg("159.0.8154.59=/opt/chrome/chrome").unwrap();
        assert_eq!(label, "159.0.8154.59");
        assert_eq!(path, PathBuf::from("/opt/chrome/chrome"));
        assert!(parse_browser_arg("no-separator").is_err());
        assert!(parse_browser_arg("=path").is_err());
        assert!(parse_browser_arg("label=").is_err());
    }

    #[test]
    fn canonical_json_sorts_keys_recursively() {
        let v: serde_json::Value =
            serde_json::from_str(r#"{"b":1,"a":{"y":2,"x":[3,{"q":1,"p":2}]}}"#).unwrap();
        assert_eq!(
            canonical_json(&v),
            r#"{"a":{"x":[3,{"p":2,"q":1}],"y":2},"b":1}"#
        );
        assert_eq!(canonical_json(&serde_json::json!([1, 2])), "[1,2]");
        assert_eq!(canonical_json(&serde_json::json!("s")), "\"s\"");
    }

    #[test]
    fn hashes_all_equal_cases() {
        assert!(hashes_all_equal(["a", "a", "a"].into_iter()));
        assert!(!hashes_all_equal(["a", "b", "a"].into_iter()));
        assert!(hashes_all_equal(Vec::<&str>::new().into_iter()));
        assert!(hashes_all_equal(["only"].into_iter()));
    }

    fn snaps(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn arts(
        page: &[(&str, &[(&str, &str)])],
    ) -> BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>> {
        let mut out: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>> = BTreeMap::new();
        for (version, files) in page {
            let inner: BTreeMap<String, String> = files
                .iter()
                .map(|(n, h)| (n.to_string(), h.to_string()))
                .collect();
            out.entry("page-1".to_string())
                .or_default()
                .insert(version.to_string(), inner);
        }
        out
    }

    #[test]
    fn compare_pages_equal_case() {
        let snapshot_hashes =
            BTreeMap::from([("page-1".to_string(), snaps(&[("v1", "aa"), ("v2", "aa")]))]);
        let artefacts = arts(&[
            ("v1", &[("record.json", "r1"), ("markdown.md", "m1")]),
            ("v2", &[("record.json", "r1"), ("markdown.md", "m1")]),
        ]);
        let comps = compare_pages(&snapshot_hashes, &artefacts);
        assert_eq!(comps.len(), 1);
        assert!(comps[0].snapshot_equal);
        assert!(comps[0].downstream_equal);
        assert_eq!(comps[0].downstream_equal_by_artefact["record.json"], true);
    }

    #[test]
    fn compare_pages_detects_snapshot_and_downstream_diffs() {
        let snapshot_hashes =
            BTreeMap::from([("page-1".to_string(), snaps(&[("v1", "aa"), ("v2", "bb")]))]);
        let artefacts = arts(&[
            ("v1", &[("record.json", "r1"), ("markdown.md", "m1")]),
            ("v2", &[("record.json", "r1"), ("markdown.md", "m2")]),
        ]);
        let comps = compare_pages(&snapshot_hashes, &artefacts);
        assert!(!comps[0].snapshot_equal);
        assert!(!comps[0].downstream_equal);
        assert!(comps[0].downstream_equal_by_artefact["record.json"]);
        assert!(!comps[0].downstream_equal_by_artefact["markdown.md"]);
    }

    #[test]
    fn compare_pages_missing_artefact_is_inequality() {
        let snapshot_hashes =
            BTreeMap::from([("page-1".to_string(), snaps(&[("v1", "aa"), ("v2", "aa")]))]);
        let artefacts = arts(&[
            ("v1", &[("record.json", "r1"), ("links.json", "l1")]),
            ("v2", &[("record.json", "r1")]),
        ]);
        let comps = compare_pages(&snapshot_hashes, &artefacts);
        assert!(comps[0].snapshot_equal);
        assert!(!comps[0].downstream_equal_by_artefact["links.json"]);
        assert!(!comps[0].downstream_equal);
    }
}
