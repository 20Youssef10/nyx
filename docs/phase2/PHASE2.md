# Nyx — Phase 2 execution plan (Platform & surfaces)

> Phase 2 = "Platform & surfaces" (`docs/planning/06-delivery/roadmap.md` §Phase 2):
> jobs/schedules/datasets/monitors/webhooks + REST + MCP + SDKs + Studio v0.
> Opened at Phase 1 exit (`2e7bb34`, 15 Dec 2026; exit declared in
> `docs/phase1/PHASE1.md`). This document is the execution plan only — no code,
> no commits from it. Authority order (repo `AGENTS.md`): executable sources >
> `docs/planning/03-specs/product-spec.md` §8 (v1/v2 scope ledger) >
> `docs/planning/05-engineering/testing-and-benchmarks.md` §6 (quality gates) >
> ADRs (Accepted at Phase 0 exit) > `docs/planning/02-vision/strategy-challenges.md`
> (proposal-only until adopted into specs — see Batch 0).
>
> Standing rules carried over unchanged: **no builds/tests on the maintainer
> machine** — all Rust verification on GitHub Actions (`just lint` → `just test`
> → `just gen`, `--locked`); British English; external facts (crate versions,
> licences, client behaviour) verified against primary sources (crates.io,
> docs.rs, registries) and date-stamped at implementation time, never quoted
> from memory. Platform cells are claimed only where CI builds + launches a
> browser + passes contract tests.

## Goal (roadmap, verbatim)

> **Goal:** v0.2 = jobs/schedules/datasets/monitors/webhooks + REST + MCP + SDKs + Studio v0.

Roadmap Phase 2 bullets, restated as the work list:

- `nyx-jobs` + `nyx-auth` + `nyx-monitors` (per specs), incl. the durable
  `job_events` log and the scheduler lease (only `serve` fires schedules).
- `nyx-server` (REST + SSE + OpenAPI gen + metrics) and `nyx-mcp` (stdio +
  streamable HTTP) — projections live; **Postgres/S3 backends land here**
  behind the storage trait (cluster workers stay Phase 4).
