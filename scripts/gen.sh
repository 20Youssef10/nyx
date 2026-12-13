#!/usr/bin/env bash
# Regenerate committed artefacts (Spike S2 `just gen` gate).
#
# Produces, deterministically:
#   docs/api/openapi.json            (utoipa render from nyx-iface types)
#   docs/api/mcp-tools.json          (schemars snapshot of MCP tool schemas)
#   sdks/nyx-ts/src/schema.ts        (openapi-typescript types)
#   sdks/nyx-python/src/nyx/models.py (datamodel-codegen dataclasses)
#
# Pinned generators (verified 13 Dec 2026): openapi-typescript 7.13.0 (npm),
# datamodel-code-generator 0.111.0 (PyPI). Models/types-only generation is
# the architecture §6.4 shape ("typed models generated ... plus hand-written
# SSE/binary layers"); a full-client generator (openapi-generator-cli) was
# evaluated and rejected for now because generated clients drag runtime
# dependencies (urllib3/pydantic) into SDKs whose locked design is binary
# discovery + thin hand-written layers. Revisit at Phase 2 if needed.
#
# Prerequisites: cargo, npx (Node >=18), datamodel-codegen on PATH
# (`pip install datamodel-code-generator==0.111.0`). CI installs all three.
# CI runs this script then asserts a clean tree (`git diff --exit-code` +
# no untracked artefacts): regeneration must be byte-stable everywhere.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

cargo run --quiet -p nyx-server --bin nyx-gen-openapi -- docs/api/openapi.json
cargo run --quiet -p nyx-mcp --bin nyx-gen-mcp -- docs/api/mcp-tools.json

command -v npx >/dev/null 2>&1 || { echo "gen: npx not found (Node >=18 required)" >&2; exit 1; }
command -v datamodel-codegen >/dev/null 2>&1 || {
  echo "gen: datamodel-codegen not found (pip install datamodel-code-generator==0.111.0)" >&2; exit 1;
}

npx -y openapi-typescript@7.13.0 docs/api/openapi.json -o sdks/nyx-ts/src/schema.ts
datamodel-codegen \
  --input docs/api/openapi.json \
  --input-file-type openapi \
  --output sdks/nyx-python/src/nyx/models.py \
  --output-model-type dataclasses.dataclass \
  --disable-timestamp

echo "gen: done"
