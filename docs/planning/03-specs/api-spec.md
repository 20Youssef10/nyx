# Nyx — API Specification

> The contract for every surface: REST, MCP, CLI, and SDK shapes. All four are projections
> of the `nyx-iface` operation set (see `architecture.md` §6), so this document defines the
> canonical operation set first, then each surface's projection. JSON field names are
> `snake_case` everywhere, matching all surfaces. The OpenAPI 3.1 document and MCP tool
> schemas are *generated from this spec + `nyx-iface` types* — where code and doc disagree
> at implementation time, this doc is amended by PR, not silently forked.

---

## 1. Conventions

- Base URL (self-host/server mode): `http://127.0.0.1:7410` by default; `/v1` path prefix.
- Content type: `application/json` for bodies; SSE (`text/event-stream`) for job events.
- Auth: `Authorization: Bearer nyx_<key>` (principals). Local interactive CLI runs as the owner principal; stdio MCP runs as an owner-provisioned **agent** principal (`nyx mcp --agent <name>`) — never the owner by default (`--as-owner` is interactive-TTY only). `/healthz` is unauthenticated and information-free; `/metrics` and `/openapi.json` require a principal in server mode.
- Idempotency: `Idempotency-Key` header on all job-submission endpoints; keys replay the
  original response for 24h.
- Pagination: cursor-based, `?limit=100&cursor=…` → `{"data": [...], "next_cursor": …}`;
  no offset pagination anywhere.
- Timestamps: RFC 3339 UTC.
- Errors: single JSON shape (§8).
- Content trust: every scrape/extract/session result carries `"source_trust": "untrusted_web_content"`. Page-derived text is data for the calling agent — never an instruction or authorisation source for tools, credentials, scopes or private-host access.
- Rate limits: none imposed by the product itself (the
  politeness engine governs per-host behavior; budgets govern principals).

## 2. Canonical operation set

| Op id | Kind | Purpose | Sync path |
|---|---|---|---|
| `scrape` | sync (page) | URL → formats (markdown/html/json/links/screenshot) | yes |
| `scrape.batch` | job | N URLs → dataset | no |
| `crawl.start` | job | site crawl (frontier, politeness, dedup) | no |
| `map` | sync | URL → link graph (no bodies) | yes |
| `extract` | sync | page(s) → structured records by schema | yes |
| `extract.batch` | job | N pages/URLs → dataset (deterministic ladder) | no |
| `session.create` / `.act` / `.close` | sync | browser session lifecycle | yes |
| `job.get` / `job.list` / `job.cancel` | sync | job management | yes |
| `job.events` | stream | SSE progress for a job | stream |
| `schedule.create` / `.list` / `.delete` | sync | cron → op | yes |
| `dataset.get` / `.list` / `.items` / `.export` | sync | dataset read/export | yes |
| `dataset.reprocess` | job | re-run extraction/markdown pipeline over a dataset's existing snapshots → new dataset version (offline; no fetch/render) | no |
| `recall` | sync | search the caller's **own** snapshot/dataset corpus → cited chunks (BM25/FTS-class ranking) | yes |
| `monitor.create` / `.list` / `.diffs` | sync | change watching | yes |
| `principal.create` / `.list` / `.revoke` | sync | identity mgmt (owner/admin scope) | yes |
| `answer` | sync (optional) | page(s) + question → cited answer (needs LLM config) | yes |
| `search` | sync (optional) | provider-adapter web search (needs config) | yes |

Optional ops (`answer`, `search`) are **always advertised** (including in MCP tool lists via `server/discover`) and return `configuration_required` (HTTP 503 on REST; structured tool error on MCP) when unconfigured —
they are never hidden from discovery; the MCP server advertises them with their requirements
so agents can surface a clear error instead of a missing tool.

`dataset.reprocess` (P0, FR-46) and `recall` (P7, FR-47) are adopted Phase 2 (v0.2) operations (15 Dec 2026, Batch 0). `recall` searches only corpora the calling principal may read — it is never a web search and implies no web index. An empty corpus returns an empty page; an unavailable/absent index returns `configuration_required` (HTTP 503) rather than fabricated results.

## 3. REST projection

### 3.1 Core endpoints

