# Nyx — Product Specification (PRD)

> Product requirements for v1 and v2. Companion specs: `architecture.md` (how it's built),
> `api-spec.md` (surfaces), `data-model.md` (entities), `extraction-spec.md`,
> `browser-sessions-spec.md`. Vision & positioning: `../02-vision/product-vision.md`.

---

## 1. Product summary

Nyx is a fully open-source (Apache-2.0), self-hostable, agent-native web data engine. One Rust
binary provides scraping, crawling, structured extraction, browser sessions with actions, job
scheduling, datasets, change monitoring, webhooks, an MCP server, a REST API, a CLI, Python
and TypeScript SDKs, and a bundled point-and-click dashboard. Default operation is local and
zero-config (embedded SQLite); scale-out is the same binary with Postgres/S3 and cluster mode.
There are no accounts, no meters, and no telemetry, ever. Anti-detection capabilities are
distributed as an optional, off-by-default, separately-labelled plugin (`nyx-erebus`, Phase 5/v2 — a separate native sidecar artefact, not linked into the default binary).

**Non-goals (binding):** no hosted SaaS of our own; no paid tiers or feature gating; no
bundled CAPTCHA solving in the default build; no scraping of paywalled content without user
credentials; no central marketplace with commissions; no telemetry or phone-home.

## 2. Personas

### P1 — "Ada", the agent developer (primary, wedge persona)

Builds LLM agents (Claude Code / custom frameworks / internal copilots) that need to read and
act on the web. Works locally first; hates accounts, meters, and latency. Speaks Python or
TypeScript; lives in a terminal and an IDE; may use MCP clients.

- **Jobs:** research a topic (search + scrape + extract), fill a form on a portal, verify a
  claim against a page, ingest a site into context, take a screenshot as evidence.
- **Pains with incumbents:** free tiers with 2 concurrent requests; credits that "vanish once
  agent features are on"; AGPL questions for self-hosting; MCP wrappers that are
  rate-limited or schema-poor; runaway agents with no budgets.
- **Nyx hook:** `pip install nyx && nyx serve` (or stdio MCP) → agent has full web access,
  scoped, budgeted, free, local. The 30-second demo: add Nyx to Claude Code, ask it to
  "crawl this docs site and summarize the changelog."

### P2 — "Dhruv", the data engineer

Runs ingestion pipelines for RAG, analytics, and monitoring against hundreds of sites, on
company infra (VPC). Needs politeness, retries, change detection, incremental datasets,
exports (JSONL/CSV/Parquet), and auditability. Purchases today: Firecrawl credits or Apify
plans; complains about cost curves and data leaving the perimeter.

- **Jobs:** nightly crawl of 40k product pages → dataset with dedup and change flags;
  monitor 300 pages for changes → webhook → re-embed only changed docs (RAG refresh);
  schema-validate everything; produce lineage for audits.
- **Nyx hook:** `nyx serve` in their VPC + Postgres; schedule via API or Studio; datasets
  with content-addressed snapshots and SimHash dedup; monitors with webhooks. Zero per-page
  economics.

### P3 — "Oona", the ops/no-code operator

Not a developer. Wants to point at some sites, get clean content into a spreadsheet or a
downstream tool, on a schedule, without code and without paying per page. Today they use Apify
actors or Zapier-style scraping tools with metered pricing.

- **Jobs:** "every Monday, grab all products from these 5 sites and export CSV"; "tell me
  when this page changes"; "give me the text of these URLs as one file."
- **Nyx hook:** Nyx Studio — a local (or team-server) dashboard: create a crawl job in a
  form (URLs, schedule, output format), watch live progress, preview rows, export CSV/JSONL.
  Fully free; runs on the office mini-PC if needed.

### P4 — "Sana", the platform/infra engineer (principals v1; org/multi-tenancy v2)

Operates the shared self-hosted Nyx for a team: authn/authz for keys/principals, quotas per
team, audit logs, upgrades, backups.

- **Nyx hook:** principals + scopes + budgets, API-key management, audit log export,
  Postgres/S3 mode, Prometheus metrics, single-binary upgrades with schema migrations.

## 3. Core use cases (v1 must support all)

| # | Use case | Persona | Path through product |
|---|---|---|---|
| U1 | URL → clean Markdown (LLM-ready, token-counted) | P1, P2 | `nyx scrape` / `POST /v1/scrape` / MCP `scrape` |
| U2 | Site → full polite crawl (bounded, deduped, resumable) | P2, P1 | `nyx crawl` / `/v1/crawl` job + SSE progress |
| U3 | Site → link map (URL list, no content) | P2 | `nyx map` / `/v1/map` |
| U4 | Page(s) → structured JSON by schema, deterministic | P1, P2 | `nyx extract` / `/v1/extract` |
| U5 | Optional LLM extraction / summarize (BYO key) | P1 | extraction strategy config; MCP `answer` |
| U6 | Scripted browser session: login, click, type, screenshot | P1, P3 | `nyx session` actions / `/v1/sessions` |
| U7 | Schedule recurring crawl/extract on cron, run to dataset | P2, P3 | schedules + jobs + datasets (Studio or API) |
| U8 | Monitor pages for changes → webhook + diff view | P2, P3 | `/v1/monitors` |
| U9 | Agent-driven browsing over MCP with budgets & sandbox | P1 | MCP tools + principal scoping |
| U10 | Export dataset → JSONL/CSV/Parquet; snapshots → files | P2, P3 | dataset export API / Studio |
| U11 | Local batch: 100 URLs → one markdown corpus file | P1 | CLI one-liner; `extract_many` SDK helper |

## 4. Feature matrix vs. competitors (the "surpass" ledger)

Legend: ● full support in OSS core · ◐ partial/gated (paid/cloud/limits) · ○ absent.
Assessment based on the Dec 2026 research snapshot in
`../01-research/competitive-analysis.md`.

| Capability | Nyx v1 | Firecrawl (OSS tier) | Crawl4AI (OSS) | Apify (paid) | Browser Use (OSS) | Browserbase/Steel (paid) |
|---|---|---|---|---|---|---|
| URL→Markdown, JS render | ● | ● (cloud; local basic) | ● | ● | ◐ (via agent loop) | ◐ |
| Polite site crawl w/ frontier | ● | ● | ◐ (crawl focused on pages) | ● | ○ | ○ |
| robots.txt honored by default | ● | ● | ● | ◐ | ○ | ○ |
| Link map | ● | ● | ◐ | ◐ | ○ | ○ |
| Structured extraction, deterministic | ● | ◐ (extract→agent, LLM) | ● (LLM-free strategies) | ◐ (per-actor) | ◐ | ○ |
| LLM extraction | ● (BYO key, optional) | ● (metered) | ● (BYO) | ◐ | ◐ | ○ |
| Chunking/semantic prep | ● | ◐ | ● | ○ | ○ | ○ |
| Change monitoring + webhooks | ● (v1) | ◐ (Monitor, 7 cr/pg) | ○ | ◐ (schedules+actors) | ○ | ◐ (via scripts) |
| Browser sessions + actions | ● | ◐ (Interact, metered) | ◐ | ◐ (via actors) | ● (agent loop) | ● (paid infra) |
| Persistent profiles/cookies | ● | ◐ | ◐ | ◐ | ◐ | ● (paid) |
| Credentials vault | ● (passphrase-sealed v1; OS keychain v2) | ○ | ○ | ○ | ○ | ● (Steel paid) |
| Live session view / human-in-loop | ● (Studio) | ○ | ○ | ○ | ◐ | ● (paid) |
| Schedules (cron) | ● | ◐ (scheduled syncs) | ○ | ● | ○ | ○ |
| Job queue, retries, resume | ● | ◐ | ◐ | ● | ○ | ○ |
| Datasets + incremental dedup | ● | ◐ | ◐ (datasets via storage) | ● | ○ | ○ |
| Exports JSONL/CSV/Parquet | ● | ◐ | ◐ | ● | ○ | ○ |
| MCP server | ● (co-equal) | ● (wrapper) | ● (cloud) | ● (wrapper) | ◐ | ● (paid) |
| Agent identity/scopes/budgets | ● | ○ | ○ | ◐ (org/user) | ○ | ○ |
| SDKs Python + TypeScript | ● | ● | ● (Python only) | ● | ● | ◐ |
| Single binary, no account | ● | ◐ (Local binary; accounts for cloud) | ◐ (pip + setup) | ○ | ◐ (pip) | ○ |
| Self-host platform (full feature parity) | ● | ◐ (AGPL, "legal chat") | ◐ (library/server) | ○ | ○ | ◐ (steel-browser OSS; features paid) |
| Stealth/anti-detect | ○ in core at v1; ◐ (v2 plugin, opt-in) | ● (cloud) | ○ | ● (paid) | ◐ (cloud) | ● (paid) |
| CAPTCHA solving | ○ in core at v1; ◐ (v2 plugin adapter, opt-in) | ◐ (cloud) | ○ | ◐ | ◐ (cloud) | ● (paid) |
| Dashboard/no-code | ● (Studio) | ◐ (playground) | ◐ | ● | ○ | ○ |
| Price | $0 | credits from free tier; $16+/mo | $0 (+cloud optional) | $0→$999+/mo + CU | $0 (+cloud) | $0→$250+/mo (Steel Scale; Browserbase from ~$20/mo) |
| License | Apache-2.0 | AGPL | Apache-2.0 | closed | Apache-2.0 | mixed |

Read of the matrix: Nyx v1 is the only column with ● everywhere except the two
deliberately-absent rows (stealth, CAPTCHA), which ship only as the opt-in v2 plugin **by explicit policy** (ADR-0008), not by
paywall. Every competitor's ◐/○ pattern is a monetization or language decision, not a
technical limit; Nyx removes both causes at once.

## 5. Functional requirements

Requirements are numbered FR-*. "v1.0" = first public release at Phase 3 exit (v0.1–v0.3 in Phases 1–3 are pre-releases); "v2" (Phases 4–5) =
follow-up releases. Severity: M = must, S = should, C = could.

### 5.1 Fetch & scrape

- FR-1 (M, v1): Scrape a URL → Markdown, clean HTML, raw HTML, screenshot (PNG/JPEG), and
  links-list formats; `formats[]` selects.
- FR-2 (M, v1): Automatic engine selection: plain HTTP first; render via CDP only when
  configured or when enumerated JS-required signals appear (`extraction-spec.md` §6); every render records a `render_reason`.
- FR-3 (M, v1): robots.txt consulted by default per-job (`respect_robots` default true);
  violations skipped and reported; explicit per-job override allowed only with the `robots:override` scope, a recorded reason, and target-authorisation attestation for owned/authorized
  targets, stamped into the run audit record.
- FR-4 (M, v1): Politeness: per-host concurrency cap (default 2), minimum 1s interval per host (a robots.txt crawl-delay raises the floor), jitter;
  customizable per-job; conditional GET (ETag/Last-Modified) against snapshot cache.
- FR-5 (M, v1): Retries with backoff + budget; per-job timeout; content-type/size guards;
  SSRF guard on **both** fetch and render paths (deny link-local/private/loopback ranges unless the job sets `allow_private_hosts` with a reason; IP-pinned resolution — see `security-and-compliance.md` §3).
- FR-6 (M, v1): Caching: content-addressed snapshots (sha256) shared across jobs;
  `cache: fresh|revalidate|use` control per request.
- FR-7 (S, v1): Sitemaps (XML) ingestion as crawl seed option; `nyx map` builds URL graph
  from links/sitemap/robots hints without fetching bodies (Spider-style).
- FR-8 (S, v2): PDF parsing (text + layout-aware), plain-file (txt) outputs.
- FR-9 (C, v2): CDP attach-endpoint compatibility for Playwright/Puppeteer `connectOverCDP` migration (documented lower-fidelity subset; **no** Playwright wire-protocol clone)
  scripts against Nyx sessions (spike-gated subset in Phase 4).

### 5.2 Crawl

- FR-10 (M, v1): Site crawl with frontier (BFS/DFS/priority), include/exclude globs, depth
  limit, page limit, per-host limits; live progress via SSE + CLI; resumable (job state
  persisted).
- FR-11 (M, v1): URL + content dedup (canonicalisation rules; SimHash over normalised extracted text, not raw HTML — `data-model.md` §4) feeding
  the dataset with `first_seen/last_seen` per URL.
- FR-12 (M, v1): Site discovery modes: full crawl, sitemap-only, list-of-URLs batch, map-only.
- FR-13 (S, v1): Auto-pagination ("next" detection) and infinite-scroll virtual expansion in
  render mode.
- FR-14 (S, v2): Distributed cluster crawl (Redis/Postgres frontier, worker pool) with the
  same API surface.

### 5.3 Extraction

- FR-15 (M, v1): `extract` with JSON Schema (or inferred schema from sample) via the
  deterministic ladder: CSS/XPath → JSON-LD/microdata → semantic/readability mapping →
  heuristic affinity → (opt-in) LLM strategy (OpenAI-compatible endpoints, Anthropic Messages, Ollama) → (v2) plugin strategies.
- FR-16 (M, v1): Strategy provenance on every output item (strategy, selector/query, node
  path) + confidence; per-candidate validation failures returned as data (total strategy failure is the `strategy_failed` error).
- FR-17 (M, v1): Token-efficiency metadata: markdown char length + tokenizer estimate
  (BPE-style approximation for planning only — provider-reported usage is authoritative for LLM budgets) per page and per chunk.
- FR-18 (S, v1): Chunking stages: token window, regex/structure-aware, semantic (embeddings
  optional via BYO/local model); BM25 keyword filter; link/reference compaction in markdown.
- FR-19 (S, v1): `answer` (LLM Q&A with citations) as MCP tool + API (BYO key; off unless
  configured).
- FR-20 (C, v2): Extraction "recipe" sharing (exported strategy pack), reproducibility
  tests for recipes.

### 5.4 Browser sessions & actions

- FR-21 (M, v1): Sessions: create (browser engine selected per session — adapter name, e.g. `chromium` (CDP reference adapter), `firefox`/`webkit` (BiDi adapters when shipped); any engine plugs in behind the `BrowserRuntime` trait; browser context per session), attach to an owner-allowlisted external CDP endpoint (requires `session:cdp` scope; authenticated `wss://` off-loopback; credentialed profiles are never mounted over external CDP without operator trust attestation)
  endpoint, execute action scripts, screenshot, PDF, HAR recording, close; idle TTL; max
  session count per principal.
- FR-22 (M, v1): Action language (declarative JSON + YAML): navigate, click, fill, select,
  hover, scroll, wait_for (selector|text|time), press_key, extract, screenshot, evaluate
  (sandboxed JS with capabilities), assert.
- FR-23 (M, v1): Selector strategies: CSS, XPath, text-anchored, aria/semantic, "indexed"
  element API for agents (Browser Use-style index primitives) — deterministic equivalents of
  Stagehand `act()/observe()/extract()` without mandatory LLM.
- FR-24 (M, v1): Persistent profiles (cookies/localStorage survive across sessions; **IndexedDB restore is experimental pending Spike S3** — mechanism in `browser-sessions-spec.md` §4)
  sessions); profile-scoped to principals; encrypted at rest.
