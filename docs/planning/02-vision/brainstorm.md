# Nyx — The Full Brainstorm

> This is the working ideation session that produced the design. It records the option space
> considered and the reasoning that collapsed it into the architecture we now specify. Kept
> deliberately honest: rejected options are as important as chosen ones. Decisions are
> formalized in `04-adrs/`.

---

## 0. Frame

**The assignment:** build "Nyx" to compete with and surpass Firecrawl, Apify, Crawl4AI,
Browser Use (and the wider field: Browserbase, Steel, Stagehand, Spider, Bright Data...).
Constraints set by the owner:

- Fully open source; no monetization.
- Must surpass specifically in **web scraping and crawling**.
- Must work **locally or self-hosted** (no hosted SaaS of our own).
- **Monorepo** containing engine, API, CLI, SDK, MCP, etc.
- Research-first: no implementation yet.

From the competitive research, the six structural gaps (see
`../01-research/competitive-analysis.md` Part 3) are the attack surface. The brainstorm below
walks the decisions in dependency order.

---

## 1. Decision A — What *is* Nyx? (product form)

Options considered:

| Option | Precedent | Why rejected/accepted |
|---|---|---|
| A1. Closed SaaS platform | Apify, ScraperAPI | Violates "fully open, no monetization" — dead on arrival. |
| A2. OSS library only (crawl/extract) | Crawl4AI pre-cloud, Crawlee | Not enough to "surpass Apify" — no platform tier, no sessions, no ops surface. |
| A3. OSS engine + paid cloud | Firecrawl, Crawl4AI 2026, Spider | The standard playbook — but requires running a cloud and billing; owner ruled out monetization. The cloud side also poisons trust in the OSS tier (it always ends up crippled). |
| A4. OSS **self-hostable platform**: engine + server + CLI + MCP + SDKs + dashboard | (nobody — the gap) | **Chosen.** The platform Apify charges for, the engine Firecrawl meters, and the agent runtime Browser Use gates — all one Apache-2.0 product that runs from a laptop. |
| A5. Marketplace of third-party actors | Apify Store | Ecosystem play requires revenue share + moderation ops to be viable; without monetization it's just a plugin directory — which we get anyway via WASM plugins. |

**Outcome:** A4. Nyx = a self-hostable, agent-native web data engine with a platform tier.
Optionally note A3 as an explicitly rejected future: if a hosted offering ever appears, it
must live under a separate org/brand so the OSS core keeps zero-monetary-incentive purity.

## 2. Decision B — Where to win first (wedge)

Candidate wedges:

- **B1. Extraction quality** (beat Firecrawl's markdown) — strong, but Crawl4AI already
  fights that fight well; hard to visually differentiate.
- **B2. Raw performance** (Spider's lane) — provable via benchmarks, but performance alone
  is a niche; Spider exists and doesn't have breadth.
- **B3. Agent-native runtime** (MCP-first, identity, budgets, sandboxed sessions) — the
  timing is perfect (MCP just became the standard, everyone else wraps REST), and it
  composes with B1+B2 rather than competing with them.
- **B4. Platform breadth** (Apify's lane) — decisive vs. Apify, but undifferentiated as an
  opening message; it's the *body* of the product, not the wedge.

**Outcome:** **B3 as wedge, B1+B2 as proof points, B4 as the moat that compounds over time.**
Narrative: "the engine agents grow up on" → proves itself in extraction/perf benchmarks →
becomes the platform teams self-host.

## 3. Decision C — Engine language & runtime

Options:

| Option | Pros | Cons |
|---|---|---|
| C1. TypeScript/Node core (Firecrawl) | Playwright-native, hiring pool, npm SDKs in same lang | Memory/throughput ceiling; runtime dependency graph; per-scrape cost floor; "just another Node scraper" positioning |
| C2. Python core (Crawl4AI, Browser Use) | ML ecosystem, OSS scraper culture | GIL + interpreter overhead at scale; packaging (browser setup) is the #1 complaint in that world; opposite of the performance wedge |
| C3. Go core | Concurrency, single binary | Browser automation story weaker; extraction/NLP ecosystem weaker than Rust's trajectory |
| C4. **Rust core, Python/TS as SDKs only** (Spider's lane, extended) | Proven throughput story (Spider's public data); true single binary incl. HTTP server; CDP drivers mature (chromiumoxide); memory footprint; "engine" credibility | Slower to build; smaller contributor pool than TS/Python — mitigated by making SDKs the primary *interface* most users touch |
| C5. Rust engine + Node control plane (hybrid) | Playwright interop | Two runtimes to ship/secure/version — breaks single-binary purity; CDP-direct covers the need |

**Outcome:** **C4.** Rust owns everything on the hot path (fetch, render, crawl, extract,
store, serve, MCP, CLI). Python and TypeScript exist only as client SDKs against the API/MCP
— chosen deliberately so the project's *contributor* surface is small and expert, while the
*user* surface stays in the languages agents already speak. Formalized in ADR-0001; CDP
decision in ADR-0004.

## 4. Decision D — Distribution shape ("how do you run it?")

- D1. Docker-only server → friction for laptop crowd; "works on my machine" matters to the
  no-account ethos.
- D2. Library-only → forces everyone to write glue; no ops surface.
- D3. **Single binary, multi-personality CLI** → chosen. One executable:
  - `nyx scrape|crawl|extract|map|session|job ...` — direct imperative commands
    (engine embedded, SQLite by default, zero config).
  - `nyx serve` — long-lived API + dashboard + scheduler + webhooks (still one binary;
    SQLite default, Postgres optional).
  - `nyx mcp` — stdio MCP server for local agents (engine embedded).
  - `nyx mcp --http` — streamable-HTTP MCP (for remote/self-hosted agents).
  - `nyx studio` — open the dashboard (served by `nyx serve`).
- D4. Desktop app (Electron) — considered for the no-code audience; rejected for v1 (cost of
  a second app), replaced by the dashboard-in-`serve`. Revisit if no-code adoption explodes.

**Outcome:** D3 (with D4 deferred). Local-first, ADR-0003.

## 5. Decision E — Storage

- E1. Files only (JSONL on disk) — fine for scraping, terrible for jobs/schedules/queries.
- E2. Embedded SQLite default + pluggable Postgres/S3 for cluster mode — chosen. Zero-config
  locally (`~/.nyx/nyx.db` + `~/.nyx/blobs/`), one config flip for Postgres+S3 in self-host
  clusters. Content-addressed blobs (sha256) make caching, dedup, and diffing (monitors)
  natural. ADR-0005.
- E3. Postgres-only — forces infra before first crawl; kills laptop UX.
- E4. ClickHouse for datasets — attractive for analytics-scale, but an ops burden; document
  as a future dataset backend behind the same trait, not v1.

## 6. Decision F — Browser automation substrate

- F1. Node + Playwright as a sidecar service (the Firecrawl pattern) — rejected: two
  runtimes, cold starts, and a Node dependency tree we don't control.
- F2. **Raw CDP over WebSocket from Rust** (chromiumoxide-style) — chosen. We speak the
  protocol Chromium speaks: launch or attach (works with external/remote browsers, which also
  makes Steel-style remote sessions and existing fleets interop for free), manage contexts,
  profiles, HAR capture, interception. ADR-0004.
- F3. chromedp (Go) / puppeteer protocols — moot given C4.
- F4. WebKit/Firefox engines — kept as *pluggable browser runtimes* behind a protocol-agnostic capability trait (**any engine**: Chromium via CDP; Firefox/WebKit via WebDriver BiDi adapters; other drivers out-of-process — not a CDP dialect; camoufox's Firefox base becomes relevant inside the stealth plugin); not v1
  core.
- F5. HTTP-first with optional render: crawl starts with plain HTTP (fast, cheap, politeness
  friendly); renders only when needed (JS detected, options requested). This is Spider's
  "plain HTTP + chrome feature" insight and Crawl4AI's known behavior — adopted as the
  default crawl strategy in `crawler` design.

## 7. Decision G — Extraction philosophy

- G1. LLM-first (Firecrawl `/agent` direction) — probabilistic outputs, token cost, retry
  billing; documented regret. Rejected as default.
- G2. LLM-only-but-BYO-key — still non-deterministic for structured records. Rejected as
  default.
- G3. **Deterministic-first ladder + optional BYO-key LLM strategies** — chosen. Ladder:
  CSS/XPath selectors → semantic HTML (readability, main-content detection) → JSON-LD/
  schema.org microdata → heuristic mapping (label-text affinity) → LLM strategy (opt-in,
  any OpenAI-compatible endpoint incl. Ollama). Every strategy emits the same validated
  schema objects; provenance recorded (which strategy, which selector, which node).
  ADR-0006; full detail in `extraction-spec.md`.
- G4. Include clustering/semantic chunking (Crawl4AI-style) — yes, as pipeline stages, LLM
  usage optional (embeddings via BYO endpoint or local miniLM).

## 8. Decision H — Agent/programmatic surface

- H1. REST only + wrappers — the incumbent pattern; rejected (agents are the wedge).
- H2. **MCP co-equal from day one** — chosen. Interface definitions (Rust types) generate:
  REST handlers, MCP tools (stdio + streamable HTTP), CLI subcommands, and SDK method
  shapes. Agent identity = Principal + scopes + budgets in the data model. ADR-0007.
- H3. GraphQL — rejected (agents don't need it; operational cost).
- H4. WebSocket streaming — SSE chosen for job events/progress (simpler, HTTP-native,
  MCP-compatible via streamable HTTP transport later).
- H5. Skills/CLI-first for agent CLIs (Claude Code etc.) — adopted as a distribution
  trick: ship an official "nyx skill" package (docs+scripts for agent CLIs), mirroring the
  emerging ecosystem pattern (Firecrawl/Crawl4AI ship such packages).

## 9. Decision I — Stealth posture

- I1. Built-in full stealth — maximal capability, legal/positional liability on the whole
  project; kills "enterprise-adoptable core".
- I2. No stealth ever — forfeits the hard 20% of real-world crawling (many *legitimate*
  authorized/own-site or research scenarios need anti-detection testing); users would bolt
  on nodriver themselves with zero guardrails.
- I3. **Optional plugin, off by default, honest labeling** — chosen. `nyx-erebus`:
  proxy routing (any provider), patched-browser runtimes, fingerprint consistency manager,
  CAPTCHA-solver adapters. Separate crate/feature-flag, docs page with a plain-language
  legal disclaimer, disabled in default builds, `--allow-stealth` acknowledgment in config.
  ADR-0008.

## 10. Decision J — Plugin/extension runtime (the "actors" question)

- J1. Docker actors (Apify model) — heavy, needs registry infra, ops burden; wrong for a
  laptop product.
- J2. Lua/Javascript embeds — scripting ease, but sandbox/security/dependency story is
  mediocre; JS-in-Rust via QuickJS/boa is fast enough only for small scripts.
- J3. **WASM Component Model plugins (wasmtime)** — chosen. Deterministic, sandboxed,
  language-agnostic with tiered maturity (Rust first-class; Python via `componentize-py`; JS/TS via `jco`; Go via TinyGo/`componentize-go` only), millisecond
  instantiation, capability-scoped (no network/filesystem unless granted), and versioned by
  content hash. This is "actors without Docker" and answers Apify's model directly.
  ADR-0009.
- J4. Out-of-process sidecars over gRPC — fallback pattern for plugins that *must* run
  native code (e.g., driving a patched browser); kept as an extension point of the same
  plugin interface.

## 11. Decision K — Monorepo shape

- K1. Multi-repos (engine, server, sdks separate) — cross-cutting changes split across PRs
  everywhere; version drift between engine and SDKs; owner explicitly asked for a monorepo.
- K2. **Single monorepo**: cargo workspace (engine crates) + `sdks/` (python/ts, each
  versioned in lockstep) + `ui/` (dashboard) + `deploy/` (compose, k8s, nix) + `docs/` +
  `plugins/` (examples + `nyx-erebus`). Cross-language atomic PRs, one issue tracker, one
  release train (nyx vX.Y.Z tags everything; crates publish from CI). ADR-0010 and
  `../05-engineering/repo-structure.md`.

## 12. Decision L — Scheduling/queue architecture

- L1. In-process scheduler only (tokio cron in the serve process) — fine for single node;
  chosen as the *default* mode.
- L2. Redis-backed queue + separate workers — the scale-out mode; chosen as optional
  (`--mode cluster`, Postgres for state) — same binary, same API, no recompile.
- L3. Kubernetes-native jobs — compose of L2 + k8s manifests; documented, not core logic.

## 13. Decision M — The name and the mythos

- M1. Neutral names ("WebForge", "CrawlKit") — forgettable; naming collisions abound.
- M2. **Nyx** — chosen by the owner; ratified with meaning: goddess of night, mother of
  Hypnos/Thanatos/the Moirai — the engine that sees in the dark; night = when batch crawls
  run. Sub-branding kept restrained (Erebus for the stealth plugin; Studio for the
  dashboard). Verified conflicts: "Nyx" used in unrelated security products — ours is
  `nyx` (lowercase, the crawler); trademark search is a **Phase 0 exit criterion**, not a
  blocker for planning docs.

## 14. Decision N — What we explicitly do NOT build (v1+v2)

- No web-index/search-engine of our own (search = pluggable provider adapter).
- No data marketplace / data-provider library (Alexandria-like) — out of scope for a pure
  engine; revisit only if community contributes curated connector plugins (they'd be WASM
  plugins like everything else).
- No cloud, no accounts, no billing, no telemetry (repeated from vision — it is a design
  input here: every subsystem must function with zero network calls to any
  nyx-project-controlled host).
- No anti-bot arms race in core: we do not ship CAPTCHA solving in the default build, ever;
  it exists only as plugin adapters the user enables and takes responsibility for.

## 15. The synthesis sketch (pre-architecture)

One picture, pre-formalization:

```
            ┌──────────────── nyx (single binary) ────────────────┐
            │  CLI    HTTP API    MCP (stdio/http)    Studio      │  surfaces
            │      └──────────── interface layer ────────────┘     │
            │  scheduler/jobs   webhooks   monitors   principals   │  platform
            │      └────────── engine services ─────────────┘      │
            │  fetch   render(CDP)   crawl-frontier   extract      │  engine
            │  storage(SQLite/PG/S3)   plugin-runtime(WASM)       │
            └── optional: nyx-erebus stealth plugin / LLM BYO ────┘
```

The next document (`../03-specs/architecture.md`) formalizes exactly this into crates,
processes, protocols, and deployment topologies.

## 16. Open questions deliberately deferred

1. Windows browser-launch ergonomics (known pain for CDP-from-Rust) — engineering spike in
   Phase 1, not a planning risk.
2. Whether the dashboard (Studio) becomes a Tauri desktop app later — decided by no-code
   adoption data post-v1 (D4 above).
3. Dataset analytics backend (ClickHouse) — behind the storage trait when volume justifies.
4. Whether to publish an official "nyx-cloud reference deployment" chart — we ship helm
   charts regardless; question is only about community support burden.
5. Trademark search + repo publication naming — launch checklist (`roadmap.md` Phase 0).
