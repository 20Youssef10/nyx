# Nyx — Roadmap

> Phased, quality-first (owner's call: no dates, no deadline pressure). Each phase has a
> hard **exit criteria** list; a phase ends when its criteria are met, not when a date
> passes. Phases overlap where safe (docs/bench always run). The v1/v2 FR mapping from
> `../03-specs/product-spec.md` §8 is the authoritative scope ledger.

---

## Phase 0 — Foundation (repo & contracts)

**Goal:** the monorepo exists, builds, tests, and Spike S2 (interface projection) has proven the five-surface mechanism on two representative ops, and the ten ADRs have been Accepted or amended — the interface contracts are frozen enough to build against.

- Cargo workspace + crates skeleton with dependency direction rules enforced (lint job).
- `nyx-iface` first cut: op set for scrape/crawl/map/extract/job/session (types +
  schemars schemas) + **Spike S2 projection** (rmcp locked; one utoipa-rendered OpenAPI source with schemars-equivalence contract tests; hand-written axum/rmcp/clap adapters; pinned SDK generator). If S2 fails, Phase 0 is re-planned — five surfaces are not built on an unproven generator.
- CI full matrix (repo-structure §CI) + reproducible build skeleton + SECURITY/CONTRIBUTING
  docs + Apache-2.0 + DCO (ADR-0002).
- Fixture server v0 (static pages + 2 JS apps) + golden test harness wired.
- **Planning-suite docs become `docs/` seeds** (this suite) + public RFC process for
  ADR-level changes.

**Exit criteria:** green CI from empty-implementation stubs; golden harness proves
byte-determinism on a toy artefact; `just gen` clean gate works (committed OpenAPI/MCP/SDK artefacts); Spike S2 exit criteria met (a one-file op change propagates mechanically to all five surfaces, incl. one SSE op and one binary artefact); ADR-0001..0010 reviewed and marked **Accepted** or superseded; trademark check done
(launch checklist item from brainstorm §16).

## Phase 1 — Core engine (the "surpasses in scraping and crawling" phase)

**Goal:** Nyx v0.1 is the best local URL→Markdown and site-crawler that exists, free or
paid.

- `nyx-fetch`: pooling, robots.txt, conditional GET, retries, SSRF guard, size guards,
  politeness governor.
- `nyx-render`: `BrowserRuntime` capability trait + Chromium/CDP reference adapter (launch/attach, contexts, actions v0 navigate/click/fill/wait_for/
  screenshot), context recycling); **Spike S1** (storage/execution ownership — `serve`+stdio+CLI on one DB, `kill -9` mid-crawl; exit: zero double-fired schedules, zero duplicate dataset items, bounded `SQLITE_BUSY`) and **Spike S3** (CDP capability inventory + profile-model decision + live-view transport incl. screencast ack flow) as Phase 1 entry gates; render-path filtering proxy enforcing SSRF policy on all Chromium traffic.
- `nyx-crawl`: frontier, canonicalization, SimHash dedup, strategies (full/sitemap/
  batch/map), resume; canonicalisation/SimHash-input/robots-mechanics appendix (`data-model.md` §4 item 5) implemented as written.
- `nyx-extract` v0: sanitize → readability → markdown (links modes, tables, code) +
  metadata; extraction ladder v0 (css/xpath + jsonld); token estimates.
- `nyx-store` v0: SQLite + blobs + snapshots/artefacts + GC reference schema (page/snapshot refs, pins, two-phase sweep) + durable `job_events` + lease/fencing claims in all backends.
- CLI: `scrape`, `crawl`, `map`, `doctor`, `config`, embedded engine + first-run
  browser bootstrap.
- NyxBench v0 runs nightly: markdown fidelity + throughput floors wired as release
  gates (testing doc §6).

**Exit criteria (measurable):**
1. Golden corpus fidelity ≥ Crawl4AI's OSS output on the same corpus (measured, both
   pinned versions).