- FR-25 (S, v1): Live view in Studio (WebSocket screencast) + human takeover (click/type into
  the live page, single input owner) for HITL flows; action recording → editable script. CLI `session watch` is v1.1.
- FR-26 (S, v1): Credentials vault (v1 minimal: passphrase-sealed local store, origin-bound one-time autofill action;
  v2: OS keychain integration; explicit decision NOT to do 1Password/HashiCorp Vault integrations in
  core — plugin candidates instead).
- FR-27 (C, v2): Session fleets API (bulk parallel sessions for agent swarms) and quota
  APIs for teams.

### 5.5 Platform tier

- FR-28 (M, v1): Jobs (async runs) with states, retries, logs, artifacts, cancellation;
  every API surface can submit jobs (REST, MCP, CLI, SDK, Studio).
- FR-29 (M, v1): Schedules (cron or interval) → submits jobs; run history; Studio form
  editor for non-developers.
- FR-30 (M, v1): Datasets: append/dedup, incremental items, export JSONL/CSV/Parquet,
  preview in Studio; dataset = first-class entity referenced by schedules.
- FR-31 (M, v1): Webhooks (POST on job events / monitor diffs) with HMAC signatures and
  retries. HTTPS endpoints only when registered via API (`webhook:register` scope, SSRF-guarded delivery); `file:`/`command:` handlers are owner-controlled local configuration only, never API/MCP-registered.