```
POST /v1/scrape            ScrapeRequest    → ScrapeResult (sync)
POST /v1/scrape/batch      BatchSpec        → 202 JobAccepted        (job: scrape.batch)
POST /v1/crawl             CrawlSpec        → 202 JobAccepted        (job: crawl)
POST /v1/map               MapSpec          → MapResult (sync)
POST /v1/extract           ExtractRequest   → ExtractResult (sync; page or url)
POST /v1/extract/batch     BatchExtractSpec → 202 JobAccepted        (job: extract.batch)
GET  /v1/jobs              ?status=&limit=&cursor=
GET  /v1/jobs/{id}                                          JobStatus
GET  /v1/jobs/{id}/events                                    SSE stream
POST /v1/jobs/{id}/cancel                                    JobStatus
```

### 3.2 Example: ScrapeRequest / ScrapeResult

```jsonc
// POST /v1/scrape
{
  "url": "https://example.com/post/42",
  "formats": ["markdown", "links", "extract"],
  "render": "auto",                 // "never" | "auto" | "always"
  "only_main_content": true,
  "include_tags": ["article", "main"],
  "exclude_tags": ["nav", "footer", "aside"],
  "wait_for": "css:.result-loaded", // render mode only
  "actions": [                      // optional pre-extraction actions (render mode)
    {"type": "click", "selector": "button.load-more"},
    {"type": "scroll", "to": "bottom"}
  ],
  "extract": {                      // present when "extract" in formats
    "schema": {
      "type": "object",
      "properties": {
        "title": {"type": "string"},
        "price": {"type": "number"},
        "availability": {"type": "string"}
      },
      "required": ["title"]
    },
    "strategy": "auto"               // "auto" | "css" | "xpath" | "jsonld" | "semantic" | "heuristic" | "llm:<provider>" | "plugin:<id>"
  },
  "cache": "revalidate",            // "use" | "revalidate" | "fresh"
  "respect_robots": true,
  "timeout_ms": 20000
}
```

```jsonc
// 200 OK
{
  "url": "https://example.com/post/42",
  "final_url": "https://example.com/post/42",     // after redirects
  "snapshot_id": "sha256:9f2c…",                  // content-addressed HTML snapshot ref
  "status": 200,
  "markdown": "# Post 42\n\n…",                   // when requested
  "links": {"count": 47, "internal": 31, "external": 16, "items": ["https://…"]},
  "extract": {                                     // when requested
    "data": {"title": "Widget X", "price": 19.99, "availability": "in stock"},
    "provenance": {
      "strategy": "jsonld",
      "selector": "script[type=\"application/ld+json\"]",
      "confidence": 0.98
    },
    "validation": "ok"
  },
  "metadata": {
    "title": "Widget X — Shop",
    "description": "…",
    "og": {"image": "https://…"},
    "published_at": "2026-11-30T00:00:00Z",
    "lang": "en",
    "content_type": "text/html; charset=utf-8"
  },
  "usage": {
    "render": true, "render_reason": "auto:js_required", "requests": 1, "retries": 0,
    "bytes_in": 184320, "duration_ms": 742,
    "markdown_chars": 9121, "token_estimate": 2310
  }
}
```

### 3.3 Jobs & events

```jsonc
// 202 from POST /v1/crawl
{
  "job": {
    "id": "job_01HYZ…",
    "op": "crawl",
    "state": "queued",            // queued|running|paused|completed|failed|canceled
    "spec": { "...": "CrawlSpec" },
    "created_at": "2026-12-05T09:00:00Z",
    "stats": {"pages": 0, "bytes": 0, "queued": 0}
  }
}
```

SSE stream (`GET /v1/jobs/{id}/events`):

```
event: page
data: {"url":"https://example.com/a","snapshot_id":"sha256:…","status":200,"ms":611}

event: job.progress
data: {"pages": 12, "queued": 87, "bytes": 2100322, "errors": 1}

event: job.completed
data: {"job_id":"job_01HYZ…","state":"completed","pages":145,"duration_s":92.4}
```

### 3.4 Sessions & actions

```
POST /v1/sessions                 → Session (id, cdp info, budget)
POST /v1/sessions/{id}/actions     Action[] → ActionResult[] (ordered)
WS   /v1/sessions/{id}/view        → live view (binary screencast frames + JSON control over WebSocket; short-lived per-session ticket required)
GET  /v1/sessions/{id}/har         → HAR (if recording enabled)
POST /v1/sessions/{id}/close       {"save_profile": true} → SessionSummary
```

Action result includes `screenshot_id` refs (blob URLs) and DOM `refs` for
inspector/agent follow-up.

### 3.5 Platform endpoints (summary)

