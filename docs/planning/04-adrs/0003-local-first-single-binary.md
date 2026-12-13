# ADR-0003: Local-first, single-binary distribution

- **Status:** Accepted (13 Dec 2026, Phase 0 gate — S2 green on CI, run 49159276378)
- **Date:** 2026-12
- **Deciders:** Nyx project owner + planning suite

## Context

The owner's mandate: Nyx works **locally or self-hosted**, never as our own hosted SaaS.
The incumbents' distribution patterns:

- Firecrawl ships "Firecrawl Local" (one binary — but the Local tier is a limited subset;
  cloud-only features stay cloud), plus a self-host server.
- Crawl4AI: `pip install crawl4ai` + `crawl4ai-setup` (browser bootstrap) — the
  setup-and-environment complaints are documented in third-party reviews ("you provision
  the machine and Chromium (~2GB+ RAM)").
- Apify/Browserbase/Steel: cloud-only or cloud-plus-OSS-server; nothing runs fully
  locally.
- The Crawl4AI founding story is literally about a tool demanding an account before a
  first crawl; "no signup" is a resonant value in this market.

The distribution decision determines: what "trying Nyx" feels like, what the laptop
story is, and how the no-account ethos is mechanically enforced (nothing to enforce if
there is no server on our side).

## Decision

**One Rust binary, `nyx`, with multi-personality subcommands; every engine capability is
available in every engine personality (`serve`/`mcp`/direct CLI) — Studio is the scoped
exception in rule 1 below.** Specifically:

- `nyx scrape|crawl|map|extract|session|job|dataset|monitor|schedule …` — direct
  engine commands (embedded engine, embedded SQLite at `~/.nyx/`, zero config).
- `nyx serve` — long-lived server: REST API + MCP over HTTP + Studio dashboard +
  scheduler + webhooks; same binary, SQLite by default, Postgres/S3 via config.
- `nyx mcp` — stdio MCP server for local agent clients (Claude Code-class tools);
  remote MCP is hosted by `nyx serve` at `/mcp` (single HTTP entry point).
- `nyx studio` — opens the dashboard (starts `serve` if needed).

Rules that make it coherent:

1. **Feature parity across engine personalities** is a hard contract: every engine
   operation in `api-spec.md` §2 (incl. schedules/datasets/monitors/principals/webhooks)
   is invocable from the CLI, REST, MCP and SDKs against the same `nyx-iface`
   definition; Studio ships hand-built forms for the six core operations in v1,
   contract-tested against the op schemas (`architecture.md` §6). Operator-only CLI
   commands (`doctor`, `store`, `bench`) have no MCP twin by design. "Local is not a
   demo tier" is the anti-Firecrawl-Local stance.
2. First-run bootstrap (managed-runtime path) downloads a pinned, content-hashed Chromium runtime into
   `~/.nyx/runtimes/` (only when the operator chooses the managed runtime and rendering is first needed; **downloading a browser is never mandatory** — Nyx equally attaches to the operator's installed Chrome/Chromium/Edge or a remote endpoint, discovered and reported by `nyx doctor`) — one command, no manual
   `setup` step, no virtualenv equivalents; `nyx doctor` diagnoses everything.
3. Shared state at `~/.nyx/` (SQLite WAL + blobs + config) with WAL multi-process access, per-process serialised writes and atomic job claims lets
   CLI/MCP/Studio coexist against one dataset (SDKs go through `serve`/the local launcher, never the DB directly).
4. Official packaging: single static binaries (linux/amd64, linux/arm64, macOS universal (arm64+x86_64),
   windows-x64 and windows-arm64 where Chromium provides builds; **support rule (owner decision, 13 Dec 2026): every platform/arch cell is published as *supported* only after the CI matrix builds, launches a browser and passes contract tests on it — unproven cells (initially native Windows, pending the Phase 1 spike) ship labelled *experimental* or not at all, with WSL2 + Docker as interim supported Windows paths), plus `docker.io/shinzero/nyx` image and distro/SDK-independent tarballs;
   releases are reproducible and SBOM'd; platform signing lands in Phase 4 (checksummed until then, NFR-9).

## Consequences

**Positive:**

- "Try Nyx in 30 seconds with no account" becomes literally true — the distribution
  equivalent of Crawl4AI's founding grievance, corrected.
- One artifact to test/benchmark/CI — NyxBench and golden tests run the same binary users
  download.
- Laptop → team-server is a config change, not a migration (`nyx serve` + Postgres).
- Local MCP stdio gives agents web access inside their own sandbox — a deployment
  posture no incumbent offers (they require either our cloud or user-run servers with
  keys).

**Negative / costs:**

- Embedding storage + server + scheduler in one binary means careful feature-gating via
  subcommands (binary bloat is bounded: axum + sqlx + chromiumoxide ≈ tens of
  MB — acceptable; `cargo build --no-default-features` provides a lean engine-only build
  for constrained targets).
- Windows browser-launch ergonomics are a known pain — the Phase 1 spike (roadmap) decides the native-Windows matrix cells under the support rule above;
  WSL2 documented as supported path meanwhile.
- Single shared SQLite for concurrent surfaces requires disciplined locking (specified
  in `../03-specs/data-model.md` §6); degradation paths defined for contention.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| Docker-only server | Contradicts local-first; friction where the wedge lives (agent dev laptops) |
| Library + separate server artifacts (Crawl4AI shape) | Two mental models; setup friction; the "engine embedded in SDK" path (launch `nyx serve` automatically) keeps one model |
| Electron desktop app for no-code | Second artifact + build chain; Studio-in-serve covers the need for v1; revisit later (brainstorm §D4) |
| Multiple specialized binaries (nyx-crawler, nyx-server…) | Violates "one engine, every surface" simplicity; shell subcommands are sufficient namespacing |

## References

- `../03-specs/architecture.md` §4 (deployment topologies), §5 (process model)
- `../03-specs/api-spec.md` §5 (CLI projection), §6 (SDK embedded launcher)
- ADR-0001 (Rust makes this possible), ADR-0005 (embedded SQLite default)