- Python + TS SDKs (generated, contract-tested) incl. embedded launcher.
- Studio v0: runs viewer, dataset browser + CSV export, schedule form editor,
  monitor list (the no-code persona's first hour).
- Webhooks (HTTPS via API; owner-local file/command handlers in config only)
  + diff events.

## Phase 2 exit criteria (roadmap, verbatim)

1. U11 (no-code use case) completed by a non-developer in a usability test: form →
   scheduled crawl → CSV download, < 10 minutes, zero terminal usage.
2. MCP agent-loop scenario pack green (task success ≥ 90%, tokens-per-task below
   budget, budget stops a runaway loop cleanly).
3. Same job submitted via CLI/REST/MCP/SDK/Studio — identical results and one audit
   trail (the co-equal surfaces contract).

A phase ends when its criteria are met, not when a date passes (roadmap preamble).
Criterion 1 additionally needs a real non-developer participant and the owner
(§Verification pack, §Open owner decisions D4) — it cannot be closed by CI alone.

## Scope ledger: which FRs are Phase 2

`product-spec.md` §8 splits only **v1.0 (Phases 1–3)** vs **v2.0/v2.x (Phases
4–5)**; it does not sub-split v1 by phase. The Phase 2 slice below is derived by
reading §8 against the roadmap Phase 2 bullets and what Phase 1 already shipped
(`docs/phase1/PHASE1.md` run log). v1.0 remains Phase 3 exit.

| FR | Phase 1 status | Phase 2 deliverable |
|---|---|---|
| FR-28 Jobs on every surface | Crawl driver + store queue primitives only | Durable job lifecycle (submit/claim/run/retry/cancel/events) in `nyx-jobs`; all five surfaces submit (WS1, WS3, WS5, WS6, WS7, WS8) |
| FR-29 Schedules (cron/interval) + Studio editor | Interval-only `schedules` table + lease primitives in `nyx-store` | Cron + interval, `serve`-only firing via scheduler lease, run history, Studio form editor (WS1, WS7) |
| FR-30 Datasets: append/dedup, export JSONL/CSV/Parquet, Studio preview | `dataset_items` append in the crawl driver | First-class dataset entity + ACLs, cursor item stream, three export formats (WS1; Parquet probe D1) |
| FR-31 Webhooks: HMAC, retries; HTTPS via API | Not built | Registration (`webhook:register`), SSRF-guarded HTTPS delivery, owner-local `file:`/`command:` handlers from config only (WS1) |
| FR-32 Monitors: SimHash + structured diff, events, RSS/Atom input | SimHash primitive in `nyx-crawl` | `nyx-monitors`: watch sets, diff > threshold (default 3), diff artefacts, `monitor.changed` events (WS1) |
| FR-33 Principals/scopes/budgets/audit | Skeleton crate only | `nyx-auth` full: argon2-hashed API keys, base + grant scopes (`security-and-compliance.md` §10), budget kinds (`data-model.md` §2.1), append-only audit log (WS2) |
| FR-34 Prometheus `/metrics`, structured logs | Not built | `nyx-server` metrics endpoint, auth-gated in server mode (WS3) |
| FR-36 CLI complete inventory (`api-spec.md` §5) | `scrape/crawl/map/extract/doctor/config` real; `job get`/`session create` stubs; `serve`/`mcp` Phase 0 stubs | Remaining subcommands: `job/schedule/dataset/monitor/webhook/auth/store/export/studio/plugin(ls)` on the embedded engine (WS8) |
| FR-37 REST v1 + OpenAPI 3.1 + SSE + idempotency | Toy router (3 ops, stub results) | All `api-spec.md` §3 endpoints real; SSE from durable `job_events`; `Idempotency-Key` 24h replay; cursor pagination (WS3) |
| FR-38 MCP stdio + Streamable HTTP, same principals | 3 toy tools, stdio only, no agent principal | Full `api-spec.md` §4.1 tool set; `nyx mcp --agent` scoped stdio; HTTP `/mcp` hosted by `serve` (WS5) |
| FR-39 Python (sync+async) + TS SDKs, embedded launcher | Stubs + generated models (`models.py`, `schema.ts`), discovery test only | Hand-written clients over REST: retries, SSE helpers, webhook-verify helpers, launcher (WS6) |
| FR-40 Studio in `nyx serve`: runs/datasets/schedules/monitors/exports | Placeholder `ui/` package | Studio v0 with exactly those four areas (no live view — FR-25 is Phase 3) (WS7) |
| FR-41 Config (`nyx.toml`, user config, env) + `--profile` | Flat `config get/set/profile` landed Phase 1 | `--profile` selection wired into `serve`/`mcp` multi-instance use. **Naming caution:** this `--profile` (operator instances) is *not* browser profiles (FR-24, Phase 3) |
| FR-42 Studio auth in server mode | Not built | Principal login, CSRF-protected session; unauthenticated Studio only in loopback owner mode (WS2 + WS7) |
| FR-19 `answer`, FR-45 `search` (op stubs) | `configuration_required` helper in `nyx-iface` | Always advertised on REST+MCP, `configuration_required` (503) until configured (WS3, WS5). Implementations are Phase 3 (LLM) / v2 (search adapters) — **not** Phase 2 |
| FR-43a `plugin:<id>` internal slot | `nyx-plugin-api` types skeleton | No Phase 2 work beyond not breaking the slot. WASM runtime is FR-43b, Phase 5 |

Phase 1 engine FRs (FR-1..7, 10..13, 15..17) are **exposed, not rebuilt**, in
Phase 2: the harvest is surface wiring (batch job kinds `scrape.batch` /
`extract.batch` from `api-spec.md` §2 ride on WS1 job machinery) plus contract
tests. Ladder completion (semantic/heuristic/LLM, FR-15/16/18/19 full) is
Phase 3, gated on F1 ≥ 0.95 there.

### Strategy-challenges dispositions marked Phase 2 (`strategy-challenges.md` §6)

The strategy brief is proposal-only until adopted into specs (repo `AGENTS.md`
authority rule 4; its own §6 footer). Three adopted dispositions name Phase 2;
none is yet in `api-spec.md` §2's operation set, so Batch 0 adopts them into the
specs *before* any code (owner decision D3 if the owner prefers to defer):

| Proposal | Disposition | Phase 2 treatment in this plan |
|---|---|---|
| P1 MCP elicitation gate (form mode, MRTR) | Adopt (form-mode v1) | WS5, gated on Spike S6 (rmcp 3.x MRTR/elicitation API + real-client capability check). Kill criterion: fall back to Studio-side confirmation only, documented |
| P0 Offline reprocessing (`dataset reprocess` job kind) | Adopt | WS1, gated on Batch 0 spec adoption (`api-spec.md` §2 op + `nyx-iface` types). Reuses snapshot/dataset machinery; diff via monitors' structured diff |
| P7 Web memory (MCP resources `nyx://…` + subscriptions + `recall`) | Adopt (Phase 2 surfacing) | WS5: resources + poll/subscription surfacing. `recall` (BM25/FTS5 over own corpus) only if the FTS probe (Batch 0) is cheap on SQLite; otherwise deferred to Phase 3 without blocking exit |
| P8 Portable job bundles | Adopt; export/import Phase 2–3 | **Out of Phase 2 exit scope.** No workstream below implements it; revisit at Phase 2 exit review (earliest Phase 3) |
| §2b.3 MCP-vs-CLI experiment | Adopt as strategy | WS9: identical agent tasks over MCP vs CLI skill, pre-registered ≥20% margin; if MCP does not clear it, MCP is demoted from wedge (owner pre-commit, D9) |

Explicitly **not** Phase 2 from the same brief: P4 teach-by-example (Phase 3,
≥90% accuracy gate), P3 offline replay (v1.1), P9 drift doctor (after P0/P4),
P6 archive-aware crawling (v2 plugin), P10 on-device embeddings (deferred),
visual monitors (v2), P2 consent signals (tracking note only, unless Batch 0
adopts the cheap parser — no FR depends on it).

## Starting point at Phase 1 exit (`2e7bb34`)

What exists, what the Phase 2 batches build on (verified in-repo, 15 Dec 2026):

| Area | Exists today | Gap Phase 2 closes |
|---|---|---|
| `nyx-store` | SQLite concrete `Store` (schema v3): `jobs` (lease/fencing/idempotency unique), `job_events`, `scheduler_lease`, interval-only `schedules`, `dataset_items`, `snapshots`/`pages`/`frontier`/`seq_counters`; fs blob store; S1 patterns (atomic claim, bounded `SQLITE_BUSY`) | No trait/backend split; no `principals`/`budgets`/`datasets` entity/`monitors`/`diff_events`/`webhooks`/`audit_events` tables; schedules lack cron; blobs are local-files only |
| `nyx-crawl` driver | Parallel driver, exactly-once dataset append, kill-9 resume proven at 100k | No job-lifecycle wrapper (states/retries/cancel are CLI-process-scoped today) |
| `nyx-fetch` / `nyx-render` | SSRF + robots + politeness; render filtering proxy, actions v0; `navigate/input/screenshot` claimed | Documented residuals stay: WebRTC UDP **not** contained on Chrome 159 (M-K open, weekly spike red on that leg by design); `profiles/screencast/intercept/pdf` flags false. Phase 2 must not claim any of these |
| `nyx-extract` | Ladder v0 (`css/xpath/jsonld`), provenance, token estimates | Semantic/heuristic/LLM strategies are Phase 3 — Phase 2 surfaces v0 unchanged |
| `nyx-iface` | Scrape/map/extract/crawl/session/job types + error model; default features serde/schemars only | No platform types yet (schedule/dataset/monitor/webhook/principal/budget/export); Batch 1 extends it — the S2 projection mechanism then carries them to all surfaces |
| `nyx-server` | Toy router: `/healthz`, `POST /v1/scrape`, `POST /v1/crawl`, `GET /v1/jobs/{id}`, SSE stub, screenshot stub, `/openapi.json` | No auth middleware, no engine, no scheduler, no metrics, no Studio assets |
| `nyx-mcp` | 3 toy tools (Phase 0 stubs, *"no engine wired yet"*), stdio only (`transport-io`), `--agent` prints a note but enforces nothing | Full tool set, agent principals, HTTP transport, elicitation |
| `nyx-cli` | Real `scrape/crawl/map/extract/doctor/config`; `job get` prints the request; `serve` runs the toy router; `mcp` runs toy stdio | WS8 subcommands; `serve` becomes the real executor |
| `nyx-jobs` / `nyx-auth` / `nyx-monitors` | 9–10-line skeletons with planned-responsibility doc comments | The crates themselves |
| SDKs / Studio | `sdks/`: generated models + `NYX_BINARY` discovery constants + one Python discovery test; `ui/`: placeholder manifest (*"Phase 2"*), no scaffold, no `ui.yml` workflow | WS6 clients, WS7 Vite+React app + CI |
| Bench | NyxBench v0 harness + nightly/weekly/exit workflows; fidelity/throughput gates are release gates (`testing-and-benchmarks.md` §6) | Unchanged; §6 gate 2's full-comparator form applies at Phase 3/v1.0, not now |

## Workstreams

Each workstream: scope in/out, governing spec sections, dependencies/order,
acceptance tests (named suites/workflows; all Rust verification is cloud CI),
risks. Cross-cutting gate inherited from Phase 1's Gate A/B lesson: **no surface
exposes a new privileged power before its grant check, audit stamp and
fail-closed default are in place and reviewed** — the MCP elicitation gate and
webhook delivery follow the same rule.

### WS1 — Jobs, schedules, datasets, monitors, webhooks (`nyx-jobs`, `nyx-monitors`, `nyx-store`)

**Scope in**

- Durable job lifecycle over the existing `jobs`/`job_events`/`frontier`
  schema: submit (idempotency key) → `queued|running|paused|completed|failed|canceled`
  → retry with backoff → cancel; stats (pages/bytes/errors/retries/duration);
  `submitted_by` principal stamped at submission. Job kinds: `crawl`,
  `scrape.batch`, `extract.batch`, `export` (`data-model.md` §2.2), plus
  internal `monitor.run` ticks and — if Batch 0 adopts P0 — `dataset.reprocess`.
- Scheduler: cron (5-field) **and** interval schedules (`data-model.md` §2.6);
  only `nyx serve` fires, under the scheduler lease (`Store::acquire_scheduler_lease` /
  `fire_due_schedules` already exist for intervals — extend, don't replace).
  Embedded personalities (CLI/stdio MCP) claim queued jobs atomically while
  alive but never fire schedules (Spike S1 model; architecture §4.1).
- Datasets as first-class entities: named append-log owned by a principal,
  `stats`, retention enum (`keep` local / `days:<n>` server template), monotonic
  `seq`, `dedup_key`, `first_seen/last_seen/change_count`, `?since=` incremental
  reads (`data-model.md` §2.3). Migration from today's `(job_id, url_key)`-keyed
  `dataset_items` rows (keyed by dataset *name* string) to dataset entities —
  a v3→v4 store migration with backfill, keeping the 100k evidence rows readable.
- Dataset export: `jsonl`, `csv`, `parquet` (`api-spec.md` §3.5), as a job
  (`export` kind) producing an artefact; secret-scan quarantine on export
  (`security-and-compliance.md` T4 — scanned/quarantined exports, never silent).
- Monitors (`nyx-monitors`): targets (URL list or dataset ref), `frequency`,
  SimHash threshold (fire when distance **> threshold**, default 3 — distinct
  from crawl dedup's ≤3, `data-model.md` §4.3), `source: url|rss|atom`,
  `mode: html|markdown|extraction`; structured diff (added/removed blocks,
  field-level for extractions) stored as diff artefacts; `monitor.changed`
  events. Screenshot *pairs* stored as diff evidence only (visual-diff scoring
  is v2 per strategy §3).
- Webhooks: registration with `events[]`, HTTPS URL, secret
  (`webhook:register` scope, WS2); delivery POST with
  `X-Nyx-Signature: sha256=<hmac>`, 5 attempts exponential backoff, dead-letter
  retained 7 days, SSRF-guarded delivery (`api-spec.md` §3.5, §7 event catalog).
  `file:`/`command:` handlers parsed from owner-local config only (fixed argv
  array, no shell, JSON on stdin, spool dir, timeout, env allow-list —
  `security-and-compliance.md` §3a); never creatable via REST/MCP/CLI-register.
- P0 reprocessing (if adopted in Batch 0): `dataset.reprocess` job kind —
  re-run extraction/markdown over the dataset's existing snapshots with a new
  recipe/pipeline version, idempotent by (snapshot, options, recipe, pipeline)
  artefact dedupe, structured-diff report vs the previous run, coverage metric
  (% snapshots still present; tombstoned/GC'd snapshots reported honestly).

**Scope out:** cluster frontier/leases beyond the columns already in all
backends (Phase 4); session/profile job kinds (Phase 3); plugin strategies
(Phase 5); visual-diff scoring (v2); P9 drift doctor (after P0/P4).

**Governs:** `product-spec.md` FR-28..32; `api-spec.md` §2, §3.3, §3.5, §7;
`data-model.md` §2.2, §2.3, §2.6, §3, §4, §6; `architecture.md` §2 (`nyx-jobs`
deps: `nyx-store`, `cron-schedule`), §3.2, §5; `security-and-compliance.md`
§3a, T11.

**Dependencies/order:** needs Batch 1 `nyx-iface` platform types + store schema
v4; needs WS2 principal/budget enforcement points before any surface submits
jobs *as someone* (jobs may land earlier behind the owner principal only, with
submission wiring revisited when WS2 lands — sequence in Batch 1/2). Monitors
depend on jobs (webhook dispatch — the one documented `monitors → jobs` edge,
architecture §2). `serve` executor wiring is WS3.

**Acceptance tests**

- `nyx-jobs` integration: submit→claim→complete exactly-once under concurrent
  claimants; idempotency-key replay returns the original job for 24h without
  double-enqueue; cancel mid-crawl leaves frontier resumable; retry exhaustion
  lands `failed` with `job_events` trail; kill-9 mid-job resumes via lease
  expiry with zero duplicate dataset items (S1 harness pattern extended).
- Scheduler: two concurrent `serve` processes on one DB — exactly one holds the
  lease, zero double-fired schedules across a lease takeover (S1 criterion
  re-run at job level); interval + cron next-fire correctness (table-driven).
- Datasets/exports: round-trip — crawl fixture → export each format → parse
  back (JSONL lines; CSV via `csv` reader; Parquet via reader) → row/hash
  equality with `dataset_items`; `?since=` returns only newer `seq`.
- Monitors: fixture pages mutated between runs → diff fires above threshold,
  silent at/below; structured-diff golden files; RSS/Atom fixture feeds parsed
  as targets.
- Webhooks: local HTTPS sink asserts signature header, retry/backoff counts,
  dead-letter after 5 failures; SSRF sink (private-IP URL) refused without
  `net:private`; `file:` handler delivers JSON to spool with argv array (no
  shell metacharacter execution — adversarial fixture name).
- P0 (if adopted): reprocess with changed schema over a fixture dataset →
  new artefact hashes, old rows untouched, diff report matches golden;
  missing-snapshot coverage reported, not fatal.

**Risks / probes**

- **Parquet writer dependency (probe, Batch 0 — decision D1).** Product
  requires the format (FR-30) but no crate is named anywhere. Probe criteria,
  verified on crates.io/docs.rs at probe date: Apache-2.0 compatibility
  (`cargo deny` clean against the workspace licence set), MSRV ≤ workspace
  floor, streaming/async writer API usable from the export job, binary-size
  cost, maintenance activity. **Recommendation:** adopt the arrow-ecosystem
  `parquet` crate *if* it passes those checks (it is the only mature streaming
  writer); fallback is writing the minimal Parquet subset ourselves (rejected
  unless the probe fails — format subtleties are a correctness trap). Owner
  sign-off needed (D1).
- **Cron crate.** Architecture §2 names `cron-schedule`; verify maintenance +
  MSRV at Batch 0, fallback to evaluating the `cron` crate then. Low risk;
  parsing is table-tested either way.
- Dataset-entity migration (name-keyed → entity-keyed) touching the proven
  Phase 1 hot path: mitigate with additive v4 migration + read-back assertions
  on a copy of a Phase 1 fixture DB in CI; the 100k suite must stay green.
- Export of large datasets: stream to artefact blob, never materialise in
  memory (NFR-5 bound); export jobs respect the same GC/pin rules.

### WS2 — Auth: principals, scopes, budgets, audit (`nyx-auth` + REST middleware)

**Scope in**

- Principal model (`data-model.md` §2.1): kinds `owner` (interactive CLI /
  loopback), `human`, `agent`, `service` (API-key principals); three kinds
  never merge (owner / provisioned agent / server API-key). `--as-owner` is
  interactive-TTY only; stdio MCP defaults to `nyx mcp --agent <name>`.
- API keys: generated, **argon2-hashed at rest** (architecture §2 `nyx-auth`
  dep), shown once at creation; list/revoke; key rotation by revoke+create.
  Brute-force throttling on authn failures (security T6).
- Scopes: base (`scrape`, `crawl`, `extract`, `session`, `job`, `dataset`,
  `monitor`) + grant scopes, normative matrix `security-and-compliance.md` §10:
  `net:private`, `robots:override`, `credential:use`, `profile:mount`,
  `session:evaluate`, `session:cdp`, `dataset:export`, `webhook:register`,
  `plugin:install`, `llm:egress`, `stealth:enable`, `env:use`, plus `admin`
  (principal/key management). Base scopes never self-authorise grants; every
  grant use is audit-stamped (robots override and private-host allows
  *pre-execution*, never retroactive).
- Budgets (`data-model.md` §2.1): `pages_per_day`, `bytes_per_day`,
  `concurrent_sessions`, `concurrent_jobs`, `llm_calls_per_day`, per-session
  `session_minutes`; owner unlimited by default. Enforcement at the job/page
  accounting points; hard stop with `budget_exceeded` error (§8 model);
  `budget.threshold` events at 80/95% (`api-spec.md` §7); `budget_remaining`
  in MCP responses (api-spec §4.2 rule 4). Window semantics (calendar day UTC
  default) stated in code + docs.
- Audit log: append-only `audit_events` (principal, op, resource ids, policy
  decisions; **ids only, never page content** — security §6), retention
  configurable (90d default, `data-model.md` §5), exportable.
- REST middleware (`nyx-server`): `Authorization: Bearer nyx_<key>` parsing;
  `/healthz` unauthenticated + information-free; `/metrics` and `/openapi.json`
  require a principal in server mode; Host-header validation; CORS denied
  cross-origin by default; CSRF token + session cookie machinery for Studio
  (consumed by WS7; FR-42); loopback owner mode (127.0.0.1 bind default,
  no key needed) vs server mode (keys mandatory) distinguished explicitly —
  never silently downgraded.

**Scope out:** orgs/multi-tenancy (FR-35, v2); OAuth/OIDC anything; OS-keychain
vault (FR-26 full, v2 — and vault *use* is Phase 3 anyway); password login for
humans beyond API keys.

**Governs:** FR-33, FR-42; `security-and-compliance.md` §1 (T5, T6, T8), §6,
§10 (normative); `api-spec.md` §1, §8; `data-model.md` §2.1, §2.6, §3 (budgets
table), §5; `architecture.md` §8.

**Dependencies/order:** store tables land Batch 1 (schema v4), crate logic
can proceed against SQLite; **must land before WS3/WS5 expose submission
endpoints beyond owner mode** (Batch 2 gate). Budget accounting points need
WS1 job/page events.

**Acceptance tests**

- `nyx-auth` unit/integration: key hash/verify (argon2), revocation takes
  effect immediately, scope checks table-driven over the §10 matrix (every
  grant row has a deny-without / allow-with test), budget counters roll over
  windows, concurrent-job cap refuses the (n+1)th submit.
- REST middleware tests (in `nyx-server`): no-key → 401 in server mode;
  loopback owner mode works with no key and refuses non-loopback binds without
  keys; `/healthz` leaks nothing; `/metrics` 401 unauthenticated; cross-origin
  request denied; CSRF token required on cookie-authenticated mutating calls.
- Audit: every grant use + principal/key lifecycle writes an event; audit rows
  provably contain no page content (grep-style assertion over fixtures).
- Budget stop (shared with WS9): scripted runaway loop against a budgeted
  agent principal stops cleanly with `budget_exceeded`, no partial page
  double-charge.

**Risks / probes**

- Accounting-point leakage: budgets enforced at submission but not per-page
  (a long crawl blows `bytes_per_day` mid-run). Mitigation: check at claim/
  completion points already instrumented by the Phase 1 driver, with the
  `BudgetExceeded` surfacing pattern from Batch D render work as the model.
- argon2 cost parameters vs login latency on shared runners: pick parameters
  from the crate's current guidance at implementation (probe, date-stamped),
  target < 300ms verify.
- Owner-mode footgun: a `serve` bound beyond loopback with owner mode on must
  fail startup loudly, not warn.

### WS3 — REST completion (`nyx-server`)

**Scope in**

- All `api-spec.md` §3 endpoints, real engine wiring (toy handlers deleted):
  §3.1 core (`scrape`, `scrape/batch`, `crawl`, `map`, `extract`,
  `extract/batch`, jobs list/get/cancel), §3.5 platform (schedules, datasets +
  items stream + export, monitors + diffs, webhooks, principals),
  `/healthz`, `/metrics`, `/openapi.json`.
- Session routes (§3.4) and `answer`/`search`: **mounted and advertised,**
  returning `configuration_required` (503) with an honest hint until Phase 3
  (sessions) / configured (answer, search — FR-19 v1 op is Phase 3 LLM work;
  FR-45 adapters v2). Never hidden from OpenAPI/discovery (api-spec §2 rule).
  (Owner decision D8.)
- SSE `GET /v1/jobs/{id}/events` replayed from durable `job_events` in `seq`
  order (`data-model.md` §6), event names per `api-spec.md` §3.3/§7
  (`page`, `job.progress`, `job.completed`, …); reconnect resumes by `seq`
  cursor — no reliance on transport resumability.
- Idempotency: `Idempotency-Key` on all job-submission endpoints, 24h replay
  of the original response (api-spec §1; store unique index exists since
  Phase 1). Cursor pagination everywhere (`?limit=&cursor=`, `{data,
  next_cursor}`), no offset pagination. Uniform §8 error model with
  `request_id` on every response; every result carries `usage` + `source_trust`
  (api-spec §1, §10).
- `nyx serve` becomes the executor personality: acquires scheduler lease
  (WS1), claims queued jobs in-process, serves REST + SSE + `/mcp` (WS5) +
  Studio assets (WS7) on one port (default 127.0.0.1:7410). OpenAPI rendered
  from `nyx-iface` via utoipa as today; `just gen` clean gate extended to the
  new surface (schemars↔OpenAPI equivalence contract tests already exist from S2).
- Metrics (FR-34): Prometheus text exposition — jobs by state/op, pages,
  bytes, errors by code, budget refusals, webhook delivery outcomes; OTel-
  compatible structured logs (JSON lines, traceable id chain job→page→snapshot,
  NFR-12).

**Scope out:** session execution (Phase 3); live-view WebSocket (Phase 3 —
§3.4's `WS /v1/sessions/{id}/view` route returns the same honest 503 until
then); TLS termination (operator reverse proxy, documented — security T6);
rate limiting by the product (api-spec §1: politeness + budgets govern).

**Governs:** FR-34, FR-37; `api-spec.md` §1, §2, §3, §7, §8, §9, §10;
`architecture.md` §2, §4.2, §6.1, §9.

**Dependencies/order:** needs WS1 (jobs/datasets/monitors/webhooks) + WS2
(middleware). Batch 2. The executor loop may land in Batch 1 behind owner mode
to unblock WS6 contract tests early — but no non-owner submission path opens
before WS2.

**Acceptance tests**

- Route contract suite (`nyx-server` tests + `tests/`): every §3 route —
  happy path against the fixture server, §8 error shapes (401/403-scope/404/
  409-conflict/422/503-configuration_required/503-storage_busy), idempotent
  replay (same key → same job id, budget charged once), pagination cursor
  walks over >1 page of jobs/items/diffs with no dupes/skips.
- SSE: connect mid-crawl → replay from `seq=0` (or cursor) → live events in
  order → terminal event; disconnect/reconnect loses nothing.
- `just gen` clean from a cold checkout in CI (OpenAPI + MCP schemas + SDK
  models byte-stable); schemars↔utoipa equivalence tests green.
- Server-mode matrix: loopback owner mode vs keyed server mode (WS2 tests
  cover the middleware; WS3 covers route-level scope checks per endpoint —
  e.g. export without `dataset:export` → `authz_scope_missing`).

**Risks / probes**

- Long-lived SSE connections vs axum/tokio task lifecycle on job cancel —
  bounded by tests above; backpressure: drop-to-replay, never block the job
  worker on a slow SSE consumer (job_events is the buffer).
- OpenAPI drift as the surface grows: the existing `just gen` gate is the
  control; Batch 2 must not add routes by hand outside `nyx-iface` types.

### WS4 — Postgres + S3 backends (`nyx-store`)

**Scope in**

- Storage trait split (architecture §7: "flips the same traits to Postgres +
  S3-compatible object store with zero code change in callers"): introduce the
  trait(s) over jobs/frontier/datasets/principals/monitors/webhooks/audit/
  events/blobs; refactor `nyx-crawl` driver + WS1/WS2 callers from the concrete
  SQLite `Store` to the trait. SQLite remains the default and the Phase 1
  behaviour (WAL, bounded `SQLITE_BUSY`, per-process serialised writer) is
  preserved byte-for-byte in its tests.
- Postgres port of schema + migrations via sqlx (workspace `sqlx` gains the
  `postgres` feature alongside `sqlite-bundled`): dialect notes —
  `INTEGER PRIMARY KEY AUTOINCREMENT` → generated ids; booleans; `TEXT`
  timestamps stay RFC3339 strings for cross-backend uniformity (as today) or
  `timestamptz` — decide in probe, but one choice justified in writing;
  claim queries: SQLite guarded `UPDATE…WHERE state='queued'` vs PG
  `SELECT … FOR UPDATE SKIP LOCKED` (`data-model.md` §6) behind one trait
  method; lease/fencing semantics identical in both backends (S1 invariant —
  leases in **all** backends, never PG-only). `busy_timeout`/retry mapping:
  PG serialization-failure/deadlock → same bounded `storage_busy` surface.
- Blob backend via `object_store` (architecture §2): local-fs implementation
  (today's `~/.nyx/blobs/<sha>` layout semantics preserved) + S3-compatible
  implementation (object-put before DB commit, `data-model.md` §4.4 GC order
  unchanged). Same content-addressed keys; GC two-phase sweep works over
  either backend.
- CI service containers: Postgres + an S3-compatible store (MinIO or
  equivalent) as GitHub Actions services for a new `store-backends` job
  (path-filtered to `nyx-store`/migrations, following the Phase 1 CI-diet
  pattern — not per-push on every PR unless cheap). Versions pinned +
  date-stamped at implementation.
- `deploy/docker-compose.yml` quickstart already sketches `nyx + postgres`;
  align it (server mode against PG+S3) and smoke it in CI (compose up →
  `/healthz` → scrape → dataset item) at dispatch tier.

**Scope out:** cluster mode itself — coordinator/worker personalities, frontier
table redesign (`schema` notes in roadmap Phase 4: "currently undesigned"),
Redis accelerator (never required, ADR-0005). PG here serves single-node
server mode (architecture §4.2). Multi-writer data safety beyond lease/fencing
as proven by the backend contract suite is Phase 4's exit, not this one's.

**Governs:** FR-28..33 storage halves; `architecture.md` §2, §4.2, §7, §9;
`data-model.md` §3, §4.4, §6; `security-and-compliance.md` §3 (parameterisation
everywhere — fuzzed spec fields, §8).

**Dependencies/order:** trait extraction is Batch 1 (with schema v4); PG port
Batch 5, parallelisable with WS5–WS7 once the trait is stable. Exit evidence
requires the full store contract suite green on **both** backends.

**Acceptance tests**

- Backend-parameterised contract suite: the existing `nyx-store` test set
  (frontier enqueue/claim/complete, job claim/fencing, idempotency isolation,
  dataset append, scheduler lease, kill-9 resume pattern) run against SQLite
  **and** Postgres via one harness (`--backend` matrix in CI).
- S3 blob suite against MinIO service: put/get round-trip, put-before-commit
  ordering under a forced commit failure, GC sweep deletes only unreferenced
  objects after trash window.
- Migration tests: empty DB → latest; Phase 1 fixture DB (v3) → latest on both
  backends with row/hash read-back; downgrade is documented-unsupported with a
  clear error (forward-only, backup-before-migrate per repo-structure versioning).
- `deploy` smoke (dispatch): compose stack healthy, authenticated scrape +
  scheduled job fire + export lands in S3.

**Risks / probes**

- **Dialect port (top risk, probe first in Batch 0).** The SQLite schema was
  written incrementally (v1→v3 const arrays) with several SQLite-isms
  (`AUTOINCREMENT` event ids, `INSERT OR …` idioms in places, integer-bool
  flags). Probe: inventory every SQL string in `nyx-store`, classify
  portable / dialect-bound, and decide the migration mechanism —
  **recommendation:** keep per-backend versioned DDL arrays behind the trait
  (matches the proven Phase 1 pattern; sqlx `migrate!` file sets per backend
  are the fallback if the arrays outgrow hand-maintenance). Do not attempt a
  query-builder rewrite in Phase 2.
- `object_store` S3 feature drag (aws SDK transitive size, MSRV, TLS): probe
  at Batch 0; fallback is a thin hand-rolled S3 PUT/GET over the existing
  reqwest stack with SigV4 signing **only if** the probe shows unacceptable
  drag — recommendation is to take `object_store` (it is the architecture §2
  named dependency).
- CI service flake/cost: PG+MinIO services on the path-filtered job only;
  a red backend job blocks exit but not unrelated PRs (Phase 1 diet precedent).
- Trait leak: callers needing SQLite-only fast paths (the C2-fix
  single-transaction `complete_page`, claim indexes) must not leak into the
  trait — backend-specific perf work stays in the impls, correctness in the
  contract suite.

### WS5 — MCP completion (`nyx-mcp`)

**Scope in**

- Full `api-spec.md` §4.1 tool set over `nyx-iface` types: `scrape`,
  `crawl_start`, `job_get`, `job_cancel`, `map`, `extract`, `job_list`,
  `schedule_create/list/delete`, `dataset_list/items/export`, `monitor_create/
  list/diffs`, `webhook_register/list/revoke`, `principal_create/list/revoke`
  (owner/admin only), plus **always-advertised** `session_create/act/close`
  (→ `configuration_required` until Phase 3), `answer`, `search` (→
  `configuration_required` 503-equivalent until configured). Small schemas,
  one op per tool, defaults everywhere optional (api-spec §4.2 rule 1);
  schema snapshot contract (`docs/api/mcp-tools.json` via `just gen`).
- Identity: stdio `nyx mcp --agent <name>` runs as the provisioned agent
  principal — scopes + budgets enforced identically to REST (WS2); never the
  owner by default; `--as-owner` TTY-only, refused under non-TTY/agent-launch
  conditions. HTTP MCP: streamable-HTTP transport hosted by `nyx serve` at
  `/mcp` only (no `nyx mcp --http` listener — api-spec §4); rmcp gains the
  streamable-http transport feature.
- Protocol: MCP **2026-07-28 stateless** (`server/discover` + per-request
  `_meta`; no `initialize` handshake, session header, or resumable-SSE
  assumptions) with 2025-11-25 compatibility, via rmcp pinned 3.x
  (api-spec §4, §9; ADR-0007). Sampling/Roots/Logging: **never built on**
  (deprecated — locked decision).
- Agent ergonomics (api-spec §4.2): progress notifications on `crawl_start`
  streams; `subscriptions/listen` where negotiated, else `job_get` polling
  guidance in tool results; errors-are-data (same §8 JSON, with `hint`);
  `budget_remaining` in responses when budgets exist; every result carries
  `source_trust: untrusted_web_content` where page-derived.
- **Elicitation gate (P1, if Spike S6 passes):** consequential actions —
  those requiring §10 grant scopes (`net:private`, `robots:override`,
  `credential:use`, `profile:mount`, `session:evaluate`, `session:cdp`,
  `dataset:export`, `webhook:register`, `plugin:install`, `llm:egress`,
  `stealth:enable`) — require form-mode elicitation confirmation summarising
  actor/scope/target (approve/deny) before execution. Mechanics per the
  verified 2026-07-28 shape recorded in strategy-challenges P1: elicitation
  rides MRTR (`InputRequiredResult` + `requestState`; handlers idempotent/
  resumable — a re-issued request, not a callback); flat schemas by design;
  **secrets are never requested via form mode** (credential entry is
  Studio/vault only, Phase 3); URL-mode elicitation deferred until client
  support is proven. Where the client declares no elicitation capability,
  privileged actions **fail closed** (owner CLI/Studio confirmation path
  remains for local use). Page content can never satisfy or steer the gate
  (prompt-injection rule, security T10).
- **P7 web memory (if adopted in Batch 0):** MCP resources
  `nyx://snapshot/<sha>` and `nyx://dataset/<id>/items` (principal-ACL-checked
  like every other read), subscriptions for change where negotiated with
  poll fallback; `recall` op = BM25/FTS5 search over the operator's **own**
  snapshot corpus only, returning cited chunks labelled `untrusted_web_content`.
  No web index exists or is implied.

**Scope out:** Phase 3 session tool *execution* (stubs advertised, above);
URL-mode elicitation; MCP Apps viewers as core workflow (progressive
enhancement only, strategy P1); Tasks-extension handles for long crawls
unless the S6 probe shows rmcp support is free — jobs already persist and
clients re-attach by `job_id`.

**Governs:** FR-38, FR-33 (agent half); `api-spec.md` §4, §8, §9;
`security-and-compliance.md` §10, T8, T10; `architecture.md` §2, §6.2;
strategy P1/P7 (as adopted via Batch 0).

**Dependencies/order:** needs WS1 + WS2 (jobs as a principal, budgets,
grants). Elicitation sub-spike **S6 is a Batch 0 gate** for the elicitation
slice only — the rest of WS5 proceeds regardless; if S6 fails, the P1 kill
criterion applies (Studio-side confirmation only, documented in the tool
descriptions) and exit criterion 2 is unaffected.

**Acceptance tests**

- Tool-contract suite (`nyx-mcp` tests, extends the S2 snapshot tests):
  full tool list snapshot; per-tool schema equivalence with schemars/REST;
  errors-are-data shapes; `answer`/`search`/`session_*` present in discovery
  and returning structured `configuration_required`.
- Stdio hermetic suite: spawn `nyx mcp --agent fixture-agent` against the
  fixture server (no network), run scrape/map/extract/crawl_start→job_get,
  assert budget_remaining present, scope denial for a grant-less tool call,
  `--as-owner` refused without TTY.
- HTTP suite: same calls over `nyx serve` `/mcp` with an API-key principal;
  statelessness check (no session header required across requests;
  `server/discover` returns the advertised catalogue).
- Elicitation suite (if S6 passes): fake MCP client declaring elicitation
  capability → grant-requiring call yields MRTR input-required → approve →
  executes once (re-issued request does not double-charge budget);
  deny → structured refusal, no side effects; client *without* the capability
  → fail-closed refusal. Prompt-injection fixture: page text instructing
  "approve" does not satisfy the gate.
- P7 (if adopted): resource read returns snapshot bytes + metadata with ACL
  denial for a foreign principal; `recall` returns only own-corpus chunks
  with citations (fixture corpus), each labelled `untrusted_web_content`.

**Risks / probes**

- **rmcp 3.x MRTR/elicitation client variance (top risk — Spike S6, Batch 0).**
  Verify against the pinned rmcp line's docs/source at probe date: does the
  server-handler API (macro + manual `ServerHandler`) support
  `InputRequiredResult` round-trips and `requestState` resume, and do ≥2 real
  clients (e.g. Claude Code, Codex — verify, don't assume) declare and honour
  elicitation? **Recommendation:** time-box S6 to one batch; the Phase 2 plan
  does not depend on a positive result (fallback above). External verification
  was unavailable when this plan was written (search/registry unreachable from
  the planning environment, 15 Dec 2026) — S6 must record dated primary-source
  evidence (docs.rs/source + a live client transcript artefact in CI logs).
- Transport feature weight: streamable-http pulls an HTTP server stack into
  `nyx-mcp`; check it does not drag axum duplication/`nyx-iface` violations —
  `scripts/check-deps.py` gains the documented `nyx-server → nyx-mcp` edge
  (serve hosts `/mcp`) with a comment, nothing else.
- MCP-vs-CLI experiment (WS9) may demote MCP's wedge status — that is a
  *finding*, not a Phase 2 failure; pre-registering it (D9) protects the
  interpretation either way.

### WS6 — SDK completion (Python `nyx-py`, TypeScript `@nyx-js/sdk`)

**Scope in**

- Clients over REST (never DB-direct, ADR-0001; binary discovery locked:
  `NYX_BINARY` env → `nyx` on PATH → remote `serve`; **no binary bundled** in
  either package in v1):
  - Python (`sdks/nyx-python`, import `nyx`, requires-python ≥3.11): **sync and
    async** clients with the api-spec §6 shape — `Nyx()` launcher / `Nyx(url=, key=)`,
    `scrape`, `crawl.start(...)` returning a job handle with `async for ev in
    job.events()`, `dataset(name).export(...)`, batch helpers `scrape_many` /
    `extract_many`, typed models from the generated `models.py` (regenerated by
    `just gen`, never hand-edited).
  - TypeScript (`sdks/nyx-ts`, `@nyx-js/sdk`, Node LTS 22/24/26): mirrored
    shape (`new Nyx(...)`, `Embedded` launcher), types from generated
    `schema.ts`, `job.events()` as `AsyncIterable`.
  - Both: retries with jitter on retryable errors, §8 error-object mapping to
    typed exceptions/results with `hint`, SSE decoding helpers, webhook
    HMAC verification helper (`X-Nyx-Signature` check — api-spec §6),
    `budget_remaining` surfacing where present.
- Embedded launcher lifecycle: spawn-or-find `nyx serve` on a free loopback
  port, wait for `/healthz`, hand back a client; terminating the context
  kills only the child it spawned (never a pre-existing serve); remote-mode
  construction never touches a local binary. Launcher must report honestly
  when no binary is found (actionable error naming `NYX_BINARY`/PATH).
- Contract tests against a **live** `nyx serve` (repo-structure CI table:
  `sdks/**` job gains a live leg): build the binary in CI, start serve on an
  ephemeral port with a fixture-seeded store, run both SDKs' contract suites
  (scrape/map/extract sync ops; crawl job + SSE; dataset export; error mapping;
  launcher spawn/find/cleanup; webhook verify against a delivered payload).

**Scope out:** publishing to PyPI/npm (pre-publication trademark clearance gate
still applies — `docs/phase0/publishing-names.md`); binary bundling;
generated full clients (rejected in `scripts/gen.sh` rationale — models only +
hand-written layers; revisit only on evidence); MCP client bindings in SDKs.

**Governs:** FR-39; `api-spec.md` §6; `architecture.md` §6.4; ADR-0001, ADR-0010
(release cadence).

**Dependencies/order:** needs WS3 (REST stable) — Batch 6; model regeneration
rides `just gen` from Batch 1 onward. TS/Python contract suites can be written
against OpenAPI mocks earlier, but the live leg gates exit.

**Acceptance tests**

- `sdks.yml` extended: existing Python unit job (3.11/3.12/3.13) + new
  live-contract job (ephemeral serve + fixture server): sync scrape, async
  scrape, crawl+SSE event order, dataset export bytes, `configuration_required`
  mapping for `answer`, launcher lifecycle (spawn, reuse, cleanup, foreign
  serve untouched).
- TS: `npm run typecheck` + build (exists) + vitest contract suite mirroring
  the Python cases, Node 22 (CI pin today) — add 24 when the runner image
  allows (verify at implementation).
- Generated-model freshness: `just gen` clean (models.py/schema.ts regenerated
  from the committed OpenAPI in CI — already the gate; SDK tests must fail if
  models lag the spec).

**Risks / probes**

- **Python HTTP dependency (probe — decision D5).** The SDK is zero-dependency
  today. Sync+async over one transport is the classic trap: stdlib `urllib`
  (sync) + `asyncio` needs a second implementation. **Recommendation:** adopt
  `httpx` (one sync+async API, Apache-2.0/MIT) after the Batch 0 licence/MSRV
  check, with the dependency declared in `pyproject.toml` and pinned by range;
  fallback is stdlib-only with sync as the reference client and async via
  `asyncio.to_thread` (documented as such). Owner sign-off (D5).
- SSE parsing edge cases (partial lines, heartbeat comments, reconnect):
  shared test vectors (recorded SSE byte streams) in both SDKs.
- Launcher port races in CI: ephemeral port + `/healthz` polling with deadline,
  never a fixed port (Phase 1 fixture-server lesson).

### WS7 — Studio v0 (`ui/` + embedding in `nyx-server`)

**Scope in** — exactly the roadmap's four areas (strategy A6: *no new Studio
surface without a usability-test gate*):

1. **Runs viewer:** jobs list (state/op filters, cursor pagination), job
   detail with stats, live progress (SSE via WS3, polling fallback),
   cancel action.
2. **Dataset browser:** dataset list, item preview (paged), export buttons
   (JSONL/CSV/Parquet via the export job; requires `dataset:export` — denied
   state shown honestly), dataset stats.
3. **Schedule editor:** form for cron/interval + target op (minimal spec
   fields — crawl seeds/limits/dataset first; expose only what the U11 flow
   needs, D6) + enabled toggle + run history (last job link).
4. **Monitor list:** monitors with last-change state, diffs view (structured
   diff rendering, before/after snapshot refs).

- Stack (locked, repo-structure): **Vite + React**, `ui/package.json` →
  `dist/`, embedded into `nyx-server` static assets and served under `/ui`
  by `nyx serve` (same port). Consistent with Phase 1's placeholder manifest.
- Auth (FR-42): loopback owner mode → no login; server mode → API-key login,
  CSRF-protected session cookie (WS2 machinery), short-lived tickets reserved
  for Phase 3 live view. Sanitised previews only (security T2: fetched
  content inert in the DOM — no raw-HTML rendering of page content).
- i18n-ready templates, en-first (FR-40). Accessibility baseline: keyboard-
  reachable forms, labelled controls (the U11 participant may use assistive
  tech; don't design it out).
- CI: new `ui.yml` (repo-structure CI table anticipates it): lint + build +
  smoke against a live `nyx serve` (fetch `/ui`, assert asset bundle loads,
  exercise one API round-trip). `just gen`-style cleanliness: the built
  `dist/` is a CI artefact embedded at *server build* time — decide in probe
  whether `dist/` is committed (recommendation: **not committed**; CI builds
  UI first, then the Rust binary embeds it, mirroring how sdks consume
  generated models; release workflow does both).

**Scope out:** live view / screencast / session screens (Phase 3, FR-25);
principals admin UI (Phase 4 roadmap); teach-by-example wizard (P4, Phase 3);
schema-generated forms (architecture §6.5: v2 consideration — v1 forms are
hand-built); any Studio surface beyond the four above.

**Governs:** FR-40, FR-42, FR-29/30/32 (Studio halves); `architecture.md` §6.5;
`repo-structure.md` (`ui/` row, CI stages); `security-and-compliance.md` T2, T6.

**Dependencies/order:** needs WS3 (REST) + WS2 (auth/CSRF) stable — Batch 7,
last of the build batches; the U11 protocol (WS9) is drafted against Batch 7's
first working build, not at the end.

**Acceptance tests**

- `ui.yml`: install (locked by `package-lock.json` committed in Batch 7) →
  lint → build → serve-smoke (headless fetch + one scripted browser pass over
  the four screens against the fixture server, dispatch/weekly tier if
  per-push cost bites — probe).
- Contract: every form field's schema parity vs `nyx-iface` (drift test —
  architecture §6.5 parity contract-test); export button issues the WS1 export
  job and surfaces `authz_scope_missing` state without a key grant.
- Security: page-content preview fixtures (hostile HTML/JS in a dataset item)
  render inert; CSRF test from WS2 passes through the real UI login flow.
- U11 rehearsal (WS9): a developer-run walkthrough of the exact participant
  script must pass < 10 min before any non-developer session is booked.

**Risks / probes**

- **Embedding + build size (probe, Batch 0/7 boundary).** Embedding mechanism:
  **recommendation:** `rust-embed` (probe licence/MSRV/build-time cost);
  fallback `include_dir`. Watch total binary size vs the Phase 1 platform
  cells' build times (macOS-Intel leg was already the slow one) — the UI
  build must not land in the per-push Rust gate; it is its own workflow job
  whose artefact the release build consumes.
- Half-working-dashboard risk (strategy A6): the four screens ship read-honest
  (disabled states with reasons for Phase 3 features) rather than stubbed-live.
- Node version drift: pin in `ui.yml` + `package.json` engines (Node LTS
  22/24/26 per NFR-10; verify the exact LTS list at implementation date).

### WS8 — CLI completion (`nyx-cli`)

**Scope in** — remaining `api-spec.md` §5 inventory, all on the embedded engine
(owner principal, local DB direct — no `serve` needed except where noted):

- `job ls|get|cancel|logs <id…>` (real, replacing today's print-the-request stub),
- `schedule ls|add|rm` (+ minimal text wizard for `add`; Studio is the primary
  no-code path — the wizard is a thin scriptable form, not a second Studio),
- `dataset ls|items|export <name> [--fmt jsonl|csv|parquet]`,
- `monitor ls|add|diffs <id>`,
- `webhook ls|add|rm` (HTTPS only; `file:`/`command:` registration via CLI is
  **refused** with a pointer to config — §3a),
- `auth key create|list|revoke <name> [--scopes …] [--budget …]` (owner-local
  key management against the same `nyx-auth` store),
- `store gc [--dry-run]` two-phase sweep + `purge --url-set <file>` subject
  erasure (`data-model.md` §5; security §6),
- `export --everything <dir>` (datasets+snapshots+artefacts+jobs+audit),
- `serve` (real: WS3 executor + scheduler + `/mcp` + Studio), `mcp --agent`
  enforcement, `studio` (open browser at a running serve, or start one),
- `plugin ls` (v1: lists internal strategy slots; enable/disable refused
  honestly until Phase 5), `session run` stays Phase 3 (today's `session
  create` stub gains the honest `configuration_required` message, exit code
  per table below — no fake capability).
- Cross-cutting (api-spec §5 rules): every subcommand `--json`; stable exit
  codes **0 ok, 2 usage, 3 target error, 4 policy/robots block, 5 storage,
  6 internal** (reconcile Phase 1's existing uses — config corrupt = 6,
  no-browser render = 3 + hint — and document the full table in `--help`);
  TTY progress degrades to logs under non-TTY; grant flags from Phase 1
  (`--allow-private-host … --allow-private-reason`, `--override-robots
  --reason`) unchanged and now also audit-stamped via WS2.
- `doctor` extensions: storage backend (SQLite/PG/S3 reachability), Studio
  bundle presence, principal/key posture in server mode — hard failures only,
  as today.

**Scope out:** `session watch` (v1.1, api-spec §5); `worker` personality
(Phase 4); `bench run` shim in the shipped binary (deferred since bench-v0 §1.1
— the harness stays its own crate; revisit post-Phase 2); plugin enable/disable.

**Governs:** FR-36, FR-41; `api-spec.md` §5 (complete inventory); `architecture.md`
§4.1 (embedded personalities).

**Dependencies/order:** Batch 8, after WS1/WS2/WS3 shapes freeze; `job`/`dataset`
commands can land incrementally per batch as their APIs stabilise (Phase 1
precedent: `extract`/`map` landed when real). CLI is also an exit-criterion-3
surface, so its-readiness gates WS9, not vice versa.

**Acceptance tests**

- CLI contract suite (extends Phase 1's exit-code/`--json` tests): every new
  subcommand — happy path vs fixture server + local store, `--json`
  machine-readability, exit-code table per failure class (robots block = 4,
  storage busy = 5, usage = 2), non-TTY log degradation.
- Embedded-vs-serve parity: same dataset produced by `nyx crawl` (embedded)
  and by CLI-submitted job under `serve` → identical items (feeds WS9).
- `scripts/check-deps.py` updated for any new crate edges; `just lint` green.

**Risks / probes**

- Surface sprawl in one crate (`nyx-cli` is already ~2,100 lines): keep each
  subcommand a thin mapping over `nyx-iface`/platform crates (architecture §6.3
  contract tests assert flags/outputs match op definitions) — no business logic
  in the binary shell.

### WS9 — Verification pack (exit criteria 1–3 + strategy experiment)

**Scope in**

1. **MCP agent-loop scenario pack** (exit criterion 2): scripted agent tasks
   ("crawl this docs fixture and summarise the changelog with citations",
   "extract fields X from these 20 pages into a dataset", "monitor these
   pages and report what changed") executed by a hermetic fake-agent client
   over stdio MCP against the fixture server — **plus** at least one real
   client run (dispatch/manual, transcript kept as artefact). Pass bars:
   task success ≥ 90%, tokens-per-task below the per-scenario budget,
   runaway-loop scenario stops cleanly on `budget_exceeded` (WS2). Lives in
   `tests/` (repo-structure: agent-loop scenario tests). A thin skeleton lands
   in Batch 2 (against WS3/WS5 early builds) so failures surface early; the
   full pack gates exit.
2. **Same-job-across-surfaces contract test** (exit criterion 3): one fixed
   crawl spec submitted five ways — CLI (embedded), REST, MCP (stdio agent),
   Python SDK, TS SDK, and Studio's API path (the browser form posts the same
   REST op; a headless pass counts, the human U11 run is criterion 1) —
   asserting identical dataset items (content hash), identical job stats
   modulo timing, and **one audit trail**: a single job→page→snapshot id chain
   (NFR-12) inspectable from every surface.
3. **U11 usability protocol** (exit criterion 1): written protocol *before*
   recruitment — participant brief (non-developer, zero terminal), task script
   (form → scheduled crawl → CSV download), success measures (< 10 min,
   zero terminal usage, task completion unassisted), moderator script,
  consent/recording terms, failure taxonomy. **Owner + a real non-developer
   are required for the scored runs** — the owner (or delegate) moderates and
   owns logistics (recruiting, scheduling, consent, data handling); CI can
   only rehearse it (developer walkthrough, WS7). Criterion wording needs
   ≥1 completing non-developer; **recommendation: 3–5 participants** so one
   person's fluency can't pass the gate alone (owner decides, D4). If Studio
   fails U11, the strategy disposition is explicit: Oona/Studio is an
   evidence-gated bet (strategy §2b.5) — a failed gate means fixing Studio or
   narrowing its claim, not lowering the bar silently.
4. **MCP-vs-CLI experiment** (strategy §2b.3): identical external-agent-style
   tasks run over MCP and over a CLI skill, pre-registered margin (≥20%
   composite task-success/time/token advantage for MCP). Pre-registration
   (tasks, budget, margin, decision rule) is committed *before* running
   (Batch 2 skeleton). Outcome feeds the Phase 3 wedge decision either way.
5. **Regression + security closeout:** `just gen` clean; NyxBench nightly
   floors still green (fidelity/throughput are §6 release gates — Phase 2
   changes must not regress the store hot path; PG backends re-run the
   throughput-relevant store tests); per-phase security review (roadmap
   ongoing tracks) over the new powers (webhook delivery, elicitation gate,
   Studio auth) with an adversarial pack extension: webhook SSRF variants,
   prompt-injection fixtures against the elicitation gate, export
   secret-scan fixtures.

**Scope out:** Phase 3 gates (extraction F1 ≥ 0.95, 24h session soak,
30-second demo) — none of them move into Phase 2; public-corpus agent runs
(hermetic fixture only, plus the real-client smoke).

**Governs:** roadmap Phase 2 exit criteria 1–3; `testing-and-benchmarks.md` §5,
§6; product-spec U7, U9, U10, NFR-11, NFR-12; strategy §2b.3, P1 kill criterion.

**Dependencies/order:** skeleton Batch 2; scored runs Batch 9 (exit). U11
protocol drafted Batch 7 (needs a walkable Studio), executed Batch 9.

**Acceptance tests** — these *are* the acceptance tests (§Exit mapping maps
each criterion to its evidence artefact). Named homes: `tests/agent_loop/`
(new), `tests/cross_surface.rs` (new), `docs/phase2/u11-protocol.md` +
run records (new, at execution time), `.github/workflows/` agent-loop job
(dispatch + weekly, hermetic — following the s3-spike precedent of keeping
heavy/browser jobs out of per-push CI).

**Risks / probes**

- Fake-agent optimism: a scripted client that never misunderstands flatters
  the 90% bar. Mitigate: scenario tasks include one underspecified prompt and
  one hostile-content fixture per pack; the real-client smoke is reported
  alongside, never merged into the hermetic percentage.
- U11 recruitment is the schedule risk with no engineering workaround — start
  logistics in Batch 7, not Batch 9 (D4).
- "Identical results" across surfaces must respect determinism's exact terms
  (same snapshot + options + pipeline version + deterministic strategy,
  NFR-8): the contract test pins all four, or it compares nothing.

## Batch sequence

Batches follow the Phase 1 pattern: each lands behind green cloud CI
(`just lint` → `just test` → `just gen`, `--locked`), updates
`docs/phase2/PHASE2.md`'s run log (created at execution time, mirroring
`PHASE1.md`), and names its evidence. Batches overlap where safe (roadmap);
the dependency spine is: **Batch 0 specs/probes → Batch 1 iface+store → WS1/WS2
platform → WS3 REST → everything that consumes REST**; WS4 (PG/S3) parallels
from Batch 5 once the trait is stable.

| Batch | Content (workstreams) | Exit evidence for the batch |
|---|---|---|
| **0 — Adopt & probe** | Spec-adoption PRs: P0/P1/P7 into `api-spec.md` (§2 ops, §4 tools/resources), `data-model.md`, `security-and-compliance.md` §10 (elicitation row) — or recorded deferrals (D3). **Spike S6**: rmcp 3.x MRTR/elicitation + ≥2 real clients (dated evidence). **Parquet probe** (D1), cron-crate check, `object_store` probe, PG dialect inventory, Python-transport probe (D5), Studio embed probe. All probe kill criteria recorded | Merged spec amendments (or deferral notes) + probe records with recommendations accepted/rejected. No code beyond spike branches-or-docs **✅ Done 15 Dec 2026** — see §Batch 0 status below. |
| **1 — Platform foundation** | `nyx-iface` platform types (schedule/dataset/monitor/webhook/principal/budget/export/reprocess-if-adopted); store schema v4 (entities above) on SQLite + trait extraction begins (WS4 trait half); `nyx-jobs` lifecycle + scheduler cron; `nyx-auth` core (keys/scopes/budgets/audit) — WS1+WS2 on SQLite, owner mode only | Contract tests per WS1/WS2; v3→v4 migration read-back green in CI; `just gen` clean with new ops on all projections **✅ Done 15 Dec 2026** — see §Batch 1 status below. |
| **2 — REST live** | WS3 full (`nyx-server` real handlers, SSE replay, idempotency, pagination, metrics, OpenAPI); `serve` as executor + scheduler-lease holder; WS2 middleware enforcing scopes on every route; WS8 incremental (`job ls/get/cancel/logs` real) | REST contract suite green; agent-loop pack **skeleton** (2 hermetic scenarios) green in dispatch job; security review of auth middleware before non-owner paths open **✅ Done 15 Dec 2026** — see §Batch 2 status below. |
| **3 — Datasets out + monitors + webhooks** | Export formats incl. Parquet (post-probe); `nyx-monitors` diffing + RSS/Atom; webhook dispatcher HMAC/retries/dead-letter + owner-config `file:`/`command:`; P0 reprocess job kind (if adopted); WS8 `dataset/monitor/webhook/store/export` commands | WS1 acceptance suites (exports round-trip, webhook sink, monitor goldens); `nyx export --everything` round-trip on a fixture store **✅ Done 15 Dec 2026** — see §Batch 3 status below. |
| **4 — MCP complete** | WS5 full tool set on stdio `--agent`; elicitation gate (if S6 passed); HTTP `/mcp` via serve; P7 resources (recall per probe). WS8 `auth` commands + hardened `mcp` CLI | WS5 suites green incl. elicitation (or documented fallback); tool-list snapshot diff reviewed; agent-loop skeleton now runs through the real MCP path **✅ Done 15 Dec 2026** — see §Batch 4 status below. |
| **5 — Postgres + S3** | WS4 completion: PG schema/migrations/claims; `object_store` fs+S3 blob backends; CI service containers; compose smoke. Callers off the concrete SQLite type | Backend-parameterised contract suite green on SQLite+PG+MinIO; v3-fixture migration read-back on PG; compose smoke transcript **✅ Done 15 Dec 2026 (live PG+SeaweedFS contract green — see §Batch 5 status)** — see §Batch 5 status below. |
| **6 — SDKs** | WS6 both clients + launchers + SSE/webhook helpers; `sdks.yml` live-contract job | Live contract suites green vs ephemeral `nyx serve` (py 3.11–3.13, ts build+tests) **✅ Done 15 Dec 2026** — see §Batch 6 status below. |
| **7 — Studio v0** | WS7 scaffold (Vite+React), four screens, server-mode login/CSRF, embed into `nyx-server`, `ui.yml`. U11 protocol drafted; developer rehearsal | `ui.yml` green (lint/build/serve-smoke); parity drift test; rehearsal < 10 min by a developer (not the scored run) **✅ Done 15 Dec 2026** — see §Batch 7 status below. |
| **8 — CLI finish** | WS8 remainder (`schedule add` wizard, `auth`, `studio` opener, `plugin ls`, `doctor` extensions); `--profile` wiring (FR-41) | CLI contract suite green incl. exit-code table; embedded-vs-serve parity check green **✅ Done 15 Dec 2026** — see §Batch 8 status below. |
| **9 — Verification & exit** | WS9 scored runs: full agent-loop pack, cross-surface contract test, MCP-vs-CLI experiment, U11 sessions with non-developer(s); security closeout review; NyxBench regression check; exit arbitration recorded in this file's successor run log | Exit-criteria evidence table (below) complete; residual risks recorded honestly (Phase 1 precedent: met-with-residual where the evidence says so). **Evidence collected 15 Dec 2026** — see §Batch 9 status + `docs/phase2/agent-loop-results.md`; exit arbitration pending (not declared in Batch 9) |

## Exit-criteria mapping

| Roadmap criterion (verbatim core) | Workstreams/batches | Evidence artefact |
|---|---|---|
| 1. U11 completed by a non-developer: form → scheduled crawl → CSV download, < 10 min, zero terminal | WS7 (Batch 7), WS9 protocol + scored runs (Batch 9) | `docs/phase2/u11-protocol.md` + dated run records (times, terminal-use attestation, moderator notes); CI rehearsal transcript as supporting (not substitute) evidence. **Batch 9 (15 Dec 2026): scripted smoke green again ([49676318499](https://github.com/20Youssef10/nyx/actions/runs/49676318499), 1 passed), single dispatch, no rerun. Criterion remains UNMET — no real non-developer run yet (D4); see `docs/phase2/agent-loop-results.md` §4.** |
| 2. MCP agent-loop pack green (≥90% task success, tokens/task below budget, budget stops runaway cleanly) | WS5 (Batch 4), WS2 budgets (Batch 1), WS9 pack (skeleton Batch 2, scored Batch 9) | `tests/agent_loop/` results + CI agent-loop job run links; budget-stop scenario transcript; real-client smoke transcript reported separately. **Batch 9 (15 Dec 2026): `crates/nyx-mcp/tests/agent_loop.rs` scored pack 10/10 (100%), budget-stop hard gate passed, 6,746 token-bytes total — [49675451579](https://github.com/20Youssef10/nyx/actions/runs/49675451579); table in `docs/phase2/agent-loop-results.md` §1. Hardening (16 Dec 2026): pack re-scored 10/10 under corpus scoping (recall scenario reseeded via crawl + distractor ranking; 7,245 token-bytes) — run 49704055192.** |
| 3. Same job via CLI/REST/MCP/SDK/Studio — identical results, one audit trail | WS1–WS8 surface wiring (Batches 1–8), WS9 contract test (Batch 9) | `tests/cross_surface.rs` run + dataset content-hash comparison across the five submissions + audit-chain dump (job→page→snapshot). **Batch 9 (15 Dec 2026): CLI/REST/MCP legs identical URL sets, per-URL snapshot SHA-256 and terminal stats (pages=3, items=3), REST+MCP `job.submit` audit attribution asserted — [49675451579](https://github.com/20Youssef10/nyx/actions/runs/49675451579); SDK/Studio legs doc-linked to Batch 6/7 evidence runs (49644582934; Batch 7 ui build+serve-smoke job 49653629793, ui-e2e job 49655974492). See `docs/phase2/agent-loop-results.md` §3. Hardening (16 Dec 2026): criterion narrowed — CLI/REST/MCP/SDK hash-identical in ONE test (Python SDK leg added vs spawned `nyx serve`; run 49704055192, hashes unchanged); Studio via e2e run. Residual narrowed and stated: Studio content-hash identity remains e2e evidence, not in-test.** |

Internal gates for every batch (not exit criteria, but merge blockers):
`just lint` (fmt + clippy `-D warnings` + `scripts/check-deps.py`), `just test`
(`--locked`), `just gen` clean; NyxBench nightly floors unregressed
(`testing-and-benchmarks.md` §6.2 — throughput ≥98% of previous release);
security review before Batch 4's elicitation/webhook powers are reachable from
any non-owner surface.

## Not Phase 2

| Item | Home | Why |
|---|---|---|
| Cluster mode (`--mode cluster/worker`, coordinator, frontier redesign, heartbeats) | Phase 4 (FR-14) | Roadmap Phase 4: "cluster design first… currently undesigned". PG leases land in Phase 2; the cluster does not |
| Browser sessions, action language beyond v0, profiles/vault, live view, HITL | Phase 3 (FR-21..26) | Roadmap Phase 3. Session REST/MCP routes are advertised `configuration_required` stubs in Phase 2; `screencast`/`profiles` capability flags stay false on Phase 1 evidence |
| Extraction ladder completion (semantic/heuristic/LLM strategy, `answer` implementation, chunking completion FR-18) | Phase 3 (FR-15..19 full) | F1 ≥ 0.95 gate is Phase 3 exit criterion 1 |
| Teach-by-example (P4) | Phase 3 Studio experiment | ≥90% held-out field-accuracy gate; usability-gated |
| WASM plugin runtime, plugin index operation | Phase 5 (FR-43b) | v1 ships the `nyx-plugin-api` internal slot only (FR-43a) |
| `nyx-erebus` stealth sidecar, CAPTCHA adapters | Phase 5 (FR-44) | Separate native artefact, counsel-gated; never in the default binary |
| PDF parsing (FR-8), CDP attach-endpoint compat (FR-9), search provider adapters (FR-45 full), orgs/multi-tenancy (FR-35), session fleets (FR-27), OS-keychain vault (FR-26 full) | v2 / Phases 4–5 (§8 ledger) | Unchanged by Phase 2 |
| Portable job bundles (P8) | Phase 2–3 disposition → earliest Phase 3 here | Not named in the roadmap Phase 2 bullets and not in any workstream above; requires its own adoption + threat pass (default-deny grants on import) |
| Offline replay (P3), drift doctor (P9), embeddings (P10), archive-aware crawling (P6), visual monitor scoring | v1.1 / after P0+P4 / deferred / v2 plugin / v2 | Strategy dispositions; none gates Phase 2 exit |
| Platform code-signing, Helm chart (official), principals admin UI | Phase 4 | Roadmap Phase 4 ops items; compose quickstart is the official deployment in Phase 2 |

## Consolidated risks & mitigations

| # | Risk | Mitigation (where owned) |
|---|---|---|
| R1 | Postgres dialect port drags (SQLite-isms from v1→v3 growth) | Batch 0 SQL inventory + per-backend DDL arrays; trait contract suite on both backends before callers migrate (WS4) |
| R2 | rmcp elicitation/MRTR or client support absent | Spike S6 with kill criterion; WS5 fallback is Studio-side confirmation — exit criterion 2 does not depend on it (WS5, D2) |
| R3 | Parquet crate fails licence/MSRV/size checks | Probe-gated adoption with hand-rolled fallback only if forced; exports are a job kind, so a late swap touches one module (WS1, D1) |
| R4 | Studio half-working reputation harm (A6) / U11 gate failure | Scope locked to four screens; honest disabled states; U11 protocol rehearsed by developer first, scored by non-developer(s) (WS7/WS9, D4) |
| R5 | New privileged surfaces (webhooks, elicitation, Studio auth) ship a Phase-1-style Gate-A gap | No-power-before-review rule: grant check + audit + fail-closed first, security review at Batch 2 (WS2) and Batch 4 (WS5) gates |
| R6 | Budget accounting gaps (submit-time only) | Per-claim/per-page accounting points from the Phase 1 driver; runaway-loop scenario is a named WS9 test (WS2) |
| R7 | Store hot-path regression from trait/schema-v4 work (throughput is a §6 gate) | NyxBench nightly floors watched per batch; v4 migration additive; PG work isolated behind the trait (WS1/WS4) |
| R8 | CI cost/flake from service containers, UI build, live SDK/agent jobs | Path-filtered + dispatch/weekly tiers per Phase 1 CI-diet precedent; per-push gate stays lint+msrv+ubuntu test+gen (WS4/WS6/WS7/WS9) |
| R9 | Scope colonisation by Phase 3 items (sessions, ladder completion, teach-by-example) | §Not Phase 2 table is normative for the exit arbitration; session routes stub-honest at `configuration_required` |

## Open owner decisions

Genuinely blocking or scope-changing; everything else is decided by the specs
cited above. (D-numbers are referenced from the workstreams.)

- **D1 — Parquet dependency acceptability (blocks WS1 export completion).**
  Accept a new Apache-2.0-compat-checked `parquet`-crate dependency if the
  Batch 0 probe passes (licence via `cargo deny`, MSRV, size, streaming API)?
  Recommendation: yes, probe-gated. Without it, Parquet slips and FR-30 is
  met only for JSONL/CSV — that would need recording as a Phase 2 residual.
- **D2 — Elicitation fallback.** If Spike S6 finds rmcp/client elicitation
  absent, accept the P1 kill criterion (Studio-side confirmation only,
  fail-closed on MCP for privileged actions) for Phase 2, revisiting when
  client support lands?
- **D3 — Adopt P0/P1/P7 into specs now?** Batch 0 assumes spec amendments
  (`api-spec.md` §2/§4, `data-model.md`, security §10) adopting offline
  reprocessing, the elicitation gate, and web-memory resources/recall before
  code. Alternatively defer any/all to Phase 3 and strike them from Phase 2
  scope. Recommendation: adopt P1 (subject to S6) + P7 resources; adopt P0
  only with its spec text in Batch 0; `recall` rides the FTS probe.
- **D4 — U11 logistics (blocks exit criterion 1).** Who recruits the
  non-developer participant(s) (recommendation: 3–5, minimum 1 completing),
  who moderates, remote or in-person, consent/recording/data-handling terms,
  and when. This is owner time, not engineering time — start in Batch 7.
- **D5 — Python SDK transport dependency.** Accept `httpx` (sync+async) into
  the currently zero-dependency `nyx-py`, probe-gated on licence/MSRV?
  Recommendation: yes. Fallback: stdlib sync reference client.
- **D6 — Studio schedule-editor field scope.** Which op specs does the v0 form
  expose (recommendation: crawl only — seeds, include/exclude, limits,
  dataset, cron/interval — matching the U11 script exactly)? Every extra field
  is U11 risk.
- **D7 — Backend CI spend.** Postgres + MinIO service containers on a
  path-filtered job (Batch 5): accept the minutes/flake budget, with the
  Phase 1 diet pattern (weekly/dispatch tiering) if per-push cost bites?
- **D8 — Honest Phase 3 stubs on REST/MCP.** Sessions (and `answer`/`search`)
  advertised but `configuration_required` (503) through Phase 2 — accept this
  interruption of "all §3 endpoints" being *executable*, in exchange for never
  hiding catalogue entries?
- **D9 — MCP-vs-CLI experiment pre-commit.** Agree now that a <20% MCP margin
  demotes MCP from wedge to adapter-among-equals for Phase 3 resourcing
  (strategy §2b.3), so the Batch 9 result is acted on either way?
- **D10 — Export secret-scan scope.** Quarantine behaviour for scanned exports
  (security T4): block-and-report vs warn-and-deliver for CSV/Parquet (the
  scan is regex-class heuristics — false positives on legitimate product data
  are plausible). Recommendation: block with a named finding list + owner
  override recorded in audit; confirm or adjust.

## Assumptions and constraints

- Verification is cloud-only: no local `cargo build/test` on the maintainer
  machine; every batch's evidence is a GitHub Actions run link (`just lint` /
  `just test` / `just gen` per the repo `AGENTS.md` commands block).
- `nyx-iface` default features stay serde/schemars-only (utoipa opt-in for
  `nyx-server`; tokio never enters it) — new platform types follow the same rule.
- Dependency direction enforced by `scripts/check-deps.py`: surfaces → iface →
  platform → engine → store; new documented edges expected: `nyx-jobs →
  nyx-crawl` (downward, job execution), `nyx-server → nyx-mcp` (serve hosts
  `/mcp`), `nyx-monitors → nyx-jobs` (existing exception). No other lateral edges.
- Determinism terms unchanged (NFR-8): same snapshot + options (incl.
  recipe/plugin hashes) + pipeline version + deterministic strategy. P0
  reprocessing and cross-surface identity (criterion 3) are stated in exactly
  these terms.
- Identities never merge; page content is always `source_trust:
  untrusted_web_content` and never authorises tools, credentials, scopes,
  private hosts, or `evaluate` — including inside elicitation prompts and
  Studio previews.
- Versions named in specs but not re-verified here (rmcp 3.x line, sqlx 0.9.x,
  chromiumoxide `=0.9.1`, generator pins in `scripts/gen.sh`) are re-verified
  on crates.io/docs.rs at the batch that touches them, date-stamped in the
  implementing PR — the planning environment had no registry access on
  15 Dec 2026, so this plan asserts no unverified version or licence facts.

## Owner decisions (15 Dec 2026)

Recorded at Batch 0 integration (15 Dec 2026). These decisions resolve
the open questions above; where they differ from a recommendation in the
planner text, this section governs.

- **D3 — Adopt P0, P1, P7.** Offline reprocessing (P0), the MCP
  elicitation gate (P1), and web memory/recall (P7) are adopted into
  Phase 2 scope and into the canonical specs in Batch 0 (see Step 2
  amendments), subject to the probe kill criteria in `batch0-probes.md`.
- **D1 — Dependencies blanket-approved, licence-clean.** New
  dependencies are approved in principle provided they are
  licence-clean for this Apache-2.0 project (Apache-2.0/MIT-compatible
  only, verified per crate in the Batch 0 probes and again at
  implementation time via the workspace licence gate).
- **D4 — U11 exit criterion via scripted smoke substitute.** The U11
  exit criterion is pursued via a scripted smoke substitute for
  evidence; the criterion itself is recorded **UNMET** pending a real
  non-developer run. The roadmap wording is preserved verbatim in the
  exit table — it is not rewritten to match the substitute.
- **D7 — Postgres/MinIO CI service containers approved.**
  Dispatch/weekly-gated (path-filtered), per the Phase 1 CI diet.
- **D2 (orchestrator-decided) — Elicitation fallback = fail-closed.**
  No confirmation → no action. The Studio confirmation UI is the
  manual path. Applies if Spike S6 finds no viable client path.
- **D5 (orchestrator-decided) — Python `httpx` approved subject to
  probe** (licence/MSRV), for the sync+async SDK transport.
- **D6 (orchestrator-decided) — Schedule-editor fields:** cron/interval
  + op + dataset + advanced spec-JSON. No broader field set in v0.
- **D8 (orchestrator-decided) — Session routes:** Phase 2 session
  routes return `configuration_required` (503) honestly; sessions are
  Phase 3.
- **D9 (orchestrator-decided) — MCP-vs-CLI experiment pre-commit:** if
  the CLI-skill composite is within 20% of MCP, MCP investment demotes
  to spec-minimum maintenance.
- **D10 (orchestrator-decided) — Export secret scan:** exports scan for
  secret-like patterns and quarantine (fail the export with a
  diagnostic) by default.

## Batch 0 status (15 Dec 2026)

- [x] Plan + owner decisions committed (`cb092e0`): D3 adopts P0/P1/P7,
  D1 blanket licence-clean dependency approval, D4 U11 scripted-smoke
  substitute (criterion UNMET), D7 PG/MinIO CI containers approved;
  orchestrator-decided D2 (fail-closed elicitation), D5 (httpx subject
  to probe), D6 (schedule-editor fields), D8 (session routes 503),
  D9 (MCP-vs-CLI 20% pre-commit), D10 (export secret-scan quarantine).
- [x] Spec adoption (`9bf45cb`): `api-spec.md` §2 ops + §3.5 endpoints +
  §4.1 tools/resources + new §4.3 elicitation gate + §5 CLI + §8 error
  codes; `product-spec.md` §5.8 FR-46..48 + §8 ledger; `data-model.md`
  §2.2/§2.3 reprocess job + DatasetVersion; `architecture.md` §8
  elicitation bullet; `extraction-spec.md` §5.1 reprocess determinism.
- [x] Probes recorded in [`batch0-probes.md`](batch0-probes.md):
  S6 elicitation/MRTR **adopt** (rmcp 3.13 server API verified;
  client-conditional at runtime, D2 fallback), `parquet` 60.2.0
  **adopt** (feature-trimmed), `croner` 5.0.2 **adopt** (replaces
  `cron-schedule`), `object_store` **0.14.2 adopt** (0.14.3 needs
  rust 1.95 > floor 1.94), Postgres dialect inventory **proceed**,
  `httpx` **adopt** (D5 satisfied), `rust-embed` 8.14.0 **adopt**.
- [x] Verification wording (D4): the U11 exit criterion is pursued via
  a scripted smoke substitute for evidence and is recorded **UNMET**
  pending a real non-developer run; the roadmap wording above
  ("completed by a non-developer … < 10 minutes, zero terminal usage")
  is preserved verbatim in the exit-criteria table and is not rewritten
  to match the substitute. The scripted smoke is supporting evidence
  only (WS9), never a substitute pass.
- [ ] Batch 1 implementation — **not started**; follows the owner's
  review of this Batch 0 report, per brief.

## Batch 1 status (15 Dec 2026)

- [x] `nyx-iface` platform types: principals/budget, schedules, datasets
  (+ export/reprocess FR-46), monitors/diffs, webhooks (secret
  write-only), recall (FR-47) — schemars + utoipa-mirrored, snake_case,
  no existing type changed.
- [x] `nyx-store` schema v4 + trait split: `SqliteStore` (alias `Store`
  kept), `StateStore` (job lifecycle + platform entities) / `AuthStore`
  (principals/audit/usage) traits; principals (argon2 PHC + sha256
  lookup), dual-read schedules (transactional rebuild; legacy
  `every_seconds` rows preserved, NO silent cron invention), monitors/
  diffs, webhooks, `audit_log`, `usage_daily`, `datasets` +
  `dataset_versions` tables (FR-46 §2.3). Migration test: hand-built v3
  DB upgrades preserving jobs/frontier/schedules; versions [1,2,3,4];
  init twice idempotent. Honest boundary: the frontier hot path
  (`complete_page`, batch claims) stays on the concrete store until
  Batch 5 completes trait extraction.
- [x] `nyx-auth` `PrincipalService`: bootstrap owner (idempotent,
  explicit-principal owner semantics — no ambient identity), argon2id
  keys (`nyx_<32B hex>`, plaintext once, hashes only stored; argon2
  0.6.0 + rand 0.10 licence/MSRV verified on crates.io 15 Dec 2026),
  authenticate (constant-ish + failure audit), `require_scope` with
  exact §10 strings, budget check/record (UTC-day windows), audit on
  create/revoke. Tests: key round-trip/wrong/revoked, scope deny,
  budget deny at limit, audit rows, owner bypass documented + tested.
- [x] `nyx-jobs` `JobService`: submit (scope+budget+audit+idempotent
  replay), get/list/cancel; executor `run_worker_once` — `crawl` via
  `nyx_crawl::run_crawl`, `scrape.batch`/`extract.batch` via shared
  `run_batch` (extract ladder runs per page when schema set; record
  payload persistence is Batch 3 dataset work), unsupported ops fail
  with recorded `configuration_required`; scheduler `tick` (lease,
  exactly one job per due schedule per tick — missed instants skipped,
  documented catch-up policy — croner 5.0.2 next-due / interval
  dual-read, deterministic idempotency keys); `run_worker_loop` with
  Notify cancel + bounded iterations. check-deps: jobs→{crawl,auth,
  fetch} same-layer platform edges documented in the gate.
- [x] Tests green in CI: store `v3_database_upgrades_preserving_rows`,
  `platform_crud_round_trips`; auth `key_round_trip_wrong_key_and_revocation`,
  `scope_deny_and_admin_creation_gate`, `budget_deny_at_limit_and_audit_rows`,
  `bootstrap_owner_is_idempotent_and_implicit_scoped`; jobs
  `submit_crawl_executes_and_writes_dataset`, `cancel_queued_prevents_claim`,
  `unsupported_op_fails_with_configuration_required`,
  `scheduler_tick_fires_exactly_once_per_due_schedule`,
  `worker_loop_bounded_iterations`. Existing S1/driver/bench suites green.
- [x] Evidence runs: fresh-resolve full green
  [49561118874](https://github.com/20Youssef10/nyx/actions/runs/49561118874)
  (lockfile regenerated via CI artefact after new deps:
  argon2/rand/croner/async-trait); `--locked` rerun
  [49561686495](https://github.com/20Youssef10/nyx/actions/runs/49561686495)
  **success**; Security (path-filtered, triggered by `Cargo.lock` change)
  [49561686405](https://github.com/20Youssef10/nyx/actions/runs/49561686405)
  **success** (cargo audit reported 1 warning, non-blocking).
- [ ] Batch 2 (REST live) — **not started**, per brief.

## Batch 2 status (15 Dec 2026)

- [x] Shared execution in `nyx-jobs`: `execute_scrape` (snapshot persisted
  via `put_snapshot`) / `execute_scrape_no_store` (CLI parity path) /
  `execute_map`; `nyx-cli` `scrape_url` HTTP leg + `map_url` delegate to
  them (render path unchanged in CLI). §8 `JobError` lives in nyx-jobs
  (`fetch_error_code` moved; CLI delegates) — `budget_exceeded` → HTTP
  429 (documented in `JobError::status`).
- [x] `nyx-server` real surface (`AppState`/`state_for`/
  `router_with_state`; Phase 0 stub `router()` retained for Spike S2
  contract tests): Bearer auth on all `/v1/*` + `/metrics` +
  `/openapi.json` (401 `authn_failed`; implicit owner only via explicit
  `allow_implicit_owner`, enabled by `serve` only on loopback binds);
  per-endpoint §10 scopes (scrape→`scrape`, map→`scrape`,
  extract→`extract`, submissions/jobs→`job`); real handlers for
  scrape (+batch), crawl, map, extract (+batch), jobs list (keyset
  cursor `"{created_at}:{id}"`, limit+1 probe), get, cancel, SSE
  events tail (`?after_seq=` resume, 250ms poll, synthetic terminal
  event), `/metrics` (5 Prometheus series), `/healthz`, `/openapi.json`.
  `Idempotency-Key` passthrough; budget checked at submit (429).
  Webhook `secret` / principal `api_key` appear in no OpenAPI schema
  (asserted in `contract_rest.rs`).
- [x] `serve_with_db(addr, db_path)`: scheduler tick loop (1s, lease) +
  4 worker loops driving `run_worker_once` (per-job outcomes feed
  metrics — same claim path as `run_worker_loop`), graceful Ctrl-C.
  CLI `serve` arm passes `default_db_path()`; loopback bind ⇒ implicit
  owner, non-loopback ⇒ keys mandatory.
- [x] Agent-loop skeleton (`agent_loop_skeleton.rs`, oneshot router,
  loopback fixture, scoped `net:private` grant path — no ambient test
  grants): A sync scrape (marker + trust + usage + snapshot persisted),
  B crawl job 202 → idempotent replay → poll to completed → store page
  rows via fresh connection → jobs-list cursor walk without overlap,
  C negatives (401 no-key / wrong-key, 403 scope-less principal).
  `contract_rest.rs`: all Batch 2 paths in OpenAPI, secret/api_key
  exclusion, cursor round-trip, metrics series.
- [x] Evidence: full-suite green incl. `gen` clean (regenerated
  OpenAPI/SDK artefacts + lockfile committed from CI artefact
  `generated-api`): [49571485021](https://github.com/20Youssef10/nyx/actions/runs/49571485021)
  **success**; Security (triggered by lock change)
  [49571104418](https://github.com/20Youssef10/nyx/actions/runs/49571104418)
  **success**.
- [ ] Batch 3 (datasets out + monitors + webhooks + P0) — **not
  started**, per brief. Known Batch 2 boundaries: REST `render=always`
  → `configuration_required` (render path CLI-only); scheduled crawls
  via `StartCrawl.schedule` → `configuration_required` until Batch 3
  schedule endpoints; session/answer/search routes land Batch 3/4 with
  honest 503s (D8).

## Batch 3 status (15 Dec 2026)

- [x] Store schema **v5**: `dataset_items.payload`, `deliveries`,
  `recipes`, monitor scheduling columns (`check_interval_secs` default
  3600, `last_checked_at`, `last_error`), webhook `secret` +
  `allow_private` columns (additive ALTERs). v4→v5 migration test
  preserves rows; versions [1..5]. Payload plumbed through
  `complete_page` / append paths (extract.batch records it via the
  driver schema path; crawl rows stay NULL).
- [x] Dataset endpoints + export executor (`dataset.export` op):
  list/get (id or name), NDJSON items page (`X-Next-Cursor`, keyset
  `(created_at, seq, url)`), export submit (scope `dataset:export`),
  `GET /v1/jobs/{id}/artifact` download (409 until completed).
  Streaming jsonl/csv/**parquet** (`parquet =60.2.0` pinned exact,
  feature-trimmed, no Arrow — fresh resolves drifted to a 60.3 API
  flip, hence the exact pin) via content-addressed blob. **Secret
  scan (D10)**: nyx_/sk-/AKIA/PEM detectors quarantine the export
  (`export_quarantined`, HTTP 422, no artefact written) — asserted at
  executor and job level, plus REST scope-deny and pagination.
- [x] Monitors (`nyx-monitors`): `check_once`/`check_all_due` —
  baseline-only first capture, SimHash `> threshold` fires DiffEvent +
  `monitor.changed` dispatch, failures stamp `last_error` without
  diffing. Serve scheduler tick runs due checks inline + dead-letter
  sweep (7d, hourly gate). REST create/list/diffs (scope `monitor`).
  Tests: baseline→change, below-threshold silence, signed dispatch
  capture, failed-fetch stamping.
- [x] Webhooks: REST register/list/revoke (scope `webhook:register`;
  HTTPS-only + SSRF-classified registration, secret ≥16 chars).
  **Secret-storage decision**: the security spec (§10/T11) mandates
  HTTPS-only + SSRF-guarded delivery but is silent on at-rest storage;
  HMAC signing needs the key, so the plaintext secret lives in the
  local DB column `webhooks.secret` (documented local-first tradeoff,
  `secret_hash` = sha256 fingerprint) and is **never** returned by
  any API/CLI output (asserted). Dispatcher: `WebhookTransport`
  trait, reqwest impl with resolve-once classification + pinned-IP
  connect, `X-Nyx-Signature: sha256=<hmac>` (known-vector test),
  5 attempts 1/2/4/8/16s backoff, deliveries rows, dead-letter
  retention. Emitters: job.completed/failed/canceled (executor +
  cancel), monitor.changed. `budget.threshold` emission **deferred**
  (would couple nyx-auth recording to dispatch; recorded here per
  brief allowance — revisit with Batch 4 MCP budget surfacing).
  Revoke = hard-delete, or disable when delivery history exists (FK
  retention). Real-loopback-TLS delivery test **not** included —
  fake-transport coverage only, stated honestly.
- [x] P0 reprocess (FR-46): `POST /v1/datasets/{id}/reprocess` (scope
  `dataset:reprocess`, added to security §10 + auth constants).
  Executor re-runs the ladder over existing snapshots only,
  deterministic-strategy allowlist (`llm:*`/`plugin:*` →
  `schema_invalid`), recipe lookup via `recipes` table, new immutable
  `DatasetVersion` + version-scoped items (`{name}@v{n}`), coverage
  (`snapshots_missing` counted, never invented). Determinism test:
  two runs → identical payload sets; llm rejection asserted.
- [x] CLI: `nyx dataset ls|items|export|reprocess`,
  `nyx monitor ls|add|diffs`, `nyx webhook ls|add|rm` on the embedded
  engine (owner principal, JobService for export/reprocess,
  `--secret-env` supported, secrets never printed).
- [x] Specs: api-spec §3.5 artefact-download route + §8
  `export_quarantined`; security §10 `dataset:reprocess` row.
- [x] Evidence: full-suite green incl. `gen` clean (Batch 3 OpenAPI
  surface regenerated from CI artefact): Rust
  [49591944092](https://github.com/20Youssef10/nyx/actions/runs/49591944092)
  **success**; Security (lockfile change)
  [49591944109](https://github.com/20Youssef10/nyx/actions/runs/49591944109)
  **success** (1 non-blocking audit warning).
- [ ] Batch 4 (MCP complete) — **not started**, per brief.

## Batch 4 status (15 Dec 2026)

- [x] Step 1 probes recorded in crate docs (`nyx-mcp` lib.rs header):
  direct `peer.elicit()` errors on 2026-07-28+ peers → gate uses MRTR
  `InputRequiredResult` + HMAC-sealed `requestState` there, direct
  `elicit_with_timeout` for 2025 peers; capability via
  `supported_elicitation_modes()` (fail-closed); HTTP via
  `StreamableHttpService` + `NeverSessionManager` (stateless) with
  per-request principal through axum `Extension` → `Parts.extensions`;
  duplex test harness per upstream `mrtr.rs`. rmcp pinned **=3.13.0**
  exact (fresh resolves drifted to 3.15 with API changes mid-batch).
- [x] Full tool set (29 tools: §4.1 incl. `dataset_reprocess`,
  `recall`, `principal_revoke`) delegating to the same services as
  REST; §8 JSON errors as tool results (protocol errors only for
  invalid params); per-tool §10 scopes; budget check on submit-class
  tools + `budget_remaining` surfaced when bounded. `session_*`,
  `answer`, `search` advertised returning `configuration_required`.
- [x] Elicitation gate (FR-48, §4.3 list exact: principal_create/revoke,
  webhook_register, dataset_export, dataset_reprocess, monitor_create
  with webhook): scope checked **before** the gate (test-verified),
  flat approve/deny form (secrets never requested), MRTR-sealed state
  binding tool+params-hash+principal, approve audits + executes,
  deny/failures fail closed (`elicitation_declined` 403 /
  `elicitation_unavailable` 503). Owner via stdio `--as-owner` goes
  through the same gate (no spec exemption; documented in code).
- [x] P7 resources: `snapshot://{id}` read + recent list (100,
  newest first), unknown id → resource-not-found protocol error;
  `recall` v0 lexical scorer over dataset items + snapshots
  (embeddings deferred per plan). Note: snapshot ACL is store-local
  in v0 (no per-principal dataset ownership column yet) — recorded.
- [x] HTTP `/mcp` mounted in `nyx serve` (stateless streamable HTTP,
  bearer auth middleware inserting the principal; REST unchanged).
- [x] CLI `nyx mcp --agent <name>` resolves a live provisioned
  principal (fail-closed exit 2 when missing/revoked/forgetting the
  flag); `--as-owner` requires stdin+stdout TTYs.
- [x] Tests (`mcp_surface.rs`, in-process duplex): full tool list;
  scrape with scoped `net:private` grant on loopback fixture +
  `ssrf_blocked` without; elicitation approve (row created) / deny
  (declined, no row) / incapable (unavailable, no row) / scope-first
  ordering; `configuration_required` for session×2/answer/search;
  resources list/read/unknown; recall hit over seeded corpus.
- [x] Evidence: Rust locked + gen clean
  [49606346577](https://github.com/20Youssef10/nyx/actions/runs/49606346577)
  **success** (mcp-tools.json regenerated: 29 tools); Security
  (lockfile change) [49606346665](https://github.com/20Youssef10/nyx/actions/runs/49606346665)
  **success**.
- [ ] Batch 5 (Postgres + S3) — **not started**, per brief.

## Batch 5 status (15 Dec 2026)

- [x] Blob abstraction (`nyx-store::blob`): `BlobStore` trait
  (`put` content-addressed write-if-absent / `get` / `exists`),
  `LocalBlobStore` (Phase 1 on-disk semantics verbatim: `ab/cd/<hex>`,
  temp+rename publish, no per-blob fsync), `S3BlobStore` + `AnyBlobStore`.
  `object_store` pinned **`object_store = "=0.14.2"`** — re-verified on
  crates.io 15 Dec 2026: MIT/Apache-2.0, rust_version 1.85; 0.14.3
  needs rust 1.95 > workspace floor 1.94 (Batch 0 probe stands).
  API notes (docs.rs 0.14.2, verified at implementation): convenience
  `put`/`get`/`head` live on `ObjectStoreExt::put(payload: PutPayload)`;
  session token is `with_token`; path-style is
  `with_virtual_hosted_style_request(false)`; plain-HTTP endpoints
  need `with_allow_http(true)` (set automatically for `http://`
  endpoints). **`AmazonS3` has no create-bucket API in 0.14.2**
  (docs.rs struct page verified) — bucket creation therefore lives in
  the contract workflow setup step (aws CLI / `mc` fallback), not the
  library.
- [x] Trait completion + handle design (chosen): `StateStore` extended
  with the full crawl hot path (`put_blob`/`put_snapshot`/
  `get_snapshot_body` via each backend's paired blob handle,
  `enqueue_frontier`, `claim_frontier`/`_batch`/`release_frontier`,
  `complete_frontier`, single-tx `complete_page`, `frontier_counts`,
  `append_dataset_item`, `record_events_batch`, `sorted_*`,
  `page_failure_counts`, `health`). `AnyStore { Sqlite, Postgres }`
  delegates `StateStore`+`AuthStore`+`BlobStore`. Call-site migration
  chosen **generic-over-`StateStore`** (least invasive): driver
  `run_crawl<S>`, `JobService<S>`/`MonitorService<S>` (defaults flipped
  to `AnyStore`; tests pin `S = Store`), export/reprocess/scrape/
  webhook helpers generic — S1/driver/bench suites keep calling the
  concrete SQLite store unchanged by inference. `SqliteStore`'s blob
  handle generalised to `AnyBlobStore` so any state×blob pairing is
  coherent; `connect_backend` returns the pair sharing one handle.
  Blob-first ordering invariant unchanged (orphan blob, never a
  dangling row).
- [x] Postgres backend (`nyx-store::pg`, sqlx `postgres` feature
  added): v1–v5 DDL ported (`BIGSERIAL` identity for `job_events`/
  `audit_log`, `BIGINT` counters/timestamps/flags, TEXT times stay
  unix-seconds for cross-backend uniformity), `schema_migrations`
  applied in order (v4 schedules transactional rebuild, v5
  `ADD COLUMN IF NOT EXISTS`), `$n` placeholders, `ON CONFLICT`
  with explicit targets, `RETURNING` seq/audit allocation
  (`seq_counters."next"` quoted), keyset comparisons cast
  (`$n::BIGINT`/`$n::TEXT`), claims via
  `SELECT … FOR UPDATE SKIP LOCKED` subqueries, `complete_page` in
  one sqlx `Transaction` with fencing inside the tx, deadlock/
  serialization SQLSTATEs (40001/40P01/55P03) mapped onto the same
  bounded `Busy` surface as SQLite. Port divergences found (recorded):
  `INSERT OR REPLACE` → all-column `ON CONFLICT DO UPDATE` (legacy
  `create_schedule` faithfully nulls cron/dataset on replace);
  `latest_page_by_url` reads nullable `simhash` as `Option`→0 where
  SQLite would panic on a NULL (baseline rows always set it);
  `create_dataset_version`'s in-statement `MAX+1` subquery keeps
  SQLite's shape — concurrent version inserts on PG can collide on
  the unique `(dataset_id, version_seq)` where SQLite serialised via
  its write lock (single-writer assumption, documented in reprocess).
- [x] Config selection (`nyx-store::config`, pure tested helpers):
  `NYX_DATABASE_URL` unset → SQLite at the caller's default path,
  `sqlite://…`/plain path → SQLite, `postgres://…`/`postgresql://…`
  → Postgres (pool max 8); `NYX_BLOB_BACKEND=local` (default,
  `NYX_BLOB_DIR` or `<db_dir>/blobs`) | `s3` (`NYX_S3_BUCKET`
  required, `NYX_S3_ENDPOINT`/`NYX_S3_REGION` optional,
  `NYX_S3_FORCE_PATH_STYLE=1` optional, credentials via standard AWS
  env in the builder — never read/logged by Nyx). Wired:
  `nyx serve`/`nyx mcp`/platform CLI/crawl all resolve via
  `BackendConfig::from_env` + `connect_backend`;
  `serve_with_backend`/`state_for_backend`/`services_for_backend`
  added (`serve_with_db` sqlite-path entry kept). `nyx doctor`
  reports `storage_backend` (`sqlite+local`, `postgres+s3`, …) and
  pings (SQLite integrity / PG `SELECT 1` 5s timeout / S3 bucket-head
  probe); connection strings are never printed.
- [x] Contract suite (`crates/nyx-store/tests/contract.rs`):
  backend-parameterised by `NYX_TEST_DATABASE_URL` /
  `NYX_TEST_BLOB_BACKEND` (unique ids per test; parallel-safe on
  SQLite temp dirs). Scenarios: principals CRUD+revoke+audit+usage,
  job claim fencing race (two owners, takeover, stale complete),
  frontier `complete_page` atomicity (dataset+event+links+stale
  no-op), blob dedup roundtrip (store↔blob agreement), scheduler
  lease + fire-once, monitors/diffs insert + keyset paging, seq
  monotonicity (events + dataset appends, duplicate append false).
  PR CI runs the SQLite+local variant in the workspace test job.
- [x] Live Postgres+S3 execution — **green 15 Dec 2026** via
  SeaweedFS (MinIO route exhausted first: Docker Hub/quay image
  pulls denied, [49622788815](https://github.com/20Youssef10/nyx/actions/runs/49622788815) /
  [49623159191](https://github.com/20Youssef10/nyx/actions/runs/49623159191);
  legacy dl.min.io paths 410; every dl.min.io server binary
  licence-gated — 2026-09-19 denies S3 ops offline, 2025-08-29 and
  2024-12-31 abort at startup, [49628997022](https://github.com/20Youssef10/nyx/actions/runs/49628997022) /
  [49629405461](https://github.com/20Youssef10/nyx/actions/runs/49629405461) /
  [49630160713](https://github.com/20Youssef10/nyx/actions/runs/49630160713)).
  SeaweedFS pin: **4.58** (2026-12-14) `linux_amd64.tar.gz` from
  `github.com/seaweedfs/seaweedfs` (org move; old chrislusf repo
  serves tags but no release assets), sha256 `3cb3b788…b7d7` from
  the GitHub API asset digest fetched 15 Dec 2026 (HEAD-verified;
  workflow re-verifies `sha256sum -c`). Flags verified against
  4.58 `weed/command/server.go`; allow-all S3 auth without
  `-s3.config` per `auth_credentials.go`. First SeaweedFS dispatch
  ([49632730080](https://github.com/20Youssef10/nyx/actions/runs/49632730080))
  exposed three real issues, all fixed without touching assertions
  or `S3BlobStore` code: (1) the `cargo test | tee` pipeline masked
  failures behind tee's exit code — now `pipefail`; (2) S3 object
  PUTs 500'd because `-ip.bind=127.0.0.1` bound loopback while the
  volume advertised the runner IP — now `-ip=127.0.0.1` plus a
  PUT/GET probe in setup; (3) on the shared Postgres the
  job-claim scenario claimed a sibling test's leftover queued
  jobs-row — scenarios now drain their own fixtures. Final green
  dispatch [49634931299](https://github.com/20Youssef10/nyx/actions/runs/49634931299):
  **7/7 contract scenarios passed live on Postgres 17 + SeaweedFS
  4.58** (0.95s test time). Weekly cron (Mon 06:17 UTC) re-enabled
  on this green. (Dispatch accounting: 3 executed SeaweedFS
  attempts + 1 accidentally-dispatched run cancelled at queue time
  on pre-fix code, 49633364791.)
- [x] Evidence: Rust fresh-resolve full green
  [49621397579](https://github.com/20Youssef10/nyx/actions/runs/49621397579);
  lockfile harvested + committed, locked full green
  [49623131949](https://github.com/20Youssef10/nyx/actions/runs/49623131949)
  (gen clean — no API surface change in Batch 5); Security
  (lockfile change) [49622573521](https://github.com/20Youssef10/nyx/actions/runs/49622573521)
  **success**. `aws-lc-rs` (via `object_store` aws + sqlx rustls)
  builds on the ubuntu + MSRV 1.94 legs in those runs.
- [ ] Compose smoke (`deploy/docker-compose.yml` quickstart against
  PG+S3) — **not done**: it needs the same live-service proof as the
  contract leg above; recorded as residual, not claimed.
- [x] Batch 6 (SDKs) — done 15 Dec 2026; see §Batch 6 status below.

### Storage backend env reference

| Variable | Values | Default |
|---|---|---|
| `NYX_DATABASE_URL` | `postgres://…` · `postgresql://…` · `sqlite://…` · plain path | unset → SQLite at `~/.nyx/nyx.db` (or `--db`/config `db`) |
| `NYX_BLOB_BACKEND` | `local` · `s3` | `local` |
| `NYX_BLOB_DIR` | filesystem path | `<db_dir>/blobs` (set explicitly with Postgres) |
| `NYX_S3_BUCKET` | bucket name (required for `s3`) | — |
| `NYX_S3_ENDPOINT` | custom endpoint URL (forces path-style; `http://` allowed) | AWS default |
| `NYX_S3_REGION` | region | builder env/default |
| `NYX_S3_FORCE_PATH_STYLE` | `1` | off (on when endpoint set) |
| AWS credential env (`AWS_ACCESS_KEY_ID`, …) | read by the S3 builder only | — |

## Batch 6 status (15 Dec 2026)

- [x] Python SDK (`sdks/nyx-python`, `nyx-py`): `httpx>=0.27,<1`
  declared (latest 0.29.0 verified on PyPI 15 Dec 2026; BSD-3-Clause
  per Batch 0 probe/D5). Sync `Nyx` + async `AsyncNyx` over REST:
  scrape (generated `ScrapeResult` dataclass — the one typed return,
  documented decision; all other ops plain decoded JSON), map,
  extract, `crawl.start` → JobHandle (`status/wait/cancel/events`),
  `scrape_many`/`extract_many` batch submits with optional
  poll-to-complete, jobs get/list/cancel/events/artifact, datasets
  list/get/items/export/reprocess (+ `dataset(id)` handle),
  monitors CRUD+diffs, webhooks CRUD, schedules/principals CRUD,
  recall, health. §8 mapping to `NyxApiError` with distinct
  `NyxConfigurationRequiredError`; bounded retries + jitter on
  retryable/transport failures. SSE parser shared by sync/async
  event streams (comments, multi-line data, id frames). Webhook
  helpers: `webhook_signature_header` / `verify_webhook_signature`
  (hmac-sha256, `compare_digest`).
- [x] Embedded launcher (both SDKs): `Nyx.embedded()` /
  `AsyncNyx.embedded()` / `Nyx.embedded()` (TS) spawn
  `nyx serve --addr 127.0.0.1:<free port>` with `NYX_DB` at an
  isolated store (temp dir unless `db_path` given), wait ≤30s for
  `/healthz` (stderr tail in the error on failure), loopback
  implicit-owner (no key); exit terminates only the spawned child
  (SIGTERM → SIGKILL). Bare `Nyx()`/`AsyncNyx()` with no URL
  auto-starts the same way (api-spec §6 sketch shape). Remote
  `Nyx(url=, key=)` never touches a binary. Discovery locked:
  `NYX_BINARY` → PATH → remote-only; **no binary bundled** in
  either package. TS launcher dynamically imports node builtins
  inside the start path only (browser-safe import).
- [x] Server fix found by the live leg (`67551a8`): async job
  execution dropped the submitter's `net:private` grant (sync
  scrape honoured it via per-request fetch options; crawl/batch
  used static worker options, so loopback/private targets
  SSRF-failed silently — job completed with 0 dataset items).
  `JobService::grant_fetch` now mirrors the sync paths: resolve
  submitter, require the scope, add per-host grants, audit
  pre-execution (`job.net_private_grant`).
- [x] TypeScript SDK (`sdks/nyx-ts`, `@nyx-js/sdk`): zero runtime
  dependencies (global fetch; `@types/node` dev-only for types).
  Mirrored surface: `Nyx` class with `scrape/map/extract`,
  `crawl.start` returning `JobHandle` with `events()` as
  `AsyncIterable` (fetch ReadableStream SSE parser), `jobs.*`,
  `datasets.*` (+ `dataset(id)`), monitors/webhooks/schedules/
  principals namespaces, `recall`, `NyxApiError` (+ distinct
  configuration-required subclass), async WebCrypto
  `verifyWebhookSignature`/`webhookSignatureHeader`. Generated
  `./schema` types re-exported. `npm test` = build + `node --test`.
- [x] Unit tests: Python **14** (httpx MockTransport: request
  shapes/auth header, §8 mapping, configuration-required
  distinctness, retry-then-success, SSE parser vectors, HMAC
  vectors, launcher missing-binary failure, async scrape+events;
  discovery tests kept, remote-mode stub test updated to the real
  REST client). TypeScript **8** (loopback stub REST server via
  node:http: auth header, error mapping, configuration-required,
  retry, SSE frames, WebCrypto vectors, embedded-missing-binary
  regression, findBinary). Local runs green (py 3.13 / node 24);
  CI matrix py 3.11–3.13 + node 22 green.
- [x] Live contract (first green [49644582934](https://github.com/20Youssef10/nyx/actions/runs/49644582934)):
  `sdks.yml` live job (dispatch + weekly Mon 06:23 UTC) builds the
  `nyx` binary, starts the bench fixture server (ephemeral,
  `NYX_FIXTURE_PORT` captured) and `nyx serve` on a free loopback
  port with a temp `NYX_DB`, then runs both live scripts:
  health → scrape (fixture marker) → map → extract (css title) →
  crawl start → poll completed → SSE events → dataset items →
  404 error mapping → webhook verify → async scrape → embedded
  spawn/scrape/stop. Python: 15 checks ok; TypeScript: 14 checks
  ok. Iteration record: [49640286473](https://github.com/20Youssef10/nyx/actions/runs/49640286473)
  exposed the grant-propagation bug above (fixed `67551a8`);
  [49642836246](https://github.com/20Youssef10/nyx/actions/runs/49642836246)
  exposed two TS launcher bugs (env default ignored `NYX_BINARY`;
  spawn ENOENT crashed via unhandled `error` event — fixed
  `cb44d4d` with regression test).
- [x] Honest gaps: REST `schedules`/`principals`/`recall` are
  spec'd (§3.5) but not yet routed by `nyx serve` (MCP/CLI only);
  SDK methods target the spec paths and surface the server's 404
  as `NyxApiError(not_found)` — recorded in both SDK READMEs, not
  hidden. Webhook *delivery* verification against a live payload
  is covered by unit vectors (delivery to a loopback HTTPS sink is
  not exercised live). Publishing remains gated on trademark
  clearance (unchanged).
- [ ] Batch 7 (Studio v0) — **not started**, per brief.

## Batch 7 status (15 Dec 2026)

- [x] Step 0 — REST gap closed (Batch 6 honest gap): recall factored
  from `nyx-mcp` into `nyx-jobs::recall_text` (MCP delegates; logic
  verbatim). Routes: `POST/GET/DELETE /v1/schedules` (scope `job`),
  `GET/POST /v1/principals` + `DELETE /v1/principals/{id}` revoke
  (scope `admin`; creation returns `CreatedPrincipal` with the
  one-time `api_key` — contract scan updated to allowlist `api_key`
  ONLY on `CreatedPrincipal` and assert its absence on `Principal`,
  `WebhookRegistration` and everywhere else), `GET /v1/recall`
  (scope `dataset`, `{data, next_cursor}` page shape). All in
  ApiDoc; artefacts regenerated. Route tests
  (`batch7_rest.rs`): schedule CRUD + cron validation 400, principal
  create → key works → list carries no key material → revoke → 401,
  recall hit over seeded corpus. api-spec §3.5 amended with the
  DELETE principal route.
- [x] Scheduled-job grant wiring (schema v6): schedules gain
  `created_by` (SQLite+PG migrations; `ScheduleRecord.created_by`),
  REST/MCP creation stamps the authenticated principal, and
  `JobService::tick` stamps it as the fired job's `submitted_by`
  (Batch 6 `grant_fetch` then derives `net:private` hosts from the
  creator — scheduled jobs previously submitted as synthetic
  `scheduler` and lost grants). Tick also now creates the dataset
  entity + stamps the job-row dataset (mirroring
  `JobService::submit`, job-id fallback matching the driver
  default); without it scheduled-crawl output had no dataset
  entity and was invisible to listing/resolution (found by the
  e2e, dispatch 49654125675).
- [x] Studio app (`ui/`, Vite + React 19 + TS, hand CSS, no UI kit):
  four locked screens — Jobs (table, detail with spec JSON, live
  events via EventSource with polling fallback, cancel), Datasets
  (list, paginated items with payload `<details>`, export
  jsonl/csv/parquet → poll → blob download), Schedules (op select,
  cron presets, optional dataset, advanced spec-JSON with client
  validation, list+delete), Monitors (create form with webhook
  select from API, expandable diffs). Header: token
  save/clear (localStorage `nyx_token`), OpenAPI link, `/healthz`
  status dot. A11y basics: labelled controls, real buttons, table
  scopes, `:focus-visible` outlines. Lockfile generated locally
  via `npm install` and committed (`npm ci` in CI); typecheck and
  production build verified locally.
- [x] Embedding: `rust-embed = "=8.14.0"` (re-verified crates.io
  15 Dec 2026: MIT, rust 1.80; Batch 0 probe verdict stands) with a
  manual responder (no axum-ex) for cache control — hashed
  `/ui/assets/*` immutable (`max-age=31536000`), index `no-cache`,
  explicit content types, SPA fallback for extensionless paths.
  Committed placeholder `ui/dist/index.html` ("Studio is built by
  ui.yml") + `.gitignore` exception so cargo always compiles;
  real builds overwrite `dist/` in CI before cargo.
- [x] CI (`ui.yml`): push/PR path-filtered job — `npm ci`, typecheck
  via build, cargo build (embeds fresh dist), serve smoke (`/ui/`
  built-asset refs, JS content-type, `/healthz`) — green
  [49653629793](https://github.com/20Youssef10/nyx/actions/runs/49653629793)
  (the `ui` build + serve-smoke job).
  ui-e2e job (dispatch + weekly Mon 06:31 UTC): Playwright Chromium
  vs live serve + fixture site.
- [x] U11 scripted smoke (developer rehearsal, **supporting
  evidence only — the U11 exit criterion remains UNMET pending a
  real non-developer run**, owner decision D4):
  [49655974492](https://github.com/20Youssef10/nyx/actions/runs/49655974492)
  (the `ui-e2e` job of a separate Studio run) **success** — Studio → Schedules → create every-minute crawl of
  the fixture corpus (creator-stamped, grant-propagated) → job
  completes → Datasets → Export CSV → download contains the
  fixture origin rows. First attempt ([49654125675](https://github.com/20Youssef10/nyx/actions/runs/49654125675))
  failed on the missing dataset entity (fixed above); the CSV
  assertion checks the fixture origin because plain-crawl export
  rows carry url+snapshot (payload is extraction-only by design).
- [x] Batch 8 (CLI finish) — done 15 Dec 2026; see §Batch 8 status below.

## Batch 8 status (15 Dec 2026)

- [x] Audit first: Batch 3 dataset/monitor/webhook arms verified
  real (lib + main) and kept; `job get`/`session create` were the
  Phase 0 print-request stubs; schedule/auth/store/export/plugin/
  bench/studio/worker/recall were missing. The `--profile`
  operator-instance flag (sequence-table row) is not itemised in
  the WS8 scope list or this brief and remains unwired — `config
  profile` reporting exists as before; recorded here rather than
  silently dropped.
- [x] Jobs: `job ls|get|cancel|logs` real over JobService +
  `list_job_events` (seq/kind/payload), `--json` everywhere,
  missing job → target error (exit 3).
- [x] Schedules: `ls|add|rm`; add via flags
  (`--op/--cron/--dataset/--spec-json|--spec-file`, cron validated
  via shared `nyx_jobs::cron_next_after`) or a TTY-only wizard
  (numbered op menu, cron presets/custom, dataset + spec prompts;
  EOF → usage exit 2; non-TTY without flags → usage). Creator
  stamped (Batch 7 v6) so scheduled execution derives grants.
- [x] Datasets/monitors/webhooks: Batch 3 arms verified and kept
  (items JSONL to stdout, export writes via job+artefact,
  reprocess inline to terminal; webhook add validates HTTPS +
  secret length, `--secret-env` preferred, ls never renders
  secrets, rm revokes). Monitor `check` is **not** in api-spec
  §5, so no check arm was added.
- [x] Auth: `auth key create|list|revoke` — create prints the
  `nyx_<key>` once to stdout with a once-only stderr warning
  (`--scopes` csv, `--budget-pages/--budget-requests`), list shows
  principals only (no keys/hashes by construction), revoke by id
  or name.
- [x] Store: `gc [--dry-run]` (local backend: blob-shaped files not
  referenced by snapshots rows → `blobs/.trash/<ts>/`, trash older
  than 7 days deleted; S3 backend → configuration_required) and
  `purge --url-set` (store-side transactional delete of
  pages/dataset_items/frontier per URL, unreferenced snapshot rows
  deleted, their blobs trashed). New store trait surface:
  `purge_urls`, `list_snapshot_relpaths` (SQLite+PG+AnyStore).
- [x] Export: `export --everything <dir>` — manifest.json
  (created_at, datasets+counts, jobs/audit/snapshot counts,
  missing blobs), `datasets/<name>.jsonl`, `jobs.jsonl`,
  `audit.jsonl`, `snapshots/<hex>.bin` blob copies; refuses a
  non-empty target without `--force`.
- [x] Plugin: v1 registry in `nyx-cli` (auto/css/xpath/jsonld
  builtins; `llm:<provider>` slots honestly
  configuration_required). enable/disable persist
  `plugin.<id>.enabled` config toggles (config key allowlist
  extended minimally) and ARE consulted by `extract` strategy
  selection (explicit disabled strategy → exit 3 with pointer;
  llm:* → configuration_required exit 3). No fake runtime.
- [x] Session: `create|run` print §8 `configuration_required`
  JSON (exit 3, Phase 3 wording); `watch` keeps its v1.1 note the
  same way. Worker: honest `configuration_required` stub
  (plan scope-out: cluster personality is Phase 4; use `serve`).
- [x] Bench: `bench run [args...]` locates `nyx-bench`
  (`NYX_BENCH` → current-exe sibling → PATH), execs with inherited
  stdio + exit-code passthrough; absent → configuration_required
  exit 3. No cli→bench-harness library edge.
- [x] Studio: `studio [--no-open] [--port]` spawns this binary's
  `serve` on a free loopback port with the configured DB, waits
  for `/healthz`, prints the URL, opens the browser via
  xdg-open/open/start (failure = warning, exit stays 0), waits on
  the child (terminal Ctrl-C reaches the process group).
- [x] Recall CLI arm added (`nyx recall <query> [--dataset]`, via
  the Batch 7 factored `recall_text` with a dataset filter).
  Exit-code table documented in top-level `--help`
  (`long_about`): 0/2/3/4/5/6 with target+configuration errors
  mapped to 3 via the shared `platform_exit`.
- [x] Tests (`nyx-cli` lib+main suites, temp stores + loopback
  fixture): job ls/get/cancel/logs on a JobService-completed crawl
  (page events asserted); schedule add→ls→real tick fires→job
  completes under creator grant→dataset items→rm; dataset export
  file rows + reprocess v1 items; monitor add→ls→empty diffs;
  webhook https-ok/http-rejected/ls/rm; auth
  create→authenticate→revoke→401; gc dry-run vs real trash +
  7-day sweep; purge row+blob counts; export-everything manifest/
  files + non-empty refusal; plugin config round-trip; clap parse
  shapes for the new arms. Wizard path untested interactively
  (documented; flags path covered). One test-environment lesson:
  the synchronous CLI crawl personality leaves its carrier job row
  `queued` by design (Phase 1), so completion assertions drive
  JobService submit+execute instead.
- [x] Evidence: Rust full green
  [49664616067](https://github.com/20Youssef10/nyx/actions/runs/49664616067)
  (lint incl. dep-direction, MSRV 1.94, ubuntu tests, gen clean) at
  the final code head; intermediate fix commits recorded in git
  log. Push count for the batch: 6 total (one implementation
  commit + four small fix commits + this docs commit).
- [x] Batch 9 (Verification & exit evidence) — **evidence collected
  15 Dec 2026; Phase 2 exit NOT declared here** (user arbitrates
  after QA/security review). Full results:
  `docs/phase2/agent-loop-results.md`.
  - Agent-loop pack (`crates/nyx-mcp/tests/agent_loop.rs`, 10
    hermetic scenarios, budget-stop hard gate): **10/10**, 6,746
    token-bytes total — run 49675451579.
  - MCP-vs-CLI experiment (`nyx-bench agent-experiment`, composite
    frozen in code before running): **MCP 100.00 vs CLI 38.49**;
    recorded verdict “MCP advantage ≥20% measured” (D9). One CLI
    task failed on a diagnosed product gap (embedded crawl never
    creates the dataset entity, so CLI `dataset export` cannot
    resolve it) — recorded as a finding, deliberately not fixed
    under the measurement-only rule. Run 49676310731.
    **Correction (16 Dec 2026):** the export gap was subsequently
    fixed as a bug (`59af889`: `run_crawl` ensures the dataset
    entity via new `StateStore::ensure_dataset`; regression test
    `direct_crawl_creates_dataset_entity_then_exports`) and the
    experiment rerun unchanged — run 49682422506: **CLI 55.09**,
    verdict recomputed and **unchanged** (“MCP advantage ≥20%
    measured”, cli/mcp 0.551). Original 38.49 measurement preserved
    in `docs/phase2/agent-loop-results.md` §2 addendum.
  - Cross-surface test (`crates/nyx-cli/tests/cross_surface.rs`):
    CLI subprocess / REST oneshot / MCP duplex — identical URL
    sets, per-URL snapshot SHA-256, terminal stats; REST+MCP audit
    attribution asserted. Run 49675451579. SDK leg since added
    in-test (hardening, below); Studio leg doc-linked (Batch 6 run
    49644582934; Batch 7 ui build+serve-smoke 49653629793, ui-e2e
    49655974492).
  - U11: single dispatch run 49676318499 green (scripted smoke,
    supporting evidence only); criterion **UNMET** pending a real
    non-developer run (D4).
  - `--profile` residual **implemented** (global flag +
    `NYX_PROFILE`, `~/.nyx/profiles/<name>.toml`, db default
    `~/.nyx/profiles/<name>/nyx.db`, tests green).
  - `Cargo.lock` restored from the CI artefact (run 49675451579)
    after the Batch 9 bench dependency changes.
  - Push count for the batch (logical steps): pack 2, experiment 4,
    cross-surface/profile 3, docs+lock 1 — no step exceeded 6.
  - **Hardening batch (16 Dec 2026, per `reviews/security-phase2-closeout.md`
    §10 + `reviews/qa-phase2-closeout.md`):** (1) implicit-owner gate
    (loopback bind+peer+Host, no forwarded headers; F2-01);
    (2) corpus scoping for recall/dataset-items/MCP snapshot
    resources/artefact downloads by `jobs.submitted_by` (owner
    bypass; sync-scrape snapshots remain owner-visible only —
    recorded residual); (3) atomic budget reservation at submit,
    completion reconcile, claim-time revoked/over-budget recheck in
    worker + scheduler tick (revoked jobs fail with recorded authz
    error, no execution or grant derivation); (4) audit completeness
    (`authn.success`, `authz.scope_deny` REST+MCP, elicitation
    deny-reason outcomes, gate expiry + single-use consumption,
    target-named summaries) and CLI render-audit fail-closed on
    explicit `NYX_RENDER_AUDIT_FILE` (default degraded path retains
    the bounded ring with wired dropped counter); (5) webhook
    delivery peer verification + https re-assert + all-address
    pinning, SQLite DB files 0600; (6) export escape-decoded secret
    scan + per-export random temp dir with `O_EXCL` (quarantine
    still atomic); (7) four-way cross-surface hash leg (Python SDK
    in-test; Studio via e2e — criterion 3 wording narrowed above);
    (8) recall distractor ranking; (9) profile exit-code assertion;
    (10) Batch 7 run-id disambiguation. Evidence: Rust green
    49698428708 (items 1–3) and 49704055192 (items 1–10 at final
    code head); store-contract + security dispatches cited in
    `docs/phase2/agent-loop-results.md` §6.

## Phase 2 exit declaration — 16 December 2026

Phase 2 is declared exited on 16 December 2026, on the evidence
recorded in this file and `docs/phase2/agent-loop-results.md`,
with the criterion wordings below exactly as arbitrated:

1. **U11 (non-developer, <10 min, zero terminal): UNMET pending a
   real non-developer run** — the scripted substitute is met
   (Studio form → scheduled crawl → CSV export; green scripted
   smoke runs 49655974492 / 49676318499, supporting evidence
   only); the real-user U11 remains outstanding per owner
   decision D4.
2. **MCP agent-loop pack: Met** — 10/10 scenarios (100%),
   budget-stop hard gate mechanically asserted, 7,245
   token-bytes total after the corpus-scoping reseed (original
   Batch 9 scoring of 6,746 bytes preserved in
   `agent-loop-results.md` §1; hardening rescore in §6). Runs
   49675451579 (Batch 9), 49704055192 (hardening).
3. **Cross-surface identity: Met with Studio-leg residual** —
   CLI/REST/MCP/SDK are hash-identical in one CI test (identical
   dataset URL sets, per-URL snapshot SHA-256, terminal stats;
   run 49704055192); Studio via e2e evidence (run 49655974492
   `ui-e2e` job), not in-test content-hash equality.

Security sign-off: **YES** (`docs/phase2/reviews/security-phase2-delta.md`
§7 final statement; the accepted residual list there is part of
this declaration by reference — budget-estimate integrity
follow-up; audit-append failures swallowed at most sites; stdio
startup authn unaudited; cross-process audit rotation race;
implicit-owner edges (non-UTF8 `Authorization` closed in the
closing micro-batch; peer-`None` in-process embedding
trusted-local by documented construction); corpus boundaries
(sync-scrape snapshots owner-visible only, dataset entity
metadata readable by `dataset`-scoped principals); DB
`-wal`/`-shm` permission window until reconnect; plaintext
webhook secrets at rest (documented tradeoff); operator-configured
PG/S3 TLS; export whole-file memory read; Studio CSP
`unsafe-inline` bootstrap residual).

QA sign-off: `docs/phase2/reviews/qa-phase2-closeout.md` as
updated by `docs/phase2/reviews/qa-phase2-delta.md` (final QA
position: criterion 1 UNMET, criterion 2 MET, criterion 3
MET-WITH-STUDIO-LEG-RESIDUAL; evidence package accurate).

This exit does **not** flip anything public-facing beyond
current visibility (the repository is already public per the
owner). Professional trademark clearance for the publication
names (`nyx-py`, `@nyx-js/sdk`, `nyx-*` crates, `shinzero/nyx`
Docker) remains outstanding as a pre-publication gate and is
not discharged by this declaration.

Closing micro-batch (last two Low security residuals from the
delta review): consumed gate-state pruning (`421b2b8`, bounded by
the live 300s window) and non-UTF8 Authorization rejection
(`1e1af9d`, explicit 401, never implicit-owner fallthrough);
final Rust run 49718430956 (success, at `2afb741` after two
test-only fixes: consumed-state guard scoping `70855a7`, obs-text
header bytes `2afb741`).