2. Throughput ≥ 40 pages/s HTTP-path on the bench host (NFR-3) with leak-free 1h run.
3. 100k-page fixture crawl completes, resumes after `kill -9` with zero duplicate
   dataset items.
4. `nyx scrape https://any-docs-site` works end-to-end on macOS + Linux (x86_64/arm64 CI cells) + WSL2 on a
   clean machine in < 5 minutes from download; native-Windows cells are declared supported-or-experimental from spike evidence, never by assertion.
5. Render-path SSRF adversarial pack green (subresource/redirect/worker/WebSocket vectors); Spike S1/S3 decisions recorded; render-heuristic/settle thresholds (Spike S4) measured on the fixture corpus; memory profile (Spike S5 — DOM vs streaming curves per size class) published and the NFR-5 numeric target set from it.

## Phase 2 — Platform & surfaces (the "Apify feature set, local" phase)

**Goal:** v0.2 = jobs/schedules/datasets/monitors/webhooks + REST + MCP + SDKs + Studio v0.

- `nyx-jobs` + `nyx-auth` + `nyx-monitors` (per specs), incl. the durable `job_events` log and the scheduler lease (only `serve` fires schedules).
- `nyx-server` (REST + SSE + OpenAPI gen + metrics) and `nyx-mcp` (stdio + streamable
  HTTP) — projections live; **Postgres/S3 backends land here** behind the storage trait (cluster workers stay Phase 4).
