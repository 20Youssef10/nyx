# Nyx — System Architecture

> How the single-binary engine is decomposed, how the pieces talk, and how it deploys from
> laptop to cluster. Crate-level boundaries are normative for implementation; diagrams are
> Mermaid and render on GitHub. Decisions are justified in `../04-adrs/`.

---

## 1. Architecture overview

Nyx is one Rust binary (`nyx`) whose behavior changes by subcommand. Internally it is a
layered set of library crates; the binary is a thin shell that wires them into three
personalities: **direct** (CLI engine embedded), **serve** (long-lived HTTP + scheduler +
dashboard), and **mcp** (stdio/HTTP protocol server). One process, one storage stack, one
engine — never a constellation of microservices unless the operator asks for cluster mode.

```mermaid
flowchart TB
    subgraph S["Surfaces (nyx binary personalities)"]
        CLI["CLI subcommands<br/>scrape/crawl/extract/session/job/..."]
        HTTP["HTTP API<br/>axum :7410"]
        MCP["MCP server<br/>stdio + streamable HTTP"]
        STUDIO["Nyx Studio<br/>bundled web dashboard"]
    end

    subgraph I["Interface layer (nyx-iface)"]
        IF["Typed interface definitions<br/>(jobs, options, results)<br/>generates REST/MCP/CLI/SDK shapes"]
    end

    subgraph P["Platform services"]
        JOBS["nyx-jobs<br/>queue · scheduler · webhooks"]
        AUTH["nyx-auth<br/>principals · scopes · budgets"]
        MON["nyx-monitors<br/>change detection"]
    end

    subgraph E["Engine"]
        CRAWL["nyx-crawl<br/>frontier · politeness · dedup"]
        FETCH["nyx-fetch<br/>HTTP client · retries · cache"]
        RENDER["nyx-render<br/>CDP browser pool · contexts"]
        EXTRACT["nyx-extract<br/>markdown · ladder · chunking"]
    end

    subgraph EXT["Extensions"]
        PLUG["nyx-plugin-api (types, v1)<br/>nyx-plugin-runtime (WASM, v2)"]
        EREBUS["nyx-erebus sidecar (v2, optional)<br/>stealth · proxies · CAPTCHA adapters"]
        LLM["LLM strategies (BYO endpoint)"]
    end

    STORE["nyx-store<br/>SQLite (default) · Postgres/S3"]
    BLOB["Blob store (content-addressed)"]

    S --> I --> P --> E
    E --> STORE
    E --> BLOB
    P --> STORE
    EXTRACT --> PLUG
    FETCH --> EREBUS
    RENDER --> EREBUS
    EXTRACT --> LLM
```

Key invariants:

1. **All surfaces drive the same interface layer** (`nyx-iface`). REST routes, MCP tools, CLI
   subcommands, and SDK methods are projections of the same typed operations — a job submitted
   via MCP is inspectable from Studio and scriptable from the CLI, with one authz model.
2. **The engine never talks to the network for its own needs.** Only user-directed fetches
   and explicitly-configured LLM/search providers make outbound calls (NFR-9).
3. **Everything persists through `nyx-store`.** No service keeps meaningful state in RAM
   that is not also committed (WAL by default) — so a crashed laptop crawl resumes.

## 2. Crate map (normative)