- FR-32 (M, v1): Monitors: watch page/set, detect change (SimHash threshold + structured
  diff), emit events + diff artifacts; RSS/Atom input support as monitor feeds.
- FR-33 (S, v1): Principals + scopes + budgets: API keys for humans/agents; scopes
  (base scopes plus grant scopes `net:private`, `robots:override`, `credential:use`, `profile:mount`, `session:evaluate`, `session:cdp`, `dataset:export`, `webhook:register`, `plugin:install`, `llm:egress`, `stealth:enable`, `env:use` — normative matrix in `security-and-compliance.md` §10); budgets (`pages_per_day`, `bytes_per_day`, `concurrent_sessions`, `concurrent_jobs`, `llm_calls_per_day`, plus per-session minute caps); audit log
  of all significant actions.
- FR-34 (S, v1): Prometheus `/metrics` endpoint; OpenTelemetry-compatible structured logs.
- FR-35 (C, v2): Team/Org multi-tenancy (multiple principals under organizations with
  shared datasets).

### 5.6 Surfaces

- FR-36 (M, v1): CLI as specified in `api-spec.md` §5 (scrape/crawl/map/extract/session/
  job/schedule/dataset/monitor/webhook/serve/mcp/studio/auth/config/doctor/bench/store/export/plugin — `api-spec.md` §5 is the complete inventory).
