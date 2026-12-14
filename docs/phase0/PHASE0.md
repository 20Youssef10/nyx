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
| WS1 | Monorepo skeleton: workspace, 13 member crates + 2 excluded stubs, dependency-direction gate (`scripts/check-deps.py`) | **Done** — CI green |
| WS2 | `nyx-iface` first cut: scrape/crawl/map/extract/job/session types + error model (serde/schemars only; utoipa opt-in feature) | **Done** — CI green |
| WS3 | Spike S2: utoipa OpenAPI (single rendered source) + schemars-equivalence contract tests; hand-written axum/rmcp/clap adapters; SSE op; binary artefact op | **Done** — S2 exit met on CI (run 49159276378): REST/MCP/CLI projections + SSE + binary legs, SDK models generated and wired; Studio forms are Phase 2 by design (§6.5) |
| WS4 | CI: fmt/clippy(-D warnings)/dep-gate/DCO, test matrix (ubuntu/macos/windows), `just gen` clean-tree gate, cargo-audit (once lockfile lands), SDK jobs | **Done** — all workflows green at `7726d89` |
| WS5 | Fixture server v0 (static site + 2 JS apps, stdlib server) + golden harness (toy artefact byte-determinism test) | **Done** — CI green on all OSes |
| WS6 | Legal/community docs: Apache-2.0 `LICENSE` + `NOTICE`, `CONTRIBUTING` (DCO), `SECURITY`, `CODE_OF_CONDUCT`, `GOVERNANCE` (RFC process), `CODEOWNERS` | Done |
| WS7 | Planning suite seeded to `docs/planning/` (canonical from Phase 0 start; `research-docs/` frozen as pre-Phase-0 snapshot) + ADR amendments from the review | Done (amendments applied, ADRs still Proposed) |
| WS8 | ADR-0001..0010 review (`adr-review.md`): 2 accept-gated, 8 amend-then-accept | **Done** — amendments applied; all ten **Accepted** 13 Dec 2026 at the Phase 0 gate |
| WS9 | Trademark + registry-name check (`trademark-preliminary.md`, `publishing-names.md`) | **Decided 13 Dec 2026:** PyPI `nyx-py`, npm `@nyx-js/sdk`, crates `nyx-*`, Docker `shinzero/nyx` (owner's account, verified); professional clearance still required pre-publication |
| WS10 | SDK stubs: Python (discovery + `scrape` shell-out, 5 unittest cases pass) and TypeScript (typecheck-ready stub) | **Done** — CI green (py 3.11/3.12/3.13 + tsc) |
| WS11 | `Cargo.lock` committed, CI switched to `--locked` | **Done** — lockfile harvested from CI artefacts and committed (run 49152951866) |

## Phase 0 exit criteria (roadmap) — live checklist

- [x] Green CI from empty-implementation stubs (lint + test matrix) —
      [run 49153494973](https://github.com/20Youssef10/nyx/actions/runs/49153494973)
      at commit `7726d89` (ubuntu/macos/windows, `--locked`).
- [x] Golden harness proves byte-determinism on a toy artefact
      (`crates/nyx-extract/tests/golden_toy.rs`, all three OS legs).
- [x] `just gen` clean gate works (committed OpenAPI + MCP + SDK artefacts,
      diff-gated in CI; generators pinned 13 Dec 2026: openapi-typescript
      7.13.0 + datamodel-code-generator 0.111.0 — models-only per
      architecture §6.4; full-client generator deferred to Phase 2 review).
- [x] Spike S2 exit met: a one-file op definition propagates mechanically
      to REST (utoipa OpenAPI 3.1.0 + schemars-equivalence tests), MCP
      (rmcp tools + schema snapshot), CLI (clap contract tests) and SDK
      models (generated, committed, diff-gated) — incl. one SSE op
      (`GET /v1/jobs/{id}/events`) and one binary artefact
      (`GET /v1/artifacts/{snapshot_id}/screenshot`). Studio's hand-built
      forms are Phase 2 by design (`architecture.md` §6.5).
- [x] ADR-0001..0010 marked **Accepted** (13 Dec 2026, Phase 0 gate;
      amendments in `adr-review.md` applied beforehand; ADR-0002 carries
      the pre-publication trademark-clearance gate).
- [~] Trademark check: preliminary record done (`trademark-preliminary.md`);
      professional clearance + public-name decision still required.
      **Preliminary result:** bare `nyx` is taken on
      PyPI (unrelated Tor monitor), npm (2014 blogging platform), and
      crates.io (TOTP library); npm scope `@nyx` appears held by an
      unrelated account; commercial "Nyx" security products and an
      MCP-security gateway use the name; two USPTO/EUIPO register leads
      need professional verification. Per ADR-0002's fallback the project
      **renames its public distribution names before first publication**;
      the private repo keeps `nyx`. Owner decision + professional
      clearance search still required before any public release.

**Phase 0 exit declared 13 Dec 2026** on the evidence above. Carried
forward as pre-publication gates (not Phase 0 blockers): professional
trademark clearance. Phase 1
tracker: `docs/phase1/PHASE1.md`.

## Explicitly not Phase 0 exit evidence

Spike S1 (storage/execution), S3 (CDP capability/profile inventory), S4
(render settle thresholds), S5 (memory profile) are Phase 1 entry gates.
Platform "supported" cells are unclaimed until CI proves build + browser
launch + contract tests per cell.

## Version pins (verified 13 Dec 2026 against crates.io / npm)

| Component | Pin | Evidence |
|---|---|---|
| Rust toolchain / MSRV | toolchain 1.100.1 (current stable 2026-11-27), MSRV floor 1.94 | Floor history: 1.88 → 1.89 (13 Dec 2026: transitive `uuid` ≥1.27 requires rustc 1.89, within the spec's ≥1.88 allowance) → **1.94 (14 Dec 2026)**: sqlx 0.9.1 declares rust-version 1.94.0 and is the first line whose `libsqlite3-sys` bound admits patched ≥0.39.0 for RUSTSEC-2026-0459 (sqlx 0.8.6 pins `^0.30.1` and cannot patch; see `docs/phase1/reviews/dependency-sqlx-audit.md`). The 1.89 floor was never published (`publish=false`), so raising it is cost-free to users; the pinned toolchain stays 1.100.1. Dedicated MSRV CI job (`msrv`, `RUSTUP_TOOLCHAIN=1.94`) landed with the upgrade. |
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

- 13 Dec 2026: scaffold (`b308f65`) pushed to private `20Youssef10/nyx`.
  Cloud-debug iterations (no local builds): `uuid` MSRV → toolchain raised
  to 1.100.1/MSRV 1.89 (`6e3121f`); clippy derivable-`Default` + rmcp
  `transport-io` feature + Map schema registration (`7fcaadc`);
  `Box<dyn Error>` conversion alignment (`221ec9a`); `/openapi.json`
  registered in `ApiDoc` paths (`8741f1b`) — ubuntu/macos green, Windows
  golden failed on CRLF checkout.
- 13 Dec 2026: `.gitattributes` LF pin + CI-harvested `Cargo.lock` /
  `docs/api/*` committed (`7726d89`) → **all workflows green**:
  [Rust 49153494973](https://github.com/20Youssef10/nyx/actions/runs/49153494973),
  [SDKs 49153495002](https://github.com/20Youssef10/nyx/actions/runs/49153495002),
  Security audit then green after the `checks:write` fix
  (run 49154363881; 0 vulnerabilities, run 49153494971 evidence).
- 13 Dec 2026: publishing names decided (`publishing-names.md`); SDK model
  generation wired + artefacts committed (`58cb08f`, gen-clean incl. SDKs,
  run 49159276378); ADRs stamped Accepted; Phase 1 opened.
- 14 Dec 2026: sqlx 0.8.6 → 0.9.1 upgrade (`14f1744`, lock `24b56e9`;
  assessment `docs/phase1/reviews/dependency-sqlx-audit.md`): MSRV floor
  1.89 → 1.94 (never published under 1.89; toolchain stays 1.100.1),
  `libsqlite3-sys` 0.30.1 → 0.40.0 clears RUSTSEC-2026-0459, explicit
  `sqlite-bundled` + `sqlite-unlock-notify` features (no
  deserialize/load-extension), new `msrv` CI job at toolchain 1.94,
  Dockerfile builder 1.88 → 1.94. Rust
  [49198747588](https://github.com/20Youssef10/nyx/actions/runs/49198747588)
  all green incl. `msrv` (`--locked`); Security
  [49198747595](https://github.com/20Youssef10/nyx/actions/runs/49198747595)
  cargo-audit clean (334 deps, 0 vulnerabilities).
