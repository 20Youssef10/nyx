# Competitive Analysis — The Web Data & Browser Automation Landscape

> Research snapshot: December 2026, re-verified against primary sources on 13 Dec 2026.
> Corrections from that verification are applied inline; figures that remain vendor claims,
> third-party snapshots, or unverifiable from primary sources are labelled as such. Prices and
> star counts change frequently; treat everything as point-in-time evidence with its date.

Nyx competes across four markets at once, because the incumbents overlap them:

1. **LLM-ready scraping APIs** (URL → Markdown/JSON): Firecrawl, Crawl4AI Cloud, Spider Cloud, Bright Data, Oxylabs, ZenRows, ScrapingBee, Scrapfly, Scrape.do.
2. **Scraping platforms / marketplaces** (schedules, storage, plugins): Apify, Zyte, Bright Data.
3. **Browser automation libraries / agent frameworks** (LLM drives a browser): Browser Use, Stagehand, Skyvern, AgentQL, Playwright/Puppeteer (substrate).
4. **Cloud browser infrastructure** (sessions-as-a-service): Browserbase, Steel, Browser Use Cloud.

Part 1 profiles the primary competitors in depth. Part 2 covers adjacent players briefly.
Part 3 derives the strategic conclusions that define Nyx's positioning.

---

## Part 1 — Primary competitors

### 1. Firecrawl

**What it is.** "Knowledge infrastructure for AI agents" — a hosted scraping/crawling API that
turns pages into clean Markdown/JSON, plus search, browser interaction, autonomous agents, and
a curated data-provider library. Backed by Y Combinator; announced a **$75M Series B on 22 Sep 2026**, led by Smash Capital with Altos, Nexus, Y Combinator, Freestyle and Offline participating, alongside the Alexandria launch. The repo is open-source (AGPL) and self-hostable; the commercial
cloud is the primary product.

- Endpoints: `/scrape`, `/crawl`, `/map`, `/search`, `/agent` (autonomous, successor to
  `/extract` which is being deprecated), `/interact` (post-scrape browser actions, billed per
  browser-minute), `/monitor` (change detection at a flat 7 credits/page/check).
- **Alexandria**: a "library of data providers for your agents" — SEC filings, court opinions,
  research papers, company records, property data — hundreds of official sources, positioned as
  "from the source, not a page about it."
- `/agent` needs only a prompt (URLs optional), returns schema-validated JSON (Zod/Pydantic),
  handles JS, infinite scroll, pagination; 5 free agent runs/day; "deprecating /extract in
  favor of /agent."
- Delivery: Firecrawl Local (single binary; **limited scope** — scrape/crawl/map locally with
  markdown/html/rawHtml/links formats only; `json`/`summary` formats and browser `actions` are
  not applied locally, and search/blocked-page fallback/Alexandria pass to the cloud unless
disabled; its MCP path shells out via Node 22+ `npx`), self-hosted server (`apps/api`), cloud,
  CLI, SDKs (Python/JS/Go/Rust/PHP/.NET), official MCP server. (Verified against Firecrawl's
  Local docs, 13 Dec 2026.)
- Two distinct free routes (verified 13 Dec 2026): the **Free plan** (1,000 credits/month, signup required, no card) and a separate **keyless** tier (no key; per-IP-per-day caps; hosted MCP exposes only Search, Scrape and Parse).

**Pricing (per firecrawl.dev/pricing, effective Sept 4, 2026, USD):**

| Plan | Monthly (annual billing) | Credits | Concurrent browsers |
|---|---|---|---|
| Free | $0 | 1,000/mo | 2 |
| Hobby | $16 (or $19 monthly) | 5,000 | 5 |
| Standard | $83 (or $99) | 100,000 | 25 |
| Growth | $333 (or $399) | 500,000 | 50 |
| Scale | $599 (or $749) | 1,000,000 | 100 |
| Enterprise | custom | custom | custom |

Credit metering: scrape/crawl/map = 1 credit per page; search = 2 credits per 10 results;
interact = 2 credits/minute code-only, 7/minute with a prompt; agent = 5 daily runs free, then
query-dependent; JSON/Question/Highlight formats add 4 credits per page; Monitor's
deterministic-extraction engine is listed at a flat 7 credits/page/check while the base Monitor
row lists 1/page/check (vendor pages are internally tense — recheck before quoting). Errors that
still return content cost 1 credit. Pay-as-you-go in $5 increments for paid plans.