- FR-37 (M, v1): REST API v1 with OpenAPI 3.1 document generated from the same interface
  definitions; SSE job events; idempotency keys on job submission.
- FR-38 (M, v1): MCP server: stdio (local, zero-config) + Streamable HTTP (self-host);
  tool schemas generated from interface definitions; same authz principals.
- FR-39 (M, v1): Python SDK (sync + async) and TypeScript SDK; typed models generated from
  OpenAPI; retry/SSE/webhook helpers; released from the same tag by default with patch releases from release branches permitted (ADR-0010).
- FR-40 (M, v1): Studio dashboard bundled into `nyx serve`: run viewer, dataset browser,
  session live view, schedule editor, monitor list, export buttons. Localized en-first;
  i18n-ready templates.
- FR-41 (S, v1): Config system: `nyx.toml` (project) + `~/.nyx/config.toml` (user) + env
  vars; profile system (`--profile prod`) for multi-instance operators.
- FR-42 (M, v1): Studio requires principal authentication in server mode (same credentials as the API, CSRF-protected session); unauthenticated Studio exists only in loopback owner mode. Local multi-user accounts are v2.

### 5.7 Extensions

- FR-43a (S, v1): `plugin:<id>` strategy slot — internal strategy trait and host-interface types (`nyx-plugin-api` crate); no external code runtime ships in v1.
- FR-43b (S, v2, Phase 5): WASM Component Model runtime (wasmtime) GA for extraction/pipeline custom stages;
  capability-based permissions (no network/storage unless granted; never ambient filesystem); content-hashed
  versions; `plugins/` dir auto-discovery. Templates: Rust first; Python/JS in the GA matrix; Go experimental until capability tests pass. ADR-0009.