| Crate | Responsibility | Key dependencies (allowed) |
|---|---|---|
| `nyx-iface` | Typed interface definitions: operation inputs/outputs, job specs, error model, pagination, events. The single source for REST/MCP/CLI/SDK shape generation. | serde, schemars |
| `nyx-fetch` | HTTP fetcher: connection pooling, redirect policy, robots.txt client, conditional GET, retry/backoff, SSRF guard, size/type guards. | reqwest, hickory-dns, tokio |
| `nyx-render` | Engine-agnostic browser runtimes: `BrowserRuntime` capability trait (navigate/act/extract/screenshot/intercept/HAR/screencast/PDF/profiles, capabilities declared per adapter; no engine-protocol types above the trait) + adapter crates — Chromium/CDP is the v1 reference adapter, BiDi and out-of-process driver adapters plug in behind the same trait | chromiumoxide (pinned 0.9.x; brings its own WebSocket transport) |
| `nyx-crawl` | Crawl orchestration: frontier (priority queue), per-host politeness, URL canonicalization, SimHash dedup, crawl strategies (full/sitemap/batch/map). | nyx-fetch, nyx-render, url |
| `nyx-extract` | Content pipeline: HTML sanitize/readability → markdown; extraction ladder; chunking; filters; token estimation. | lol_html, scraper, quick-xml |
| `nyx-jobs` | Job/queue/scheduler: persistent queue (SQLite/PG), retries, cron engine, webhook dispatcher (HMAC), run lifecycle + event log. | nyx-store, cron-schedule |
| `nyx-store` | Storage traits + impls: SQLite (default), Postgres, S3-compatible blob store; migrations; content-addressed blobs; GC. | sqlx (SQLite + Postgres), object_store |
| `nyx-auth` | Principals, API keys, scopes, budgets, audit log. | nyx-store, argon2 |
| `nyx-monitors` | Watch sets, SimHash diffing, structured diffs, monitor events. | nyx-store, nyx-extract, nyx-jobs (webhook dispatch) |
| `nyx-plugin-runtime` *(v2 GA)* | WASM Component Model host: sandboxed plugin loading, capability grants, narrow host functions (fetch/store/extract via `nyx-iface` ops). | wasmtime, wit-bindgen (single pinned WASI snapshot) |
| `nyx-plugin-api` | Plugin trait/WIT *types* only (strategy/pipeline interfaces); no engine deps. Internal strategies in v1; external WASM plugins in v2. | nyx-iface (types only) |
| `nyx-mcp` | MCP protocol server: stdio + Streamable HTTP; tool projection from `nyx-iface`. | rmcp (official SDK, pinned 3.x) |
| `nyx-server` | axum app: REST v1, SSE, OpenAPI 3.1 (generated), static Studio assets, Prometheus metrics. | axum, utoipa |
| `nyx-cli` | Binary shell: subcommands, TOML config/profiles, TTY progress rendering. | clap, nyx-* |
| `nyx-erebus` *(optional, v2)* | Stealth **sidecar** (separate native artefact, operator-installed): proxy routing, fingerprint consistency, patched-runtime adapters, CAPTCHA adapters. Never linked into the default `nyx` binary; outside the WASM sandbox. | local sidecar protocol (`nyx-plugin-api` types) only — no direct `reqwest` egress bypassing `nyx-fetch` |

Dependency direction is strictly downward: surfaces → iface → platform → engine → store. Documented exceptions: `nyx-crawl → fetch/render` (orchestrator) and `nyx-monitors → nyx-jobs` (webhook dispatch only).
`nyx-erebus` hooks in via the local sidecar protocol (`nyx-plugin-api` types).
Interceptor traits are owned by `nyx-fetch`/`nyx-render`; erebus never patches core and never bypasses `nyx-fetch` egress policy.

## 3. Runtime data flow

### 3.1 Scrape (synchronous fast path)

```mermaid
sequenceDiagram
    participant U as CLI / SDK / MCP
    participant I as nyx-iface
    participant F as nyx-fetch
    participant R as nyx-render
    participant X as nyx-extract
    participant S as nyx-store

    U->>I: Scrape(url, formats, opts)
    I->>F: fetch(url) with robots + politeness + cache
    alt JS needed or render=always
        F->>R: render via CDP context
        R->>R: wait_for, settle detection, capture HAR
        R-->>F: rendered HTML + meta
    end
    F->>S: snapshot(content-addressed) + conditional GET bookkeeping
    F->>X: page object
    X->>X: sanitize → readability → markdown / extraction ladder
    X->>S: page record + artifacts (screenshots, links, tokens)
    X-->>U: ScrapeResult (markdown, json, html, links, metadata)
```

### 3.2 Crawl (job-based path)

```mermaid
sequenceDiagram
    participant U as Any surface
    participant J as nyx-jobs
    participant C as nyx-crawl
    participant F as nyx-fetch
    participant S as nyx-store
    participant W as webhook consumer

    U->>J: submit CrawlJob(spec) [idempotency key]
    J->>S: persist job (queued)
    loop worker ticks
        J->>C: tick(job) → next batch (politeness-gated)
        C->>F: fetch/render pages
        C->>S: snapshots, dataset items (dedup)
        C-->>J: progress events
        J-->>U: SSE progress (pages, bytes, found)
        J->>W: job events (on webhooks configured)
    end
    J->>S: job completed + stats
```

### 3.3 Browser session (interactive path)

```mermaid
sequenceDiagram
    participant A as Agent / user / Studio
    participant H as HTTP / MCP / Studio WS
    participant R as nyx-render
    participant P as nyx-store (profiles)

    A->>H: create_session(profile?, budget?)
    H->>P: load/prepare profile (encrypted)
    H->>R: new CDP context
    loop actions
        A->>H: action {navigate|click|fill|wait_for|extract|screenshot|evaluate}
        H->>R: execute via CDP
        R-->>H: ActionResult + screenshot refs
        H-->>A: streamed result / Studio live view
    end
    A->>H: close_session(save_profile=true)
    H->>P: persist profile diff
```