**Community:** ≈220,000 GitHub stars (219,970 via the GitHub API, 13 Dec 2026; Spider counted >200,000 on
17 Nov 2026). Vendor-displayed claims of 1.25M+ developers and SOC 2 Type 2 could not be
verified from primary sources in this pass and are not relied on.

**Architecture notes (from public repo/docs):** TypeScript/Node control plane; Playwright-driven
rendering; self-host runs from `apps/api` serving the v2 API on port 3002; AGPL-3.0 license
(the repo itself notes AGPL compliance questions for internal self-hosting).

**Strengths.** Best-in-class developer experience and distribution; agent-era positioning
(one API for search → scrape → interact → agent); Alexandria gives access to authoritative
sources; keyless free tier is a growth hack; MCP + CLI + SDKs everywhere; strong benchmarks
marketing.

**Weaknesses.**
- **AGPL friction**: the core repo is primarily AGPL-3.0 (SDKs and some UI components are MIT).
  GitHub issue #1964 asked whether internal microservice self-hosting is permitted; maintainers
  closed it (Oct 2025) by directing licensing questions to the company rather than answering on
  the merits. Companies that want to embed Firecrawl internally must weigh copyleft obligations.
- **Credit anxiety**: community complaints that credits "vanish faster once agent and interact
  features are on"; pricing structure has changed before.
- Node/TS core and Chromium-per-scrape cost model = per-page cost floor; concurrency gates
  every tier.
- LLM-dependent endpoints are probabilistic (a documented complaint: "re-run yesterday's job
  and a field that came back as 24.99 can come back as '24,99 EUR' or null"; hallucinated
  fields look real; retries multiply the bill).
- No single-binary, no-account local mode equal to the cloud feature set; Local is markdown +
  basic scrape, cloud features stay cloud.

**Where Nyx beats it:** no license anxiety (Apache-2.0), no accounts/credits/limits at all,
deterministic-first extraction, single binary with the *full* feature set, browser sessions as
a primitive rather than a bolt-on, and MCP parity by design rather than as a wrapper.

### 2. Apify

**What it is.** The original "webscraping as a platform": a hosted runtime for **Actors**
(Dockerized scraping/compute apps) plus a marketplace of ready-made actors (Apify's "6,000+" figure is a 2025 vendor claim;
re-pull the Store total before citing a current count), storage
(datasets, key-value stores, request queues), scheduling, webhooks, residential proxies, and
an MCP server that lets AI clients discover and run actors. Crawlee, its open-source crawling
library (JS and Python), is the free substrate under the platform.

**Pricing (per apify.com, Aug 26, 2026 snapshot reviewed by konabayev.com):**

| Plan | Monthly | Prepaid usage | Compute | Concurrent runs |
|---|---|---|---|---|
| Free | $0 | $5 | $0.20/CU | 5 |
| Starter | $19 | $19 | $0.20/CU | 32 |
| Scale | $199 | $199 | $0.16/CU | 128 |
| Business | $999 | $999 | $0.13/CU | 256 |

1 compute unit (CU) = 1 GB RAM × 1 hour. Prepaid usage is one shared balance (compute, proxies,
SERP, storage, transfer, actor fees); unused prepaid expires monthly; actor pricing is separate
("pay per event", "pay per usage", or both). The free plan currently allows 5 concurrent runs
(apify.com/pricing, checked 13 Dec 2026); an earlier 25-run limit appears in secondary sources,
but no primary Apify announcement of a cut was located. Note: the $29 Starter figure in an
earlier draft of this document came from a secondary snapshot and is corrected to $19 above.

**Strengths.** Deepest platform surface in the market (queues/schedules/storage/webhooks);
marketplace flywheel; Crawlee is a genuinely good OSS library; enterprise data delivery
patterns solved; MCP exposure of actors is unique.

**Weaknesses.**
- **Marketplace quality variance**: the platform's own strength is its weakness — actor
  maintenance, output schemas, and pricing vary wildly; "you are choosing both the platform
  and a particular actor."