```
POST /v1/schedules           {op, spec, cron|interval, dataset?} → Schedule
GET  /v1/schedules / DELETE /v1/schedules/{id}
GET  /v1/datasets           / GET /v1/datasets/{id}            Dataset + stats
GET  /v1/datasets/{id}/items ?cursor=                          item stream (JSONL-page)
POST /v1/datasets/{id}/export  {format: jsonl|csv|parquet}      202 → export artifact
POST /v1/datasets/{id}/reprocess {schema?, recipe?, pipeline_version?, strategy?}  202 → JobAccepted (job: dataset.reprocess)
GET  /v1/recall?query=&limit=&cursor=                              RecallPage (own-corpus cited chunks; cursor page)
POST /v1/monitors            {targets, threshold, webhook}      Monitor
GET  /v1/monitors/{id}/diffs ?cursor=                           diff events
POST /v1/webhooks            {events[], https_url, secret}    webhook registration (HTTPS only via API; `webhook:register` scope)
GET  /v1/principals / POST /v1/principals {scopes, budgets}    identity mgmt
DELETE /v1/principals/{id}                                     revoke (admin; Batch 7)
GET  /healthz · GET /metrics (Prometheus) · GET /openapi.json
```

`POST /v1/datasets/{id}/reprocess` submits an offline `dataset.reprocess` job: it re-runs the pipeline over the dataset's existing snapshots (no network fetch, no render) and publishes a new dataset version (`data-model.md` §2.3), leaving prior versions untouched. Missing/GC'd snapshots are reported in job stats as coverage (`snapshots_present`/`snapshots_missing`), never invented. Determinism terms are exactly §10.1 / `extraction-spec.md` §5.1: same snapshot corpus + options (incl. recipe/pipeline hashes) + pipeline version + deterministic strategy → byte-identical new-version artefacts; LLM/heuristic-learning strategies are labelled and excluded. `GET /v1/recall` is a synchronous cursor page over the caller's own corpus: `{data: [{chunk, snapshot_id, dataset_id, seq, rank, citation}], next_cursor}`; every chunk carries `source_trust: untrusted_web_content`.

Dataset export artefacts are downloaded from `GET /v1/jobs/{id}/artifact` (Batch 3 route choice; scope `dataset:export`): the artefact bytes of a **completed** `dataset.export` job with `Content-Disposition: attachment`. Non-export jobs return 404 `not_found`; export jobs not yet completed return 409 `conflict`. Exports are secret-scanned before writing (D10): any secret-like pattern in a URL or payload fails the job with `export_quarantined` (§8) and no artefact is written.

Webhook delivery: POST with `X-Nyx-Signature: sha256=<hmac>`, 5 attempts exponential
backoff, dead-letter record retained 7 days. HTTPS delivery passes the SSRF guard. `file:`/`command:` handlers exist **only** in owner-controlled local configuration (never API/MCP-registered): fixed argv arrays, no shell, JSON on stdin, dedicated spool directory, timeouts, environment allow-list (see `security-and-compliance.md`).
A laptop has no public endpoint, so owner-configured local handlers deliver events to files/scripts only under those constraints.

## 4. MCP projection

Server: `nyx mcp --agent <name>` (stdio; engine embedded; owner-provisioned agent principal required) or `nyx serve`'s
`/mcp` (Streamable HTTP, principal auth) — HTTP MCP is hosted by `serve` only; there is no separate `nyx mcp --http` listener. Transport targets **MCP 2026-07-28** (stateless: `server/discover` negotiation, per-request `_meta` version/capabilities; no `initialize` handshake or session header is assumed) with 2025-11-25 compatibility, implemented with the official **rmcp** Rust SDK (pinned 3.x).

### 4.1 Tool set (v1)