- Python + TS SDKs (generated, contract-tested) incl. embedded launcher.
- Studio v0: runs viewer, dataset browser + CSV export, schedule form editor, monitor
  list (the no-code persona's first hour).
- Webhooks (HTTPS via API; owner-local file/command handlers in config only) + diff events.

**Exit criteria:**
1. U11 (no-code use case) completed by a non-developer in a usability test: form →
   scheduled crawl → CSV download, < 10 minutes, zero terminal usage.
2. MCP agent-loop scenario pack green (task success ≥ 90%, tokens-per-task below
   budget, budget stops a runaway loop cleanly).
3. Same job submitted via CLI/REST/MCP/SDK/Studio — identical results and one audit
   trail (the co-equal surfaces contract).

## Phase 3 — Sessions & the agent wedge (the "Browser Use/Stagehand, deterministic" phase)

**Goal:** v0.3/v1.0-rc: browser sessions, action language, profiles, live view, indexed
element API; extraction ladder complete (semantic + heuristic + recipes).

- Full action language + action results/element dumps; script YAML; recording → script.
- Profiles + vault v0 (passphrase-sealed) + session TTL/crash-replay; live view (Studio) + HITL. (CLI `session watch` moves to v1.1.)
- Ladder completion: semantic mapping, heuristic template learning, recipe
  export/import; `plugin:<id>` strategy slot as an **internal trait only** (`nyx-plugin-api` types; no external WASM runtime in v1 — FR-43b/Phase 5; the earlier "if ready, otherwise Phase 4" conditional is deleted, and v1.0 exit does not depend on wasmtime);
  recipe learning as a separate meta-operation (frozen snapshot set → versioned recipe; §extraction-spec determinism split).
- LLM strategy + `answer` (BYO endpoint incl. Ollama) with `llm_usage` budgets.

**Exit criteria:**
1. Deterministic extraction F1 ≥ 0.95 on the 60-target suite with zero invented fields.
2. Session soak: 24h with context recycling, leak budgets held, crash-replay verified.
3. Golden determinism holds for render-path artefacts **given identical snapshot bytes**, across pinned Chromium versions.
4. The 30-second demo ships: `pip install nyx` → Claude Code + Nyx stdio MCP → agent
   answers a question about a docs site with citations. Recorded, reproducible on a
   clean machine.

**→ This is v1.0.** Public launch (see GTM below) happens when Phase 3 exit criteria
hold, not before.

## Phase 4 — Scale & operations (the "team server" phase)

**Goal:** v2.0: cluster mode (Postgres/S3 backends already landed in Phase 2), PDF parsing (FR-8), observability polish, admin features.

- Cluster design first (frontier table, batch leases, heartbeats, fencing — currently undesigned), then implementation with migration tooling; PDF parsing (FR-8); cluster
  (`--mode cluster/worker`, PG leases); compose reference deployment (official quickstart; Helm chart community-maintained unless enterprise demand justifies official support).
- Principals UI (Studio admin), audit export, retention policies UI; Prometheus
  dashboards; `nyx studio` multi-instance profiles.
- CDP attach-endpoint compatibility (FR-9 reframed): Playwright/Puppeteer `connectOverCDP` against Nyx sessions, lower-fidelity subset documented via a 10-script corpus spike (contexts/popups/downloads) before any "drop-in" language is used.
- SDK releases cadence + docs site GA (self-hosting guide, plugin authoring guide).

**Exit criteria:** 3-worker cluster crawl on 1M-page fixture corpus, linear-ish scaling,
zero double-processing (lease/idempotency proofs); ops runbook exercised end-to-end
(backup, restore, upgrade, rollback).

## Phase 5 — Ecosystem (the "community moat" phase)

**Goal:** v2.x: plugins GA (FR-43b), `nyx-erebus` sidecar v0, search adapters, optional plugin/recipe index.

- WASM plugin runtime GA: Rust templates first, Python/JS templates in the GA matrix, Go template experimental until capability tests pass; single pinned WASI snapshot; capability/deny + signing tests; example
  plugins shipped; community plugin index **operated by the project** (read-only, hash-/signature-pinned, publisher-key registry).
- `nyx-erebus` sidecar v0: proxy routing + patched-runtime adapter + CAPTCHA-solver adapters/BYO solver account (scope-disciplined first
  cut per ADR-0008), shipped as a separate native artefact **after the counsel-review gate**; docs state plainly that the disclaimer communicates risk and does not transfer it.
- Search provider adapters (SearXNG self-host first; BYO keys for Brave/Tavily/SERP).
- NyxBench stealth-ethics suite (own/consenting infra only); benchmark publication
  cadence monthly.

**Exit criteria:** a third-party plugin by a non-core contributor ships from a public git repo (hash-/signature-pinned) and passes the capability suite;
≥5 external plugins within 6 months (product metric); stealth plugin used by X pilot
users with zero legal-complaint backlog (the honest metric for a dual-use tool).

## Ongoing tracks (cross-phase)

| Track | Cadence | Notes |
|---|---|---|
| NyxBench publication | monthly | results + methodology; competitor OSS tiers on same hardware |
| Security reviews | per phase exit | threat-model deltas; adversarial packs extended |
| Docs & DX | weekly | the "time-to-first-markdown" metric is tracked per persona |
| Community | continuous | issue triage SLAs in GOVERNANCE; RFC process for ADR-level changes |

## GTM note (OSS-viral motion, from owner's answers)

Launch sequence at v1.0 (Phase 3 exit): benchmark report day (NyxBench vs Crawl4AI/
Firecrawl-OSS/Crawlee/Browser-Use OSS, methodology-published), "30-second local MCP"
demo video, HN/Reddit/X launch posts, agent-CLI integrations (Claude Code skill, docs
for Cursor/Codex workflows), and the honest README that states what Nyx does *not* do
(stealth off by default, no cloud, no accounts). Growth loops: benchmark freshness
(monthly), plugin ecosystem, agent-framework integrations. Everything else is the
roadmap above: **the launch plan is irrelevant unless the exit criteria held.**

## Explicit non-milestones

- No hosted service, no paid tier, no marketplace take-rate (vision §8, ADR-0002) —
  these are non-goals at every phase, not deferred features.
- No "rewrite in X" detours; language decisions are closed (ADR-0001) unless a
  phase-exit review proves a hard blocker.
- No chasing the anti-bot arms race into core (ADR-0008) regardless of community
  pressure; the plugin is the pressure valve.