- **Docker-per-actor model**: heavy cold starts, compute-unit billing complexity, vendor
  lock-in; running anything custom means writing and deploying a container to someone else's
  meter.
- Costs can exceed the subscription silently; usage limits suspend services.
- Closed platform core — Crawlee is OSS but the *platform* is not self-hostable.

**Where Nyx beats it:** WASM plugins that run locally in milliseconds instead of Docker actors
in a datacenter (see ADR-0009); the full platform (queues, schedules, datasets, webhooks) is
self-hostable OSS; zero-metering (no CUs, no prepaid expiring); one engine, not a marketplace
of a thousand incompatible wrappers.

### 3. Crawl4AI

**What it is.** The open-source (Apache-2.0) Python crawler for LLMs — and, since 2026, a
hosted cloud API on the side. The library (`pip install crawl4ai`, `crawl4ai-setup`) provides
an `AsyncWebCrawler` over Playwright with virtual scrolling, JS execution, PDF parsing,
LLM-free extraction strategies (CSS/XPath), LLM strategies, clustering, chunking
(Regex/SemanticChunker), BM25 content filtering, adaptive crawling, and a Docker server + CLI.

**Pricing:** OSS is free forever. Cloud (api.crawl4ai.com): 1,000 free credits/month at
10 requests/min and 2 concurrent; paid from $10/month at 120 requests/min, 10 concurrent (Builder $99 and Scale $499 tiers
added late 2026; credits are effort-weighted — plain page 0.1, browser page 0.8, hard site 3);
the current cloud surface is a tools API (scrape/extract/search/serp/answer/batch/jobs plus
site tools) in soft launch with **changeable pricing**, plus a hosted MCP server.

**Community:** 88,938 GitHub stars (GitHub API, 13 Dec 2026; Spider counted >87,000 on 17 Nov 2026); the
founding story is pure OSS rage: the author needed web-to-Markdown in 2023, the "open source"
option "wanted an account, API token, and $16," so he "went turbo anger mode" and built
Crawl4AI in days. This is exactly the audience that hates account walls.

**Strengths.** Excellent LLM-aware output engineering (chunking, filtering, token-efficiency);
Apache-2.0 with zero monetization pressure on the library; Python-native for the RAG/ML crowd;
now cloud + MCP for those who want it.

**Weaknesses.**
- **Python-only library** — Node/Go/Rust teams must wrap it in a service.
- **"Works beautifully on your laptop, then meets Cloudflare in production"** — a widely
  repeated complaint pattern: anti-bot handling, proxies, and scaling are your problem in OSS
  mode.
- Version churn; upgrades move things around.
- Cloud is the escape hatch, but then you're back on metered credits.
- One process, one browser context — no multi-tenant session plane, no distributed queue, no
  dashboard for non-developers.

**Where Nyx beats it:** Rust engine (memory footprint and throughput that Python cannot reach),
first-class Python *and* TypeScript SDKs against one core, built-in browser sessions and
actions, a self-hosted server with jobs/schedules/datasets, and a no-code dashboard — while
keeping the same "free forever, Apache-2.0, no account" spirit.

### 4. Browser Use

**What it is.** The most-starred open-source browser **agent** (Python and TypeScript): give an
LLM a task and it drives a real browser. Distinctive architecture: a **persistent REPL** — the
agent writes Python against browser-harness helpers in one long-lived session instead of
spawning per-step browser processes. DOM extraction keeps only interactive elements (token
efficiency); supports vision mode, iframes, multi-tab, parallel agents, auto-correction.
Cloud: stealth cloud browsers at **$0.06/browser-hour** for new projects (from 13 Nov 2026)
with CAPTCHA solving and residential proxies; a legacy $0.02/hr rate survives only for US
projects created before 13 Nov 2026 and is **not** an available tier; credits start at $5;
pay-as-you-go only.

**Strengths.** Dominant mindshare in the "agent operates a browser" niche; the REPL +
browser-harness pattern is genuinely novel and cheap; OSS core is free.