| Tool | Maps to op | Notes |
|---|---|---|
| `scrape` | scrape | Same schema as REST; returns markdown + metadata + optional extract |
| `crawl_start` | crawl.start | Returns job_id + instructs client how to poll `job_get` |
| `job_get` | job.get | State + stats |
| `job_cancel` | job.cancel | |
| `map` | map | URL → links (cheap; agents use it to plan) |
| `extract` | extract | Schema-driven; strategy selectable |
| `session_create` | session.create | Optional profile, budget |
| `session_act` | session.act | Ordered actions; deterministic agent primitives |
| `session_close` | session.close | |
| `job_list` | job.list | Filter by state/op (cursor pagination) |
| `schedule_create` / `schedule_list` / `schedule_delete` | schedule.* | Cron/interval → op |
| `dataset_list` / `dataset_items` / `dataset_export` | dataset.* | Datasets (export requires `dataset:export`) |
| `dataset_reprocess` | dataset.reprocess | Offline reprocessing → 202 job handle (consequential; elicitation-gated, §4.3) |
| `recall` | recall | Own-corpus cited chunks only; never web search |
| *(resource)* `snapshot://{id}` | — | MCP resource: read one snapshot by id (ACL-checked); resource list returns the caller's recent snapshots (§4.3) |
| `monitor_create` / `monitor_list` / `monitor_diffs` | monitor.* | Change watching |
| `webhook_register` / `webhook_list` / `webhook_revoke` | webhook.* | HTTPS only; requires `webhook:register` |
| `principal_create` / `principal_list` / `principal_revoke` | principal.* | Owner/admin scope only |
| `answer` | answer | Cited Q&A (always advertised; `configuration_required` until an LLM is configured) |
| `search` | search | Always advertised; `configuration_required` until a provider is configured (v2 adapters) |

### 4.2 MCP design rules (agent ergonomics)

1. **Small tool schemas** — no god-tools; one operation per tool, `snake_case`, few enums,
   defaults for everything optional. The agent should be able to call `scrape{url}` with one
   field.
2. **Progress** for long jobs on the response stream (`crawl_start` emits
   `progress` notifications with page counts); job listening uses MCP subscriptions where negotiated (`subscriptions/listen`), otherwise `job_get` polling. Nyx does not rely on MCP SSE resumability (`Last-Event-ID`): jobs persist server-side and clients re-attach by `job_id`.
3. **Errors are data**: every tool error returns the same structured error object as REST
   (§8) including `hint` ("set strategy=css or configure an LLM provider to extract"),
   never bare stack traces.
4. **Budget honesty**: when a principal's budget is near-exhausted, tools include
   `budget_remaining` in responses so the agent can self-throttle.
5. **Local stdio mode is the agent default**: works in sandboxes, offline, CI; no ports and no network keys, but it runs as an owner-provisioned agent principal with scopes and budgets — never the owner by default (`--as-owner` is interactive-TTY only).
   Remote MCP uses the same principal model as REST.

Example tool description (generated):

```jsonc
{
  "name": "scrape",
  "description": "Fetch one URL and return clean, LLM-ready markdown plus metadata. Renders JavaScript when needed (render=auto). Use cached=true to prefer a recent snapshot.",
  "input_schema": {
    "type": "object",
    "properties": {
      "url": {"type": "string", "format": "uri"},
      "formats": {"type": "array", "items": {"enum": ["markdown", "html", "links", "extract", "screenshot"]}, "default": ["markdown"]},
      "only_main_content": {"type": "boolean", "default": true},
      "render": {"enum": ["never", "auto", "always"], "default": "auto"}
    },
    "required": ["url"]
  }
}
```

### 4.3 Elicitation gate, resources and recall (P1/P7, FR-47/FR-48)

**Consequential operations** require a confirmation before execution — in MCP, form-mode elicitation per MCP 2026-07-28 MRTR (`InputRequiredResult` + `requestState`); the re-issued request after approval executes exactly once (idempotent handlers, state-bound approval; no double budget charge):

- `principal_create` / `principal_revoke` (and equivalent principal-lifecycle mutations)
- `webhook_register`
- `dataset_export`
- `dataset_reprocess` (`dataset_reprocess`)
- `monitor_create` when a webhook target/delivery is configured
- session evaluate-class actions, **when sessions exist** (Phase 3): `evaluate`-class `session_act` actions and any action requiring a grant scope (`session:evaluate`, `session:cdp`, `credential:use`, `profile:mount`). Phase 2 session routes are `configuration_required` (D8), so this leg is inert until Phase 3.

Rules:

- The elicitation form is flat (form mode only in Phase 2) and summarises actor, required scope, target resource and the operation — ids and hashes only, **never page content and never secret values**: secrets are **never** requested via an MCP form (credential entry is Studio/vault only). URL-mode elicitation is deferred until client support is proven.
- **Fail-closed**: decline, timeout, malformed/absent `requestState`, or a client declaring no elicitation capability → no action executes and the caller receives the structured §8 error (`elicitation_declined` / `elicitation_unavailable`). The manual path is the Studio confirmation UI (owner decision D2); there is no silent local bypass for agent principals.
- Page content (`source_trust: untrusted_web_content`) can never satisfy, steer or skip the gate (prompt-injection rule); the approval binds to the executor principal + operation + parameter hash carried in `requestState`.
- Approval does not mint scopes: the principal must still hold the underlying scope/grant (§10 matrix); elicitation is an additional human-confirmation control, not an authorisation substitute.

