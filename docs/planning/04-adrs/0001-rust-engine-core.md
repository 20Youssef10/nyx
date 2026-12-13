# ADR-0001: Rust for the engine and the entire control plane

- **Status:** Accepted (13 Dec 2026, Phase 0 gate — S2 green on CI, run 49159276378)
- **Date:** 2026-12
- **Deciders:** Nyx project owner + planning suite

## Context

Nyx must surpass incumbents across four dimensions at once: extraction quality, throughput,
self-hostability, and agent ergonomics. The incumbent field demonstrates the language
tradeoffs directly (research in `../01-research/competitive-analysis.md`):

- Firecrawl (TypeScript/Node + Playwright): best DX and integration breadth, but a
  Node runtime dependency graph, per-page cost floor, and concurrency ceilings.
- Crawl4AI / Browser Use (Python): excellent iteration speed and ML adjacency, but
  documented complaints about Python-only ecosystems, memory footprint (Chromium +
  interpreter per worker), and packaging friction (`crawl4ai-setup` exists to fix
  exactly this).
- Spider (Rust) reports — in its own vendor-run, Spider-designed benchmark (99.9% success on 1,000 URLs, Feb 2026; competitors not run like-for-like — see `competitive-analysis.md`) — that a Rust crawler achieves
  throughput/memory advantages and published benchmarks to that effect — but ships
  only a narrow surface behind a paid cloud.
- Apify (platform) proves platform value but is closed; nothing in the field is a
  full-platform, Rust, Apache-2.0 product.

The owner's constraints: pure open source, no monetization, local or self-hosted only,
monorepo. Nothing in the field is a full-platform, Rust, Apache-2.0 product.

## Decision

**The entire engine and control plane is written in Rust**: fetch, CDP rendering, crawl
orchestration, extraction, storage, scheduler, HTTP server, MCP server, and CLI are Rust
crates compiled into one binary. Python and TypeScript exist **only as client SDKs** over
the REST/MCP surfaces; they never host business logic.

Additionally:

- Hot-path parsing follows the two-path rule (`extraction-spec.md` §2.5): streaming HTML rewriting (lol_html 3.x) for very large pages, DOM work
  (scraper/quick-xml) bounded by page-size guards (path thresholds finalised by Spike S5, Phase 1).
- The async runtime is tokio; browser driving is CDP over WebSocket (ADR-0004).
- The Rust contributor pool is smaller than TS/Python — mitigated by (a) keeping the
  SDKs as the primary user interface, (b) WASM plugins (ADR-0009, v2/Phase 5 following the v1 internal `plugin:<id>` slot) letting the community
  extend in any language, and (c) exhaustive `nyx-iface` type definitions that make
  Rust surface code mechanical.

## Consequences

**Positive:**

- One true default single binary (with embedded SQLite, HTTP server, MCP) — impossible to
  replicate cleanly in Python/Node without runtime dependencies (the browser runtime
  and the optional erebus sidecar are external by design — ADR-0003/0004/0008).
- Performance and memory claims become defensible (Spider's precedent says they are
  real); NyxBench gates them rather than marketing them.
- Determinism: byte-identical output artifacts are natural in a controlled Rust pure
  pipeline (NFR-8: same snapshot + options incl. recipe/plugin hashes + pipeline
  version + deterministic strategy; LLM and heuristic-learning paths are labelled and
  excluded), which is the backbone of benchmark credibility.
- A small, expert core team can maintain a large surface — matches the seed-team reality.

**Negative / risks:**

- Slower initial build than a Python/TS prototype; extraction/ML research is harder in
  Rust. Mitigation: the LLM/embedding calls are network calls (BYO endpoints), not local
  model hosting; local ONNX runtime is an optional feature, not core.
- Hiring pool: accepted trade, offset by the SDK/plugin extension surface.
- Browser-ecosystem churn: mitigated by ADR-0004 (engine-agnostic `BrowserRuntime` trait, with Chromium/CDP
as the v1 reference adapter) rather than binding to a
  wrapper library's release cycle. The chosen CDP crate (chromiumoxide 0.9.x) is pre-1.0 and was quiet Apr–Dec 2026 after a Feb 2026 revival — pin exactly and budget to vendor/fork (ADR-0004).

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| TypeScript core (Firecrawl path) | No single-binary purity; runtime dependency graph; performance ceiling; would concede the performance wedge to Spider-class engines |
| Python core (Crawl4AI path) | GIL/interpreter overhead; packaging pain (browser setup); concedes the performance/cost quadrant; SDK-only Python keeps the language for users |
| Go core | Viable, but weaker browser-automation story (chromedp) and weaker extraction ecosystem trajectory; Rust's wasmtime/CDP/HTML crate ecosystem is a better fit for the plugin + rendering requirements |
| Rust engine + Node control plane (hybrid) | Two runtimes to ship, secure, and version — breaks the single-binary contract that makes local-first credible |

## References

- `../01-research/competitive-analysis.md` §1 (Firecrawl), §3 (Crawl4AI), §7 (Spider)
- `../03-specs/architecture.md` §2 (crate map), §5 (concurrency model)
- ADR-0003 (single binary), ADR-0004 (CDP), ADR-0009 (WASM plugins)
