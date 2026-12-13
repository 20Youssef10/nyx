//! `nyx-gen-mcp` — renders the committed MCP tool-schema snapshot.
//!
//! Usage: `nyx-gen-mcp [output-path]` (default `docs/api/mcp-tools.json`).
//! Invoked by `scripts/gen.sh` (`just gen`).

use std::path::PathBuf;

fn main() {
    let out = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("docs/api/mcp-tools.json"));
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).expect("create output directory");
        }
    }
    let mut json = nyx_mcp::tool_input_schemas_json();
    if !json.ends_with('\n') {
        json.push('\n');
    }
    std::fs::write(&out, json).expect("write MCP tool schemas");
    eprintln!("wrote {}", out.display());
}