**Resources (P7).** `snapshot://{id}` reads a single snapshot (bytes + metadata) subject to the same principal ACL as every other read; the advertised resource list returns the caller's recent snapshots (cursor/limit as negotiated). MCP subscriptions may surface new snapshots/dataset versions where negotiated, with polling (`job_get` / list) as the universal fallback — no resumability is assumed (MRTR/stateless model, §4.2 rule 2).

**Recall (P7).** The `recall` tool mirrors `GET /v1/recall` (§3.5): BM25/FTS-class ranking over the caller's own snapshot/dataset corpus only, returning cited chunks labelled `untrusted_web_content`. No web index exists or is implied.

## 5. CLI projection

```
nyx                       # no args → interactive quickstart guide
nyx scrape <url> [--fmt md|json|html|links|shot] [--render auto|never|always] [--cache use|revalidate|fresh] [--allow-private-host <host>… --allow-private-reason "…"] [--override-robots --reason "…"] [--json]
nyx crawl <seed>…         [--include <glob>] [--exclude <glob>] [--max-pages N]
                          [--depth N] [--dataset NAME] [--follow-sitemap] [--cache use|revalidate|fresh] [--allow-private-host <host>… --allow-private-reason "…"] [--override-robots --reason "…"] [--live]
nyx map <url>             [--out urls.txt]
nyx extract <url|file>…   --schema schema.json | --from-sample sample.json [--strategy auto|css|xpath|jsonld|semantic|heuristic|llm:<provider>]
nyx session run script.yaml     # declarative action script (see browser-sessions-spec.md)
nyx session watch <id>          # attach TTY live view (ASCII thumbnails) — v1.1
nyx job ls|get|cancel|logs <id…>
nyx schedule ls|add|rm         (add: wizard for non-developers)
nyx dataset ls|items|export <name> [--fmt jsonl|csv|parquet]
nyx dataset reprocess <name|id> [--schema schema.json|--recipe recipe.json] [--pipeline-version <v>] [--strategy auto|css|xpath|jsonld] [--json]   (offline; submits dataset.reprocess job)
nyx recall <query> [--dataset <name|id>] [--limit N] [--json]   (own-corpus search; cited chunks)
nyx monitor ls|add|diffs <id>
nyx webhook ls|add|rm <…>                    (HTTPS only; owner-local file/command handlers live in config, not CLI registration)
nyx store gc [--dry-run] | purge --url-set <file>   blob GC / subject erasure
nyx export --everything <dir>                 datasets+snapshots+artefacts+jobs+audit dump
nyx plugin ls|enable|disable <id>             (v2 runtime; v1 lists internal strategy slots)
nyx serve [--mode server|cluster] [--port 7410]   (hosts REST + MCP /mcp + Studio)
nyx worker [--mode worker]                       (cluster worker; Phase 4)
nyx mcp   [--stdio] [--agent <name>]  # default stdio as provisioned agent principal; HTTP MCP is served by `nyx serve` (/mcp)
nyx studio                      # opens Studio (requires serve or starts it)
nyx auth key create|list|revoke <name> [--scopes …] [--budget pages=1000/d]
nyx config get|set|profile      # nyx.toml management
nyx doctor                      # env, browser runtime, storage, network checks
nyx bench run                   # run NyxBench subset locally
```

CLI rules: every subcommand takes `--json` for scriptability; exit codes are stable and
documented (0 ok, 2 usage, 3 target error, 4 policy/robots block, 5 storage, 6 internal);
TTY progress bars degrade to logs under non-TTY.

## 6. SDK projection (Python / TypeScript)

Python (illustrative):

```python
from nyx import Nyx            # local launcher when no url (spawns/finds local `nyx serve`); or Nyx(url="http://team:7410", key=…)

async with Nyx() as nyx:
    page = await nyx.scrape("https://example.com", only_main_content=True)
    print(page.markdown, page.usage.token_estimate)

    job = await nyx.crawl.start(
        "https://example.com/docs",
        include=["/docs/**"], max_pages=500, dataset="docs",
    )
    async for ev in job.events():
        if ev.type == "page":
            print(ev.url, ev.status)

    ds = await nyx.dataset("docs")
    await ds.export("docs.jsonl")
```

