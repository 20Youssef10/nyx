# Nyx — Product Vision

> The night crawler. A fully open-source web data engine for AI agents and data teams —
> local, self-hosted, and free forever.

---

## 1. The one-sentence pitch

**Nyx is the web data engine that does everything Firecrawl, Apify, Crawl4AI, Browser Use,
Browserbase, and Steel do — and it does it on your machine, in one Rust binary, under
Apache-2.0, with no accounts, no credits, and no ceilings.**

## 2. The problem in the market (from research, not opinion)

The competitive research (`../01-research/competitive-analysis.md`) documents six structural
gaps that repeat across every incumbent:

1. The best engine and the best platform are never the same product — and never free together.
2. Every "open" tier is crippled on purpose where self-hosters need it most (concurrency,
   stealth, sessions).
3. MCP servers are wrappers around human-oriented REST APIs, not native agent surfaces.
4. LLM-first extraction produces probabilistic data and retry billing; deterministic
   extraction lost the narrative.
5. No OSS product ships the platform tier (queues, schedules, datasets, monitors, webhooks,
   dashboard) as a self-hostable unit.
6. No-code users are orphans paying full metered price for a GUI over the same engines.

Nyx is designed as the direct answer to those six gaps, in one product.

## 3. Vision statement

> Every AI agent and data team will need to read, understand, and act on the web.
> Today that capability is rented by the page from a handful of metered APIs — or assembled
> painfully from raw libraries with none of the reliability.
>
> **Nyx makes world-class web access a local utility**: install one binary, get the full
> engine — crawl, scrape, extract, act — through a CLI, an API, an MCP server, SDKs, or a
> point-and-click dashboard. Free forever, self-hosted or offline, with the same reliability
> discipline as a commercial service (politeness, retries, content addressing, monitoring)
> and with the hard parts (stealth) available, clearly labeled, for those who choose them.
>
> We win by being *the engine the next generation of agents grow up on* — the default
> `nyx` on every developer's laptop, the dependency every agent framework bundles, the
> Docker service every self-hoster runs — the way Postgres owns its layer.

## 4. Positioning

| Axis | Incumbents | Nyx |
|---|---|---|
| Price | Credits/CSU/CU metered; $16–$999/mo entry | $0 — no meter anywhere |
| License | Primarily AGPL (Firecrawl) / closed (Apify, Browserbase) / Apache-2.0 (Crawl4AI), MIT (Browser Use) | Apache-2.0, single product |
| Form | Cloud API + limited OSS tier | One binary; `nyx` is the product, `nyx serve` scales it |
| Extraction | LLM-meters (Firecrawl `/agent`) | Deterministic-first, LLM optional BYO-key |
| Agent surface | MCP wrapper over REST | MCP co-equal surface, agent identity/scopes/budgets |
| Sessions | Cloud-only or paid add-on | Core primitive, self-hosted, CDP-interop |
| Platform tier | Apify only (closed) | Schedules/datasets/monitors/webhooks in OSS + dashboard |
| Stealth | Gated to paid clouds | Optional plugin, off by default, honest legal labeling |
| Performance | Node/Python | Rust core, <40 MB idle RSS for `nyx serve` (NFR-4; browsers accounted separately) |

**Tagline (locked 13 Dec 2026): "The night crawler."** — evokes the name, the domain, and the after-dark batch-crawl mental model. Alternatives considered and not selected: "See in the dark." / "One binary. The whole web." / "Crawl free." Wording may be A/B-tested at launch, but "The night crawler." is the default in all materials until launch data replaces it.

## 5. The five differentiators (in order of emphasis)

### 5.1 Agent-native, MCP-first (the wedge)

Nyx is built for agents the way Postgres is built for applications: identity, scoping,
budgets, streaming progress, typed errors, and tool-shaped operations are core primitives
(`data-model.md`: Principal, Scope, Budget). An agent gets its own principal, a page budget,
a scope token, and a sandboxed session — locally. MCP is generated from the same interface
definitions as REST and SDKs (ADR-0007), so the agent surface is never a lagging wrapper.

**Why it wins:** every incumbent retrofitted agents onto a human SaaS model (keys, credits,
concurrency tiers). Nyx's model fits agents natively, and it costs nothing to try.

### 5.2 Deterministic-first extraction (trust + cost)

The extraction ladder (`extraction-spec.md`): CSS/XPath → JSON-LD/schema.org → semantic
HTML/readability mapping → heuristic mapping → (optional, BYO-key) LLM strategies →
(optional) plugin strategies. Structured
output is schema-validated, reproducible, and free; LLM tokens are spent only where
determinism is impossible.

**Why it wins:** documented buyer regret over hallucinated fields and retry billing; cost
curves that punish volume pipelines; and auditability requirements that probabilistic
extraction cannot meet.

### 5.3 Rust engine + single binary (performance + distribution)

The whole engine — fetcher, CDP browser driver, crawl frontier, extraction, scheduler,
server, MCP — is one `nyx` executable (ADR-0001, ADR-0003). Runs on a laptop, in CI, in a
container, in a cluster (same binary, `--mode` flags). Memory footprint measured in MB, not
the 2GB+ Chromium-plus-runtime stacks documented for Python alternatives.

