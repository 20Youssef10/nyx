# ADR-0010: One monorepo for engine, API, CLI, SDK, MCP, UI, and deploy

- **Status:** Accepted (13 Dec 2026, Phase 0 gate — S2 green on CI, run 49159276378)
- **Date:** 2026-12
- **Deciders:** Nyx project owner + planning suite

## Context

The owner explicitly requires a monorepo containing engine, api, cli, sdk, mcp, etc.
Beyond the mandate, the structural argument: Nyx's core architectural trick is the
**single `nyx-iface` operation set projecting into five surfaces** (REST, MCP, CLI,
SDKs, Studio — ADR-0007, architecture §6). Those projections must never drift; the
strongest anti-drift mechanism available is one repository, one CI, one release train.

The counter-arguments are real: multi-repos give independent versioning (SDK teams hate
waiting for the engine), smaller clones for contributors who only touch one surface,
and independent access control. Incumbents mostly ship separate repos (firecrawl +
firecrawl-mcp-server + SDK repos; Crawl4AI single-repo Python + cloud closed;
Browser Use polyglot mono-ish repos) — and the observed cost in the field is exactly
drift: MCP servers and SDKs lagging the core API.

## Decision

**A single monorepo, `nyx`, holds everything**: Rust workspace (engine crates, server,
CLI, MCP, `nyx-plugin-api` types in v1 / `nyx-plugin-runtime` wasmtime host in v2),
with `nyx-erebus` as a **workspace-excluded** crate built as a separate native
sidecar artefact, never a Cargo feature of `nyx` (ADR-0008), `sdks/` (Python and TypeScript
packages), `ui/` (Studio web app), `plugins/` (examples + templates), `deploy/`
(docker, compose, k8s/helm, nix), `docs/` (user-facing docs; this planning suite seeds
it), `bench/` (NyxBench corpora + harness), and `.github/` (CI for all languages).

Rules that make it work:

1. **Lockstep releases**: `nyx vX.Y.Z` tag cuts one release; CI builds the binary,
   both SDKs (PyPI `nyx-py`, npm `@nyx-js/sdk`), the Studio bundle, Docker images, and
   changelogs from the same commit. SDK semver is independent *within* compatibility
   ranges, but each SDK release pins the API version it targets.
2. **Cross-language atomic PRs**: an interface change lands in one PR touching
   `nyx-iface`, the projection artefacts (committed OpenAPI/MCP schemas,
   hand-written adapter updates with their contract/snapshot tests, both SDKs'
   generated typed models, and Studio forms — hand-built in v1, contract-tested
   against the op schemas) — reviewed together, merged together. Drift becomes structurally impossible.
3. **CI per directory**: Rust workspace jobs, SDK jobs (pytest/vitest + type checks),
  UI jobs (lint/build), bench jobs (nightly NyxBench), security jobs (cargo audit/
  npm audit/ SBOM) — all gated on PR.
4. **Contributor on-ramps stay small**: `CONTRIBUTING.md`/`GOVERNANCE.md` document "you never need
   to build anything but your layer" (Rust crates only for engine work; SDK-only work
   tests against a released binary); the nix flake (and devcontainer, where provided)
   makes the full build one-command for those who want it.
5. **Subdirectory ownership via CODEOWNERS**; release automation owns tagging.

## Consequences

**Positive:**

- The no-drift guarantee for the five-surface projection — the mechanical enforcement
  of ADR-0007's "co-equal surfaces".
- One issue tracker, one roadmap, one place for the community (the project's center of
  gravity — critical for an OSS project's identity).
- Release choreography is simple (one tag, artifacts fan out); reproducibility/SBOM
  covers the whole product at once (NFR-9).
- New surfaces (Go SDK later, say) inherit CI + generation machinery from day one.

**Negative / costs:**

- Clone size / CI matrix breadth vs multi-repos: mitigated by sparse-checkout
  guidance + per-path CI triggers (only run SDK jobs when `sdks/**` changes, etc.).
- SDK consumers cannot merge a hotfix without an engine-repo PR: mitigation — SDK patch
  releases are allowed from the same repo on release branches without cutting a full
  engine release (documented release-branch policy).
- If Studio someday becomes a large standalone app (Tauri desktop), it can split —
  decision deferred (brainstorm §D4/§16), with the monorepo as default until scale
  argues otherwise.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| Multi-repo (engine / api / sdk-ts / sdk-py / mcp / ui) | Drift risk between iface projections (the field's observed failure); cross-repo PR choreography for every interface change; owner mandate against |
| Monorepo for Rust only, SDKs separate | The drift surface remains exactly where it hurts (SDKs vs API); release coordination complexity identical |
| Polyglot mega-build systems (Bazel) | Overkill; path-filtered GitHub Actions with make/just targets covers the same need with less machinery |

## References

- `../05-engineering/repo-structure.md` (the concrete tree this ADR governs)
- `../03-specs/architecture.md` §2, §6 (crate map + projection)
- `../02-vision/brainstorm.md` §11 (Decision K)
- ADR-0007 (co-equal surfaces — the reason this ADR exists)