## 4. Deployment topologies

### 4.1 Local (default)

```
laptop$ nyx scrape https://example.com        # engine embedded, ~/.nyx/nyx.db
laptop$ nyx mcp                               # stdio MCP for Claude Code etc.
laptop$ nyx serve                             # API + Studio + scheduler on :7410
```

One process per surface at a time; all share `~/.nyx/` (SQLite + blobs + config). The `serve`
process is optional: CLI and stdio MCP can operate engine-direct against the same DB (SDKs never touch the DB — they launch or call `serve`, ADR-0001). SQLite WAL admits many readers plus one writer at a time across processes; `nyx-store` serialises writes per process and claims queued jobs atomically (lease columns in **all** backends), with bounded `SQLITE_BUSY` retry.
Only `nyx serve` fires schedules (scheduler lease). Jobs submitted to a short-lived personality progress only while that process — or a concurrently running `serve` claiming the queue — lives. Managed browser runtimes download on first use only if the operator chooses the managed path (using an installed browser is equally supported) to
`~/.nyx/runtimes/` (pinned, content-hashed).

### 4.2 Single-node self-host (team server)

```
docker/host:  nyx serve --mode server
  ├─ HTTP API :7410 (reverse-proxied, TLS by operator)
  ├─ Studio (same port, /ui)
  ├─ Scheduler + webhooks
  └─ storage: Postgres (state) + S3-compatible (blobs) or local disk
```

Principals + API keys gate access; budgets protect the box; Prometheus metrics exported.
Same binary, `--mode server`, config from `nyx.toml`.

### 4.3 Cluster (v2, same API)

```
        ┌── coordinator (nyx serve --mode cluster: scheduler, frontier state in PG) ──┐
        │                                                                              │
w1..wN: nyx worker --mode worker   (fetch/render/extract pool, heartbeats, job leases)
```

Postgres-backed frontier/queue with job leases (optional Redis accelerator, never required — ADR-0005); workers run as `nyx worker --mode worker`;
no separate code path in the API — REST/MCP/SDK are unaware of cluster size.

### 4.4 Managed-browser interop

`nyx` can drive external CDP endpoints (any `ws://` CDP URL — e.g., a company's own browser
grid or a Steel-style remote browser): session spec includes `cdp_endpoint`. This keeps Nyx
engine-complete while interoperating with fleets people already run.

## 5. Process & concurrency model

- **Async runtime:** tokio, work-stealing pool sized `min(cores, 16)` by default for engine
  work; the HTTP server and MCP server share the pool; browser CDP connections are
  long-lived WebSocket tasks.
- **Browser pool:** contexts are the concurrency unit for anonymous/public work: one Chromium
  process per `nyx serve` host N isolation contexts. **Credentialed profiles always run in a dedicated browser process** (process-per-profile), never in the shared pool. Crawl-render contexts are recycled
  after `max_context_lifecycle` navigations (default 50); interactive sessions recycle on TTL/memory, not page count — to prevent state bleed and memory
  growth — the known failure mode of long-lived automated browsers.
- **Politeness governor:** per-host token bucket shared across all jobs in the process — a
  crawl can never exceed the per-host rate even with 100 workers.
- **Memory guards:** page HTML > `max_page_bytes` (default 10MB) → streamed to blob, DOM
  pipeline operates on a streaming reader (lol_html) rather than full-buffer where possible.
- **Crash safety:** job state transitions are transactional (SQLite WAL / PG); every in-
  flight page is idempotent by URL+job key, so recovery re-enqueues without duplicates.

## 6. Interface projection (how one definition becomes five surfaces)

`nyx-iface` defines operations like:

```rust
// nyx-iface (illustrative)
#[op(id = "crawl.start", kind = job)]
pub struct StartCrawl {
    pub spec: CrawlSpec,           // seeds, include/exclude, limits, render mode, formats
    pub schedule: Option<CronExpr>,
    pub dataset: DatasetRef,
}

#[result]
pub struct CrawlStarted { pub job_id: JobId, pub stream: EventStream }
```

From each `op`, surfaces are derived as follows. The mechanism is deliberately hybrid — generating *all* surfaces from one definition was assessed and rejected for SSE/binary/CLI behaviours (Spike S2 validates this design on two representative ops before Phase 1):

1. REST: OpenAPI is rendered once in `nyx-server` via utoipa against the `nyx-iface` types and committed; CI asserts schemars and OpenAPI schemas agree per operation. `POST /v1/crawl` → 202 + job (idempotency via `Idempotency-Key` header),
   `GET /v1/jobs/{id}`, `GET /v1/jobs/{id}/events` (SSE).