- FR-44 (S, v2): `nyx-erebus` stealth plugin: proxy routing (any provider; rotating/
  sticky), fingerprint consistency profile, patched-runtime adapter hooks, CAPTCHA solver
  adapters (2Captcha/capsolver-style services; **included in v0**, BYO solver account) — off by default, `--allow-stealth`
  acknowledgment required, separate docs whose legal disclaimer is risk communication only (counsel review is a Phase 5 gate). Ships as a separate native sidecar artefact — **not** linked into the default `nyx` binary and outside the WASM sandbox (operator-installed trusted code only).
- FR-45 (S, v2): Search provider adapters (the `search` op stub ships in the v1 catalogue and returns `configuration_required` until a provider is configured): SearXNG (self-hosted), Brave/Tavily/SERP APIs
  (BYO key) behind one `/v1/search` interface; default = none configured (honest zero-
  network default).

### 5.8 Platform & memory additions (Phase 2 / v0.2, adopted Batch 0, 15 Dec 2026)

- FR-46 (M, v1): Offline reprocessing (`dataset.reprocess`, P0): re-run extraction/markdown over a dataset's existing snapshots with a new recipe/schema/pipeline version, publishing a new immutable dataset version; prior versions untouched; snapshot-coverage reported honestly (missing/GC'd snapshots named in job stats, never invented). No fetch/render. Determinism per NFR-8 / `extraction-spec.md` §5.1 (`api-spec.md` §2, §3.5, §4.1; `data-model.md` §2.2–§2.3).
- FR-47 (S, v1): Web memory over the operator's own corpus (P7): MCP resources `snapshot://{id}` (read + recent list, ACL-checked) and the `recall` op (sync BM25/FTS-class search over own snapshots/datasets → cited chunks labelled `untrusted_web_content`); never a web index (`api-spec.md` §2, §3.5, §4.1, §4.3).
- FR-48 (M, v1): MCP elicitation gate (P1): consequential operations (§4.3 list: principal create/revoke, webhook register, dataset export, reprocess, monitor-with-webhook create, session evaluate-class actions when sessions exist) require form-mode elicitation confirmation (2026-07-28 MRTR) before execution; secrets never via MCP form; fail-closed on decline/timeout/no client support, with Studio confirmation as the manual path (owner decision D2) (`api-spec.md` §4.3, §8).

