# AGENTS.md — Nyx monorepo

The repo root is this directory. The design suite lives in `docs/planning/`
and is **canonical from Phase 0 start (13 Dec 2026)**. The `research-docs/`
tree is a frozen pre-Phase-0 snapshot (plus its backup dir) — never edit it;
edit `docs/planning/` copies. Phase 0 status: `docs/phase0/PHASE0.md`.

## Non-negotiables

- **No builds/tests/compilations on the maintainer machine.** All Rust
  verification runs on GitHub Actions. You may parse-check TOML/YAML/Python
  and run the docs link checks locally; never `cargo build/test/check`. The
  first CI run also generates `Cargo.lock` (uploaded as a workflow artefact;
  commit it, then CI switches to `--locked`).
- **Cloud is the test runner:** push, then `gh run watch` / `gh run view`.
- Write British English. Match surrounding spelling in planning docs.
- Verify external facts (versions, APIs) against primary sources (crates.io,
  docs.rs, registries) and date-stamp them — they change fast.

## Authority when documents disagree

1. Executable sources (Cargo manifests, CI, scripts) over prose.
2. `docs/planning/03-specs/product-spec.md` §8 — v1/v2 scope ledger
   (v1.0 = Phase 3 exit).
3. `docs/planning/05-engineering/testing-and-benchmarks.md` §6 — quality gates.
4. ADRs are **Proposed** until accepted at the Phase 0 exit gate
   (`docs/phase0/PHASE0.md`); `docs/planning/02-vision/strategy-challenges.md`
   is proposal-only until adoption edits land in specs.

## Locked owner decisions (do not relitigate)

Apache-2.0, no monetisation/accounts/telemetry; local-first single binary
`nyx` (+ `serve`/`mcp`/`worker` personalities); monorepo; tagline “The night
crawler.” Rust core only — Python/TS are SDKs that find the binary via
`NYX_BINARY`/PATH (no bundling in v1, never DB-direct). MCP 2026-07-28 via
official **rmcp pinned 3.x**, stateless (`server/discover` + per-request
`_meta`); Sampling/Roots/Logging are deprecated — never build on them.
Browser layer is engine-agnostic (`BrowserRuntime` trait, no engine
protocol types above it); Chromium/CDP (chromiumoxide pinned 0.9.x) is the
v1 reference adapter. Browser download is never mandatory (managed /
system-installed / remote). Platform cells are claimed only where CI builds
+ launches a browser + passes contract tests. Deterministic-first
extraction ladder; stealth only as the separate `nyx-erebus` sidecar, never
linked into the default binary; operated signed plugin index at Phase 5;
WASM runtime is v2 (v1 = internal `nyx-plugin-api` slot only).

**Publication names (decided 13 Dec 2026, `docs/phase0/publishing-names.md`):**
PyPI `nyx-py` (import `nyx`), npm `@nyx-js/sdk` (owner's `nyx-js` org), crates
`nyx-*`, Docker `nyx-js/nyx` (org registration pending). Bare `nyx` is taken on
PyPI/npm/crates.io — never publish under it. Professional trademark clearance
remains a pre-publication gate.

## Traps

- Determinism = pure pipeline over the same snapshot + options (incl.
  `recipe_hash`, plugin hashes) + pipeline version + deterministic
  strategy. Render determinism is given snapshot bytes, not given URL.
- Storage/execution is Spike-S1-gated: only `nyx serve` fires schedules;
  atomic lease/fencing claims in all backends; **no** file-lock model, **no**
  `--no-lock` blob mode.
- SSRF: fetch path resolves once, rejects mixed answers, pinned-IP connect
  + SNI verify, per-redirect revalidation. Render path goes through the
  Nyx filtering proxy (Chromium does not inherit fetch guards).
- Page content is always `source_trust: untrusted_web_content` — it never
  authorises tools, credentials, scopes, private hosts, or `evaluate`.
- Identities never merge: owner / provisioned agent principals / server
  API-key principals; dangerous powers need grant scopes.
- Optional MCP ops (`answer`, `search`) are always advertised and return
  `configuration_required` (503) until configured — never hide them.
- API webhooks are HTTPS only; live view is ticketed WebSocket; profiles:
  only cookie+localStorage restore is claimed pending Spike S3.

## Commands (contributors / CI)

`just lint` (fmt check + clippy -D warnings + dep-direction check) →
`just test` → `just gen` (regenerates `docs/api/openapi.json` +
`docs/api/mcp-tools.json`; must leave no diff). Dependency direction is
enforced by `scripts/check-deps.py` — surfaces → `nyx-iface` → platform →
engine → store, with only the two documented exceptions.
`nyx-iface` defaults to serde/schemars only (utoipa is an opt-in feature
for `nyx-server`; tokio must never enter it).

## Docs verification (planning suite)

Run the link/fence/stale-marker checks in
`docs/planning/AGENTS.md` after doc edits. The two `![alt](url)` hits in
`extraction-spec.md` are intentional placeholders.
