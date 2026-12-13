# Nyx canonical developer commands (repo-structure.md: justfile is canonical).
# Thin wrappers only — real work lives in cargo / scripts.
# NOTE: the maintainer machine runs no local builds (owner rule); these
# recipes are for contributors and CI. Cloud CI is the verification path.

default:
    @just --list

# Format check + clippy (deny warnings in CI)
lint:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    python3 scripts/check-deps.py

fmt:
    cargo fmt --all

# Dependency-direction gate (architecture §2 / repo-structure boundary rules)
check-deps:
    python3 scripts/check-deps.py

test:
    cargo test --workspace

# Regenerate committed artefacts: OpenAPI + MCP tool schemas (Spike S2).
# CI runs `just gen` then `git diff --exit-code` — regeneration must be clean.
gen:
    bash scripts/gen.sh

gen-check: gen
    git diff --exit-code

# Local fixture server v0 (stdlib only, deterministic, no network egress)
fixtures:
    python3 bench/fixture-server/server.py

build:
    cargo build --workspace

run-help:
    cargo run -p nyx-cli -- --help
