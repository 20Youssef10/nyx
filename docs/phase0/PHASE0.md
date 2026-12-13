# Nyx — Phase 0 execution tracker

> Phase 0 = Foundation (`docs/planning/06-delivery/roadmap.md`): the monorepo
> exists, builds, tests, Spike S2 proves the five-surface mechanism on two
> representative ops, and ADR-0001..0010 are Accepted or amended.
>
> **Started:** 13 Dec 2026 · **Repo:** private `20Youssef10/nyx` (owner decision,
> 13 Dec 2026 — flips public at Phase 1 0.1) · **Verification:** GitHub Actions
> only (no local builds on the maintainer machine, owner rule).

## Owner decisions locked at Phase 0 start (13 Dec 2026)

1. **GitHub home:** private `20Youssef10/nyx`; public publication waits for the
   trademark/name gate (below).
2. **ADR acceptance:** at the Phase 0 exit gate, only after Spike S2 is green
   on CI (roadmap: "If S2 fails, Phase 0 is re-planned").
3. **Scope:** full foundation scaffold in the first session.

## Workstreams

| # | Workstream | Status |
|---|---|---|
| WS1 | Monorepo skeleton: workspace, 13 member crates + 2 excluded stubs, dependency-direction gate (`scripts/check-deps.py`) | Scaffolded; CI pending |
| WS2 | `nyx-iface` first cut: scrape/crawl/map/extract/job/session types + error model (serde/schemars only; utoipa opt-in feature) | Scaffolded; CI pending |
| WS3 | Spike S2: utoipa OpenAPI (single rendered source) + schemars-equivalence contract tests; hand-written axum/rmcp/clap adapters; SSE op; binary artefact op | Scaffolded; CI pending — **the gate** |
| WS4 | CI: fmt/clippy(-D warnings)/dep-gate/DCO, test matrix (ubuntu/macos/windows), `just gen` clean-tree gate, cargo-audit (once lockfile lands), SDK jobs | Written; first run pending |
| WS5 | Fixture server v0 (static site + 2 JS apps, stdlib server) + golden harness (toy artefact byte-determinism test) | Scaffolded; CI pending |
| WS6 | Legal/community docs: Apache-2.0 `LICENSE` + `NOTICE`, `CONTRIBUTING` (DCO), `SECURITY`, `CODE_OF_CONDUCT`, `GOVERNANCE` (RFC process), `CODEOWNERS` | Done |
| WS7 | Planning suite seeded to `docs/planning/` (canonical from Phase 0 start; `research-docs/` frozen as pre-Phase-0 snapshot) + ADR amendments from the review | Done (amendments applied, ADRs still Proposed) |
| WS8 | ADR-0001..0010 review (`adr-review.md`): 2 accept-gated, 8 amend-then-accept | Review done; amendments applied 13 Dec 2026; acceptance at exit gate |
| WS9 | Trademark + registry-name check (`trademark-preliminary.md`) | Preliminary done — **rename trigger met for public names**; professional clearance still required |
| WS10 | SDK stubs: Python (discovery + `scrape` shell-out, 5 unittest cases pass) and TypeScript (typecheck-ready stub) | Scaffolded; CI pending |
| WS11 | `Cargo.lock` committed, CI switched to `--locked` | Pending first CI run (lockfile uploaded as artefact, then committed) |

## Phase 0 exit criteria (roadmap) — live checklist

- [ ] Green CI from empty-implementation stubs (lint + test matrix).
- [ ] Golden harness proves byte-determinism on a toy artefact
      (`crates/nyx-extract/tests/golden_toy.rs`).
- [ ] `just gen` clean gate works (committed OpenAPI + MCP artefacts;
      SDK generator pinned and verified — choice made:
      `@openapitools/openapi-generator-cli` 2.44.1, wiring at S2 closure).
- [ ] Spike S2 exit met: a one-file op change propagates mechanically to
      all five surfaces, incl. one SSE op (`GET /v1/jobs/{id}/events`) and
      one binary artefact (`GET /v1/artifacts/{snapshot_id}/screenshot`).
- [ ] ADR-0001..0010 marked **Accepted** or superseded (amendments already
      applied in `docs/planning/04-adrs/`; stamps wait for S2 green +
      `adr-review.md` checklist sections B–E).
- [ ] Trademark check done. **Preliminary result:** bare `nyx` is taken on
      PyPI (unrelated Tor monitor), npm (2014 blogging platform), and
      crates.io (TOTP library); npm scope `@nyx` appears held by an
      unrelated account; commercial "Nyx" security products and an
      MCP-security gateway use the name; two USPTO/EUIPO register leads
      need professional verification. Per ADR-0002's fallback the project
      **renames its public distribution names before first publication**;
      the private repo keeps `nyx`. Owner decision + professional
      clearance search still required before any public release.

## Explicitly not Phase 0 exit evidence

Spike S1 (storage/execution), S3 (CDP capability/profile inventory), S4
(render settle thresholds), S5 (memory profile) are Phase 1 entry gates.
Platform "supported" cells are unclaimed until CI proves build + browser
launch + contract tests per cell.

## Version pins (verified 13 Dec 2026 against crates.io / npm)

| Component | Pin | Evidence |
|---|---|---|
| Rust toolchain / MSRV | toolchain 1.100.1 (current stable 2026-11-27), MSRV floor 1.89 | First CI run (13 Dec 2026) failed on 1.88: transitive `uuid` ≥1.27 requires rustc 1.89 (uuid 1.26.1 needs 1.85). Floor raised within the spec's ≥1.88 allowance; rmcp 3.13 + utoipa 6 declare 1.88. Dedicated MSRV CI job lands once the lockfile is committed. |
| rmcp | 3.13 (line pinned per spec) | crates.io max stable 3.13.0, 2026-12-09 |
| utoipa | 6 | crates.io max stable 6.0.0, 2026-09-22 |
| schemars | 1.2 | crates.io max stable 1.2.3, 2026-10-12 |
| axum | 0.8 | crates.io max stable 0.8.9, 2026-04-14 |
| clap | 4.6 | crates.io max stable 4.6.10 |
| tokio | 1.54 | crates.io max stable 1.54.2 |
| serde / serde_json | 1.0.230 / 1.0.157 | crates.io max stable |
| typescript (dev) | 7.0.2 exact | npm `typescript/latest` |
| openapi-generator-cli | 2.44.1 wrapper | npm `@openapitools/openapi-generator-cli/latest` |
| chromiumoxide | 0.9.x line (Phase 1 dep) | spec pin; re-verify at Phase 1 when the dep lands |

## Run log

- 13 Dec 2026: scaffold committed and pushed to private repo; first CI run
  pending at time of writing (this file updates with run links as gates clear).