## 6. Non-functional requirements

| ID | Requirement | Target (v1) |
|---|---|---|
| NFR-1 | Startup | Warm process start (no browser launch) < 200ms; first-run browser-runtime install is reported separately by platform (download size/time) and gated by the Phase 1 clean-machine < 5 min criterion — no fixed-seconds guarantee over arbitrary networks |
| NFR-2 | Single page scrape p50/p95 (HTTP path, warm cache) | p50 < 300ms, p95 < 1.2s on commodity laptop |
| NFR-3 | Crawl throughput (HTTP path) | Engine-bound: ≥ 40 pages/s sustained for 10 min on the local NyxBench fixture corpus (≥ 20 hosts, politeness defaults, 8 workers) on the defined bench host; public-corpus rates are politeness-bound and are not perf claims |
| NFR-4 | Memory: idle `nyx serve` | < 40 MB RSS excluding browsers (wasmtime is not linked in v1); browser baseline plus per-context cost measured and published by NyxBench |
| NFR-5 | Engine memory per page (HTTP path) | Interim: retained heap growth after page completion < 1 MB/page in soak; peak working set reported per page-size class. A numeric peak target is set by Spike S5 before Phase 1 exit. **Numeric bound (Spike S5, 15 Dec 2026): peak working set (VmHWM, single page, fresh process, DOM extraction pipeline) ≤ 8 MiB + 16 × document size for documents up to 10 MiB — see §6.1** |
| NFR-6 | Storage: 100k-page crawl | SQLite database < 15GB incl. snapshots (typical content class); documented policy for blob GC |
| NFR-7 | Reliability | Job retry/backoff; no silent data loss (WAL); crash-safe queue |
| NFR-8 | Determinism | Pure pipeline only: same snapshot + options (incl. recipe/plugin hashes) + pipeline version + deterministic strategy → byte-identical artefacts (snapshot tests). Learning and LLM strategies are labelled and excluded from this guarantee |
| NFR-9 | Security | No network calls to any nyx-project host, ever; reproducible builds; SBOM on every release; platform code-signing from Phase 4 (signed checksums until then) |
| NFR-10 | Compatibility | Rust MSRV 1.94 (date-stamped 16 Dec 2026, matching `Cargo.toml` `rust-version` as the executable source; reviewed quarterly); pinned Chromium security-supported builds (latest 3 stable + beta non-blocking in CI); Python 3.11+; Node.js supported LTS lines only (22/24/26 at Dec 2026); platforms/architectures are **claimed only where the CI matrix actually builds, launches a browser and passes contract tests** — target matrix (owner decision, 13 Dec 2026): Linux x86_64/arm64 (native + Docker multi-arch), macOS arm64/x86_64, Windows native x86_64 first (arm64 where Chromium provides builds) and WSL2; the Phase 1 spike decides which Windows cells are *supported* vs *experimental* at v1.0, and unproven cells are labelled experimental or not shipped — never implied |
| NFR-11 | Agent experience | MCP scrape < 1.2s p95 warm (aligned with NFR-2), < 300ms p95 cached |
| NFR-12 | Observability | Every job/page has a traceable ID chain (job → page → snapshot ID) surfaced in all surfaces |