**Weaknesses.**
- It is an *agent framework*, not a data engine: no crawl frontier, politeness, datasets,
  scheduling, or extraction discipline; every page still has to be understood by an LLM.
- The OSS library leaves stealth/CAPTCHA/proxies to the paid cloud — the hard 20% of real
  browsing work is exactly what's gated.
- LLM-in-the-loop for everything = token cost and non-determinism for tasks that a
  deterministic action script would nail.

**Where Nyx beats it:** deterministic action language *plus* optional LLM strategies (an agent
can run a Nyx action script instead of guessing selectors at $0.03/token); sessions are a
platform primitive with profiles, live view, and recording — and the stealth plugin makes the
hard 20% available to self-hosters instead of gating it behind a cloud.

### 5. Browserbase (+ Stagehand)

**What it is.** "Give your agents access to the whole web" — cloud browser infrastructure for
agents (10,000+ companies claimed), with primitives: Browsers (cloud sessions), Agents,
Search, Fetch (URL → HTML/JSON/markdown), Runtime (sandboxes for agent deployment), Identity,
Models, Observability. **Stagehand** is its open-source SDK for browser agents — three
primitives `act()`, `extract()`, `observe()` plus the full Playwright API, self-healing
actions, v3 adds Python/Go/Java/Ruby SDKs and Rust (beta), and "runs as an extension next to the browser, cutting round-trip latency." Hosted MCP server exposes navigate/act/observe/extract
in any MCP client. Browse CLI gives agents browsing skills with one command.

**Pricing (per multiple third-party reviews, Dec 2026):** Free $0 (3 concurrent browsers,
1 browser-hour, 3 agent runs, 1k search + 1k fetch calls, 7-day retention); Developer ~$20/mo
(25 concurrent, 100 included hours, ~$0.12/hr after, **7-day retention**); Startup ~$99/mo
(500 hours, ~$0.10/hr after, 100 concurrent, **30-day retention**); plus a custom Scale tier
(250+ concurrent). Session caps and retention windows apply.

**Strengths.** The most complete "web-as-API" infrastructure narrative; Stagehand is excellent
OSS with a clever act/observe/extract model; enterprise use cases (portal filings, KYB,
permissioned data access) are well articulated.

**Weaknesses.** Pure infrastructure — you still need a data engine on top for crawling,
extraction, datasets; cloud-only (Stagehand is OSS, the fleet is not); per-hour pricing
compounds fast for always-on agents; no self-host path for the session fleet.

**Where Nyx beats it:** the *session fleet is in the binary* — self-hosted, no meter, CDP
interoperable with existing Playwright/Puppeteer tooling, and Stagehand-style act/extract/
observe primitives available locally.

### 6. Steel

**What it is.** Open-source browser server (steel-browser) + Steel Cloud: isolated cloud
Chromium sessions with stealth, CAPTCHA solving (Cloudflare Turnstile, PerimeterX press-and-hold,
image CAPTCHAs), residential and datacenter proxies (country → city targeting, rotating or
sticky, dedicated IPs), a **credentials vault** (native, 1Password and HashiCorp integrations,
automatic sign-in), persistent profiles across runs, live session viewer with human takeover.
Steel claims sub-second session starts (vendor claim; no primary benchmark located). Steel works with Playwright/Puppeteer via a standard CDP WebSocket URL.

**Pricing:** Launch = $30 one-time free credits, no monthly fee, usage-based after; Scale =
$250/mo + usage (including $100/month in usage credits); Enterprise custom. Steel Browser itself is free and open source.

**Strengths.** The best-thought-out "browser for agents" UX layer (credentials, profiles,
human-in-the-loop); OSS server lowers the fear factor; CDP interop means no migration cost.

**Weaknesses.** Infra only, again: no crawl/extraction/data plane. The OSS Steel Browser *does*
include basic fingerprint/stealth plugins and bring-your-own-proxy support, and runs one
session at a time; CAPTCHA solving, managed/dedicated proxies, credentials vault, profiles API,
hosted MCP and the advanced stealth Chromium fork remain cloud/Enterprise features.

**Where Nyx beats it:** parity on session UX (profiles, vault, live view) as OSS in the
self-hosted core, plus the entire data engine on top.

### 7. Spider Cloud