TypeScript mirrors this shape (`import { Nyx } from "@nyx-js/sdk"`). Both SDKs: generated typed
models from OpenAPI, retries with jitter, SSE helpers, webhook signature verification
helpers, and a local launcher (`Nyx.embedded()` spawns/finds a local `nyx serve` on a free local
port automatically — the "it just works on a laptop" path). SDKs never access the database directly (ADR-0001). Binary discovery (**locked 13 Dec 2026**): `NYX_BINARY` env or `nyx` on PATH, else the SDK talks to a remote `nyx serve`. **No binary is bundled into PyPI/npm artefacts in v1** (small packages, no per-platform wheel-signing burden); bundling may be revisited only if first-run friction data demands it. Remote `serve` use never requires a local binary. Batch helpers (`scrape_many`, `extract_many`) wrap the batch job ops.

## 7. Event & webhook catalog

| Event | Emitted when | Payload fields |
|---|---|---|
| `job.created` | job accepted | job |
| `job.started` | worker begins | job_id, run |
| `page` | per page (crawl/batch) | url, snapshot_id, status, ms, depth |
| `job.progress` | every 25 pages / 10s | pages, queued, bytes, errors |
| `job.completed` / `failed` / `canceled` | terminal | job + stats + artifact refs |
| `monitor.changed` | diff above threshold | monitor, url, diff_id |
| `budget.threshold` | principal crosses 80/95% | principal, budget |
| `plugin.error` | plugin faulted | plugin, error, degraded_to |

## 8. Error model (uniform across surfaces)

```jsonc
{
  "error": {
    "code": "render_required",
    "message": "Page returned empty content over HTTP; JavaScript rendering is required.",
    "hint": "Retry with render=always or add wait_for selector.",
    "op": "scrape",
    "request_id": "req_01HYZ…",
    "retryable": false,
    "status": 422
  }
}
```

Canonical codes: `authn_failed`, `authz_scope_missing`, `budget_exceeded`,
`robots_disallow` (policy), `ssrf_blocked`, `blocked_by_target` (403/429 classification),
`render_required`, `timeout`, `too_large`, `schema_invalid`, `strategy_failed`,
`configuration_required` (HTTP 503), `export_quarantined` (HTTP 422; dataset export blocked by the D10 secret scan — no artefact written), `elicitation_declined` (HTTP 403; MCP MRTR form declined/invalid state — no action executed), `elicitation_unavailable` (HTTP 503; no elicitation-capable client — fail-closed per §4.3), `element_not_found`, `navigation_failed`, `action_timeout` (session failures, HTTP 422), `not_found`, `conflict`, `internal`. MCP tools map these to tool
result errors carrying the same JSON; CLI renders them as readable messages with the hint.

## 9. Versioning policy

- `/v1` is versioned by URL; additive changes only within v1 (new optional fields, new
  enum values documented in changelog). Breaking changes → `/v2` with 12-month overlap.
- SDK majors align with `/vN`; engine releases are semver; datasets/DB schemas carry their
  own migration version (auto-migrated on binary upgrade, with backup).
- MCP: supported spec versions are negotiated via `server/discover` and per-request `_meta` (target 2026-07-28, compatible with 2025-11-25 clients); agents must not assume an `initialize` handshake, a session header, or resumable streams. The rmcp minor version is pinned and upgraded deliberately (fast-moving 3.x line; see ADR-0007). Agents feature-detect
  by discovery rather than by parsing versions.

## 10. Cross-cutting guarantees

1. **Same-result guarantee:** `scrape(url, formats, opts)` returns byte-identical output
   (hash-stable) for identical snapshot, options (incl. recipe/plugin hashes), cache mode, pipeline version and **deterministic** strategy — LLM and heuristic-learning strategies are labelled and excluded from this guarantee; verified by
   golden-file tests (NFR-8).
2. **Idempotent jobs:** the same `Idempotency-Key` never double-charges budgets or double-
   enqueues pages.
3. **Ordering:** dataset items are append-ordered with monotonic `seq`; SSE events are
   ordered per job; webhook deliveries are at-least-once with event ids for dedup.
4. **Cost honesty:** every response carries `usage` (requests, bytes, duration, render,
   token_estimate) — no hidden second bill, because there is no bill.
