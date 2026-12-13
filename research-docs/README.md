# Nyx — Design Documentation Suite

> **Nyx** (Νύξ, Greek goddess of the night) is a fully open-source, agent-native web data engine.
> It crawls, scrapes, extracts, and acts on the web — locally or self-hosted — through one
> Rust binary, one HTTP API, one CLI, one MCP server, and SDKs.
> It exists to surpass Firecrawl, Apify, Crawl4AI, Browser Use, Browserbase, Steel, and Spider
> on quality and capability, while remaining **100% free, forever, with no monetisation**.

This repository of documents is the **complete technical research and planning package** for
building Nyx. No implementation exists yet — this suite is the blueprint that implementation
will follow.

---

## Documentation map

Read in this order for the full picture. Each document is self-contained and cross-referenced.

### 1. Research (what exists today, and why Nyx can win)

| Document | Contents |
|---|---|
| [`01-research/competitive-analysis.md`](01-research/competitive-analysis.md) | Deep analysis of Firecrawl, Apify, Crawl4AI, Browser Use, Browserbase, Steel, Stagehand, Spider, Bright Data, ZenRows, Oxylabs, Scrape.do, Skyvern, AgentQL, Scrapy, Crawlee. Features, pricing, architecture, strengths, weaknesses, dated figures with sources (re-verified against primary sources 13 Dec 2026; vendor/third-party claims labelled as such). |
| [`01-research/market-and-trends.md`](01-research/market-and-trends.md) | Market size and growth, the MCP / agent-ready shift, anti-bot arms race, legal landscape (hiQ, GDPR, robots.txt), and the six structural gaps Nyx exploits. |

### 2. Vision (what Nyx is)

| Document | Contents |
|---|---|
| [`02-vision/product-vision.md`](02-vision/product-vision.md) | Vision statement, positioning, the five differentiators, naming and brand, target personas, explicit non-goals (no SaaS, no billing, no marketplace fees). |
| [`02-vision/strategy-challenges.md`](02-vision/strategy-challenges.md) | Post-audit challenge brief: assumptions attacked, ranked proposals (offline reprocessing, elicitation gate, consent signals, teach-by-example, portable bundles, replay, drift doctor, differential fetching, web memory) with kill criteria. Proposal only — not yet adopted into specs. |
| [`02-vision/brainstorm.md`](02-vision/brainstorm.md) | The full working brainstorm: every option considered for product form, engine, storage, plugin runtime, stealth posture — with what was rejected and why. |

### 3. Specifications (how it works)

| Document | Contents |
|---|---|
| [`03-specs/product-spec.md`](03-specs/product-spec.md) | Product requirements: personas, use cases, feature matrix vs. every competitor, v1/v2 feature scope, success metrics, non-goals. |
| [`03-specs/architecture.md`](03-specs/architecture.md) | System architecture: crates, processes, data flow, deployment topologies (local, single-node self-host, cluster), sequence diagrams, scaling model. |
| [`03-specs/api-spec.md`](03-specs/api-spec.md) | The HTTP API, MCP tool surface, CLI commands, SDK shapes, error model, pagination, streaming, idempotency, and versioning policy. |
| [`03-specs/data-model.md`](03-specs/data-model.md) | Entities (runs, pages, snapshots, datasets, sessions, profiles, schedules, monitors, principals, plugins), storage schemas, content addressing. |
| [`03-specs/extraction-spec.md`](03-specs/extraction-spec.md) | The page-to-markdown pipeline, LLM-free structured extraction, LLM strategies (bring-your-own-key), chunking, content filtering, change detection. |
| [`03-specs/browser-sessions-spec.md`](03-specs/browser-sessions-spec.md) | Browser session lifecycle, action language, persistent profiles, live view, human-in-the-loop, recording, and agent harness. |

### 4. Architecture Decision Records

`04-adrs/` — ten ADRs in MADR format, each capturing context, decision, consequences, and
rejected alternatives:

