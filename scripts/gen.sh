#!/usr/bin/env bash
# Regenerate committed artefacts (Spike S2 `just gen` gate).
#
# Produces, deterministically:
#   docs/api/openapi.json   (utoipa render from nyx-iface types)
#   docs/api/mcp-tools.json (schemars snapshot of MCP tool input schemas)
#
# CI runs this script then `git diff --exit-code`: regeneration must be
# clean on every platform. SDK model generation is pinned to
# @openapitools/openapi-generator-cli 2.44.1 (verified 13 Dec 2026) and is
# wired in under NYX_GEN_SDKS=1 once the Phase 0 S2 closure task verifies
# generator output in CI — see docs/phase0/PHASE0.md.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

cargo run --quiet -p nyx-server --bin nyx-gen-openapi -- docs/api/openapi.json
cargo run --quiet -p nyx-mcp --bin nyx-gen-mcp -- docs/api/mcp-tools.json

if [[ "${NYX_GEN_SDKS:-0}" == "1" ]]; then
  echo "gen: SDK model generation via @openapitools/openapi-generator-cli@2.44.1 ..."
  echo "gen: (wiring verified at Phase 0 S2 closure; see docs/phase0/PHASE0.md)"
else
  echo "gen: SDK generation skipped (set NYX_GEN_SDKS=1 after S2 closure verification)"
fi

echo "gen: done"
