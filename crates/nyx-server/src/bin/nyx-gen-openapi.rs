//! `nyx-gen-openapi` — renders the committed OpenAPI artefact.
//!
//! Usage: `nyx-gen-openapi [output-path]` (default
//! `docs/api/openapi.json`, relative to the current directory). Invoked by
//! `scripts/gen.sh` (`just gen`); CI asserts regeneration leaves a clean
//! tree, so output must be byte-stable across runs and machines. utoipa's
//! pretty JSON is deterministic for a fixed derive input; if ordering
//! ever drifts, sort keys here rather than weakening the gate.

use std::path::PathBuf;

fn main() {
    let out = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("docs/api/openapi.json"));
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).expect("create output directory");
        }
    }
    let mut json = nyx_server::openapi_pretty_json();
    if !json.ends_with('\n') {
        json.push('\n');
    }
    std::fs::write(&out, json).expect("write OpenAPI document");
    eprintln!("wrote {}", out.display());
}