**Why it wins:** Spider proved Rust's performance story; we combine it with breadth and
zero-cost distribution that no Rust player currently has.

### 5.4 The full platform, self-hosted (the Apify gap)

Schedules (cron), job queues with retries/backoff, datasets with incremental append/dedup,
webhooks, monitors (change detection), persistent browser profiles, and a bundled web
dashboard ("Nyx Studio") for no-code operators — all in OSS, SQLite by default, Postgres/S3
for scale (ADR-0005).

**Why it wins:** this is the feature set Apify charges up to $999/mo for (plus CU metering),
and nobody else offers it as a self-hostable unit at any price.

### 5.5 Honest modularity (stealth, search, LLMs as plugins)

Stealth is an optional, off-by-default, separately-labelled plugin (`nyx-erebus`, ADR-0008; Phase 5/v2)
integrating proxies, patched runtimes, and CAPTCHA-solver adapters — the user's legal call.
Web search is a pluggable provider (SearXNG self-host or BYO API key). LLMs are BYO-key
strategies. The core engine stays clean, compliance-friendly, and honest about what it does.

**Why it wins:** enterprises get a clean core they can actually adopt; power users get the
hard 20% without a cloud bill; the project keeps a defensible legal posture.

## 6. Audiences and jobs-to-be-done (summary; full PRD in `product-spec.md`)

1. **Agent developers** (primary wedge): "My agent needs web access that's cheap, fast,
   honest, and scriptable locally." Concretely: MCP server on localhost; `nyx` CLI in PATH;
   SDK in Python or TypeScript; budgets so a runaway agent can't crawl the internet.
2. **Data/engineering teams**: "We need Firecrawl's output quality and Apify's platform
   discipline — inside our VPC, on our schedule, without per-page economics." Concretely:
   `nyx serve` + Postgres + cron schedules + dataset exports + webhooks + monitors.
3. **No-code/ops operators**: "I need to schedule a crawl and download a CSV without
   writing code or paying per page." Concretely: Nyx Studio — create a job in a form, watch
   the run, export the dataset. Local or on the team server. Free.

## 7. Naming and brand

- **Nyx** (Νύξ), primordial Greek goddess of the night: the crawler that sees in the dark.
  Short, pronounceable, unclaimed as a major product name in this space, and thematically
  perfect for "crawling after dark / at scale / where others can't see."
- **Voice:** technical, dry humor tolerated, zero marketing fluff. Say "we measure X faster
  on benchmark Y" only when NyxBench backs it.
- **Component naming convention** (Greek night-pantheon, used sparingly):
  - `nyx-erebus` — the stealth plugin (Erebus, primordial darkness, Nyx's consort).
  - Nyx Studio — the dashboard (a studio, where work happens after dark).
  - Everything else stays `nyx-*`/`nyx_` (plain engineering names beat cute names at scale).

## 8. Non-negotiable non-goals

These are as much a part of the vision as the features (echoed in every downstream doc):

1. **No monetization.** No paid tiers, no credits, no SaaS, no marketplace commissions, no
   "enterprise license." If sustainability is ever needed, the accepted channels are
   donations/sponsorship and community support — never feature gating. (ADR-0002.)
2. **No accounts, no telemetry, no phoning home.** The binary makes zero network calls to
   anything nyx-project-owned. Crash reports are opt-in files written locally.
3. **No scraping of paywalled or auth-walled content by default**; authenticated sessions
   are the user's own credentials, stored locally, encrypted.
4. **No circumvention in core.** Anti-bot evasion lives only in the clearly-labeled plugin,
   off by default, with an explicit disclaimer. The core crawler is polite by default.
5. **No lock-in.** Everything is exportable (SQLite files, JSONL datasets, HAR recordings,
   OpenAPI + MCP schemas). Deleting Nyx must never orphan your data.
6. **Not a hosted service.** The project does not run a shared cloud for third parties; the
   reference deployment is the user's own infrastructure.

## 9. Definition of "surpassing" (how we'll know we won)

Beating Firecrawl/Apify/Crawl4AI/Browser Use is defined by public, measurable conditions,
not vibes. Targets (all tracked in `testing-and-benchmarks.md` and `roadmap.md`):

1. **Extraction quality:** NyxBench markdown fidelity ≥ highest-scoring competitor on the
   same public corpus; deterministic extraction F1 ≥ 0.95 on the benchmark suite.
2. **Throughput:** pages/sec and MB RAM per page documented superior to Python-library and
   Node-API baselines on identical hardware.
3. **Coverage:** feature matrix superset of each competitor's OSS tier, and of the Apify
   platform tier, with none of the paywalls (the matrix lives in `product-spec.md`).
4. **Adoption:** the honest proxy — GitHub stars trajectory, SDK downloads, number of agent
   frameworks shipping Nyx as default web layer, self-host deployments in the wild.
5. **Trust:** reproducible builds, no telemetry, Apache-2.0, and benchmark results
   published with methodology and raw data.