### 6.1 NFR-5 numeric bound (Spike S5 derivation)

Measured on the DOM extraction pipeline (`nyx-bench extract-memory`,
child-process-per-size, median of 3, Linux VmHWM; evidence
`docs/phase1/spike-s5-memory.md`): peak RSS 7.6 MiB at 128 KiB,
17.2 MiB at 1 MiB, 62.0 MiB at 5 MiB, 118.0 MiB at 10 MiB —
an incremental slope of ≈11.2 KiB peak per KiB of document over a
≈6 MiB process baseline. The bound **≤ 8 MiB + 16 × document size**
(up to 10 MiB documents) rounds both parameters up from the
measurement (~43% slope headroom) to absorb template/runner
variance while catching regressions beyond ~1.4× current slope.
The interim soak clause (< 1 MB/page retained growth) is unchanged
and remains the leak gate. DOM-only profile: no streaming-pipeline
comparison is claimed.

## 7. Success metrics (product-level)

Adoption & community:
- GitHub stars trajectory (comparable launch-window curves of Crawl4AI/Browser Use as
  reference), contributor count ≥ 30 by v2, ≥ 5 external plugins within 6 months of plugin
  GA.
- SDK downloads (PyPI/npm) month-over-month growth; number of agent frameworks/docs
  referencing Nyx as an integration.

Quality (from NyxBench, `../05-engineering/testing-and-benchmarks.md`):
- Markdown fidelity: ≥ best-in-class on public corpus (measured, not claimed).
- Deterministic extraction F1 ≥ 0.95 on the benchmark suite.
- Crawl success rate ≥ 99% on the politeness-compliant corpus; documented classification of
  blocked categories (transparent, not hidden).

Operator satisfaction:
- Time-to-first-markdown for each persona: P1 < 2 min (install→result on a local HTTP docs site, no first-run browser download), P3 < 10 min
  (Studio, form→CSV; < 5 min is the v1.0 stretch target).
- Zero data-loss incidents in scheduled-job soak tests.

## 8. Release scope split (v1 vs. v2 at a glance)

**v1.0 (Phases 1–3; v0.1–v0.3 are pre-releases):** FR-1..7, 10..13, 15..19, 21..26 (26 minimal: passphrase vault), 28..34 (33=S), 36..42, 43a, 45 (op stub only), 46..48 (Phase 2 / v0.2 slice adopted 15 Dec 2026: FR-46 reprocess P0, FR-47 recall/resources P7, FR-48 elicitation gate P1 — see §5.8) —
i.e., full local engine + API/MCP/SDK/CLI + Studio basics + jobs/schedules/datasets/monitors/
webhooks + sessions/actions/profiles/live-view + deterministic extraction ladder.

**v2.0/v2.x (Phases 4–5):** FR-8, 9, 14, 20, 26 (full: OS keychain), 27, 35, 43b, 44, 45 (provider adapters) — cluster mode, PDF,
CDP-attach compatibility, full vault, agent fleets, stealth sidecar, search adapters, multi-tenancy.

## 9. Risks to requirements (pointers)

The risk register (`../06-delivery/risks.md`) holds the full list; the requirements most at
risk are FR-2 (engine-selection heuristics misfire on SPAs — mitigation: explicit
`render: always|auto|never`), NFR-3/5 (Rust perf claims must be proven, not asserted —
mitigation: NyxBench gates releases), and FR-25 (CDP screencast bandwidth on slow links —
mitigation: adaptive JPEG quality, inter-frame diffs).