2. MCP tool: `crawl_start` as an rmcp `#[tool]` handler mapping `nyx-iface` types (tool schemas snapshot-tested against schemars output); progress on the response stream;
   tool result = same `CrawlStarted` payload.
3. CLI: hand-written clap commands in `nyx-cli` mapping `nyx-iface` types, with contract tests asserting flags/outputs match the op definitions; live TTY progress; `--json` for scriptability.
4. SDK: `client.crawl.start(spec)` + `client.jobs.watch(id)` in Python and TypeScript,
   typed models generated from the committed OpenAPI document (pinned generator chosen in Spike S2) plus hand-written SSE/binary/batch layers.
5. Studio: hand-built forms for the core operations in v1, parity contract-tested against the op schemas (schema-generated forms are a v2 consideration). v1 ships
   hand-built forms for the 6 core operations).

This is the mechanism that makes ADR-0007 ("MCP co-equal, not a wrapper") mechanically true.

## 7. Storage & data path

Details in `data-model.md`; architecture-relevant facts:

- SQLite (default, WAL, `busy_timeout`) handles: jobs, schedules, datasets, principals,
  monitors, snapshot index. Blobs (HTML, screenshots, HAR, PDFs) are content-addressed
  files under `~/.nyx/blobs/ab/cd/<sha256>` — the DB stores refs. This keeps the DB small
  and makes caches/dedup trivially correct.
- Server mode flips the same traits to Postgres + S3-compatible object store (object_store
  crate) with zero code change in callers.
- The snapshot cache is the backbone of conditional GET, monitors (diff), dataset dedup
  (SimHash bands stored per snapshot), and MCP cheap-reads (FR: cache `use|revalidate`).

## 8. Security architecture (summary; full doc in `../05-engineering/security-and-compliance.md`)

- SSRF guard on **both** fetch and render paths (deny loopback/link-local/private by default; explicit
  `allow_private_hosts` for internal crawls).
- Three principal kinds, never conflated: interactive **owner** (local CLI / loopback Studio), provisioned **agent** principals (stdio MCP `--agent`, scoped + budgeted), and server principals (API keys).
  confirmation for destructive ops).
- MCP elicitation gate (FR-48, Phase 2): consequential MCP operations (`api-spec.md` §4.3) require form-mode elicitation confirmation (MCP 2026-07-28 MRTR) before execution and **fail closed** on decline/timeout/no client support; the Studio confirmation UI is the manual path (owner decision D2). Secrets are never requested via an MCP form, and page content can never satisfy the gate.
- Profiles/credentials encrypted at rest (libsodium sealed boxes; passphrase-sealed vault in v1, OS keychain in v2 —
  see `security-and-compliance.md` §5).
- Plugin sandbox (v2 runtime; v1 ships the internal trait slot only — FR-43a/b): WASM with explicit capabilities; no ambient authority; per-plugin
  resource caps (fuel/bytes).
- Stealth sidecar isolation: erebus is a separate operator-installed native artefact, never linked into the default binary and outside the WASM sandbox; enabling requires config
  acknowledgment; every run under it stamps `stealth: true` in audit records (honest logs).

## 9. Failure modes & degradation

| Failure | Behavior |
|---|---|
| Target slow/hangs | Per-page timeout (default 20s) → retry ladder with jitter → page marked failed; job continues |
| Chromium crash | Context supervisor respawns browser, replays in-flight page actions idempotently; job continues |
| DB lock contention (local, multiple surfaces) | WAL + per-process serialised writer + bounded `SQLITE_BUSY` retry; on timeout the operation fails with a retryable `storage_busy` error — **never** an orphan-blob degraded mode |
| Disk pressure | Blob GC per the retention classes in `data-model.md` §5 (two-phase mark/sweep with trash window); refusal + clear error when below minimum free space |
| Cluster worker death | Lease expiry → job batch re-enqueued; idempotent page keys prevent duplicates |
| MCP client disconnect mid-job | Jobs persist; client re-attaches by job_id; stdio personality warns on kill with active jobs |

## 10. What this architecture deliberately is not

- **Not microservices.** No service mesh, no sidecars, no message broker in the default
  topology. Cluster mode exists for crawl-scale, implemented as worker leases over
  Postgres (optional Redis accelerator, never required) — chosen precisely because Postgres is already required there.
- **Not a browser-company monolith.** Rendering is one engine stage with a clean trait
  boundary, so browser runtimes (Chromium variants today; others later) and remote CDP
  fleets are interchangeable.
- **Not polyglot-core.** Python/TypeScript appear only as SDK surfaces (ADR-0001). The
  project defends itself from "just add a Node service for X" by making the CDP layer
  complete in Rust.