**What it is.** The Rust performance play: a Rust crawler/scraper engine (spider-rs, open
source) behind a paid cloud API ("scrape, crawl and automate any website... Markdown or JSON
back, priced per page"). Vendor-run benchmark: "99.9% success on 1,000 URLs" (Spider 99.9%, Firecrawl 95.7%,
Crawl4AI 90.4%) from **Spider's own test** (11 Feb 2026, updated 18 Nov 2026; Spider states on
the page that it designed the test; Crawl4AI was run self-hosted on defaults with no proxy and
its cloud API was not tested — never cite the 99.9% figure without that attribution).

**Strengths.** Proves the Rust thesis: throughput, memory footprint, and success-rate
headroom are real.

**Weaknesses.** Closed cloud economics on top of an OSS engine; narrow surface (no sessions,
no extraction strategies, no platform tier); little agent/MCP presence. (Primary sources for the accompanying "why we rewrote in Rust" essay narrative were not located in the 13 Dec 2026 verification pass; treat that narrative as vendor positioning, not evidence.)

**Where Nyx beats it:** the full breadth — engine parity plus extraction, sessions, platform,
MCP, and a completely free local mode. We adopt Rust for the same proven reasons (see
ADR-0001) and refuse to wall the good parts behind a meter.

---

## Part 2 — Adjacent players (short profiles)