| ADR | Decision |
|---|---|
| [0001](04-adrs/0001-rust-engine-core.md) | Rust for the entire engine and control plane |
| [0002](04-adrs/0002-license-apache-2.md) | Apache-2.0 license, no CLA-driven dual-licensing, no monetization |
| [0003](04-adrs/0003-local-first-single-binary.md) | Local-first: one binary embeds engine, API, MCP, storage |
| [0004](04-adrs/0004-browser-engine-cdp.md) | Drive Chromium over raw CDP; no Node/Playwright runtime dependency |
| [0005](04-adrs/0005-storage-sqlite-first.md) | SQLite as default storage; Postgres/S3 backends for scale |
| [0006](04-adrs/0006-extraction-llm-free-first.md) | LLM-free extraction is the default; LLM is a pluggable strategy |
| [0007](04-adrs/0007-mcp-first.md) | MCP is a first-class, co-equal API surface (not a wrapper) |
| [0008](04-adrs/0008-stealth-optional-plugin.md) | Stealth ships as an optional, off-by-default plugin |
| [0009](04-adrs/0009-wasm-plugins.md) | WASM Component Model plugin runtime (actors without Docker) |
| [0010](04-adrs/0010-monorepo.md) | Single monorepo: engine, API, CLI, MCP, SDKs, UI, deploy |

### 5. Engineering (how we build it)

| Document | Contents |
|---|---|
| [`05-engineering/repo-structure.md`](05-engineering/repo-structure.md) | Full monorepo layout, crate responsibilities, naming conventions, CI pipeline. |
| [`05-engineering/security-and-compliance.md`](05-engineering/security-and-compliance.md) | Threat model, SSRF guards, sandboxing, agent scoping, credentials, PII policy, robots.txt policy, legal posture. |
| [`05-engineering/testing-and-benchmarks.md`](05-engineering/testing-and-benchmarks.md) | Test pyramid, fixture corpus, and **NyxBench** — the public benchmark suite that proves superiority claims. |

### 6. Delivery (how it gets out)

| Document | Contents |
|---|---|
| [`06-delivery/roadmap.md`](06-delivery/roadmap.md) | Six phases from foundation to ecosystem, with exit criteria per phase. No dates — quality-first. |
| [`06-delivery/risks.md`](06-delivery/risks.md) | Risk register: technical, legal, community, competitive — with mitigations. |

---

## Nyx in one paragraph

Nyx is a **Rust-native, Apache-2.0, self-hostable web data engine** that gives AI agents and
data teams one local tool for the entire job: fetch, render, crawl politely, convert pages to
clean LLM-ready Markdown, extract structured JSON deterministically (with optional
bring-your-own-key LLM strategies), run browser sessions with actions and persistent profiles,
schedule recurring jobs, monitor pages for change, and do it all from a CLI, an HTTP API, an
MCP server, SDKs, or a bundled point-and-click dashboard — with zero paid tiers, zero accounts,
and zero telemetry. Stealth/anti-detection support ships as a separate, clearly-labeled,
off-by-default plugin (Phase 5/v2) so the core remains compliance-friendly while power users opt in.

## Principles (referenced throughout the suite)

1. **Local-first.** Everything works offline on one machine after the one-time first-run browser download; no Nyx-operated hosts are ever contacted. `nyx` alone is a complete product.
2. **Free forever.** Apache-2.0, no accounts, no credits, no rate limits imposed by us, no upsell.
3. **Agent-native.** MCP is a first-class surface; agents get identity, scopes, budgets, and sandboxed sessions.
4. **Deterministic by default.** Extraction is LLM-free first; LLMs are opt-in strategies with user-owned keys.
5. **Polite by default.** robots.txt honored, per-host rate limits, conditional requests — with explicit override knobs for authorised use.
6. **One engine, every surface.** CLI, REST, MCP, SDKs, and the dashboard all drive the same core.
7. **Benchmarked in public.** Claims of superiority are only made when NyxBench results back them.

---

*This suite is a living document set. ADRs are **Proposed** until Accepted at the Phase 0 exit gate; thereafter they are superseded only via RFC. The roadmap may be resequenced.
The vision and principles above are the stable contract.*