| Player | What it is | Relevance to Nyx |
|---|---|---|
| **Bright Data** | Enterprise proxy + unlocking + scraper APIs; highest reported success rates in vendor/secondary studies (98.87% avg across a Scrape.do study of 16 APIs — single secondary study, treat as indicative); paid plans from ~$499/mo. | Defines the enterprise anti-bot ceiling and price point. Nyx doesn't fight their proxy network; it integrates any provider (incl. Bright Data) via the plugin layer. |
| **Oxylabs / ZenRows / ScrapingBee / Scrapfly / Scrape.do** | Metered scraper APIs with anti-bot bypass included; benchmarks typically show 74–95% success and multi-second latencies on protected targets; JS rendering billed at 5–10x multipliers (per Firecrawl's comparison). | The "rent reliability" segment. Nyx's answer is self-hosted reliability primitives + optional stealth plugin. |
| **Scrapy / Crawlee** | The classic OSS crawler frameworks (Python / JS+Python). Battle-tested crawl fronts, zero rendering, zero extraction opinions. | Nyx's crawl frontier owes them heritage; difference is built-in rendering, extraction, sessions, storage, MCP. |
| **Skyvern** | LLM+vision browser automation for workflows (open core + cloud). | Validates deterministic+LLM hybrid demand; Nyx's action language covers the same ground without mandatory LLM spend. |
| **AgentQL / ScrapeGraphAI** | Query-language / graph-based LLM scraping. | Confirms extraction is the battleground; Nyx answers with LLM-free-first + pluggable strategies. |
| **Playwright / Puppeteer / Selenium / nodriver / patchright / camoufox / curl_cffi** | The substrate. in one May-2026 single-setup benchmark (Paterson: 7 tools × 31 targets × 3 sweeps = 651 verdicts; one residential IP, one macOS host, headed mode), nodriver was the only tool with **zero blocked** targets (28 OK / 3 gated / 0 blocked — not a pass on all 31; targets were not all Cloudflare), and a rotating-proxy benchmark ranked the field differently (Camoufox 100%); patchright/camoufox fix large subsets; curl_cffi impersonates TLS at HTTP level. | Nyx drives Chromium over raw CDP (ADR-0004) and leaves these as *options inside the stealth plugin* (ADR-0008) rather than baking any single horse into core. |
| **Tavily / Exa / SERP APIs** | Search-for-agents APIs. | Nyx treats web search as a pluggable provider adapter (self-hosted SearXNG or BYO key), not a moat. |

---

## Part 3 — Strategic conclusions for Nyx

Across every profile, six structural gaps repeat:

1. **The best engine and the best platform are never the same product, and never free together.**
   Spider is fast but closed and narrow; Apify is broad but closed and metered; Crawl4AI is
   free but Python-only with no session plane; Firecrawl is excellent but AGPL + credits.
   Nobody ships "Rust engine + full platform + Apache-2.0 + single binary."

2. **The cloud tax is the business model, so the OSS tier is always crippled on purpose.**
   Anti-bot, proxies, CAPTCHA, concurrency, and sessions are consistently the gated features —
   exactly what a self-hoster needs. Nyx gates nothing (stealth is separated for legal
   hygiene, not for revenue — ADR-0008).

3. **Agent-ready is now table stakes, but everyone wraps the HTTP API.** Firecrawl, Crawl4AI,
   Apify, Browserbase all ship MCP servers that wrap REST. Nyx treats MCP as a co-equal
   protocol with typed tool schemas generated from the same interface definitions as REST and
   SDK methods (ADR-0007).

4. **Deterministic extraction lost the narrative to LLM endpoints, and buyers regret it.**
   Hallucinated fields, probabilistic reruns, and retry billing are documented complaints.
   Nyx's LLM-free-first extraction with LLM as optional strategy (ADR-0006) is both cheaper
   and more trustworthy.

5. **Self-hosters get an engine but never the platform.** Every OSS offering is a library or
   a node — none ship schedules, datasets, monitors, webhooks, and a dashboard as a
   self-hostable unit. That is the Apify feature set nobody free-wares.

6. **No-code users of scraping tools are orphans.** The no-code world pays full metered price
   for a GUI over the same APIs. A bundled local dashboard (Nyx Studio, see product spec)
   over a free engine is unserved.

These six gaps, not any single feature, are Nyx's reason to exist. The vision document turns
them into positioning; the specs turn them into scope; the ADRs turn them into architecture.

---

## Source ledger (primary pages consulted during research)

- Firecrawl pricing & products: `firecrawl.dev/pricing`, `firecrawl.dev/agent`, `firecrawl.dev/blog/introducing-agent`, docs at `docs.firecrawl.dev` (agent, Alexandria, choosing-the-extractor), GitHub `github.com/firecrawl/firecrawl` + issue #1964 (AGPL self-host question).
- Apify: `apify.com/pricing` and `docs.apify.com` (verified 13 Dec 2026; an earlier secondary snapshot mis-stated Starter pricing and is superseded).
- Crawl4AI: `docs.crawl4ai.com`, `github.com/unclecode/crawl4AI` (v0.9.6, Nov 20, 2026; cloud quickstart; founding story), `crawl4ai.com` use-cases.
- Browser Use: `github.com/browser-use/browser-use`, `browser-use.com` (cloud $0.06/browser-hour, harness), pricing context via `therundown.ai` and `leanopstech.com`.
- Browserbase: `browserbase.com/pricing`, `docs.browserbase.com/account/billing/plans` and `stagehand.dev` / `github.com/browserbase/stagehand` (verified 13 Dec 2026).
- Steel: `steel.dev` (FAQ: CAPTCHA, proxies, credentials, pricing; blog fingerprinting and vs-Browserbase posts), `github.com/steel-dev/steel-browser`.
- Spider: `github.com/spider-rs/spider`, `spider.cloud` (+ blog: Rust-vs-Python rewrite; Firecrawl-vs-Crawl4AI-vs-Spider benchmark, star counts of Nov 17, 2026).
- Anti-bot landscape: `finedata.ai` (Cloudflare/DataDome/PerimeterX detection layers), `ianlpaterson.com` (7-tool/31-target/651-verdict benchmark; nodriver clean sweep), `scrapfly.io/web-scraping-tools/automation-detector`, `bytetunnels.com` and `alterlab.io` (Playwright webdriver/CDP detection).
- Market & legal: `mordorintelligence.com` ($1.56B → $4.03B 2026-2032), `thebusinessresearchcompany.com` ($1.17B 2026, 18.2% CAGR), `amazonscraperapi.com` (AI-driven scraping share 15.9% → 21%), `iswebscrapinglegal.com` and `tendem.ai` (hiQ v. LinkedIn, GDPR/CCPA).
- Multi-vendor comparisons: `webfuse.com` (Firecrawl 48/60 vs Crawl4AI 47/60 category scores), `flybyapis.com` (community complaint patterns), `zenrows.com` and `brightdata.com` (API success-rate benchmarks).
