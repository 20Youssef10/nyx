# Nyx — Data Model & Storage Specification

> Entities, relationships, storage schemas, and content addressing. Terminology here is
> normative for the API (`api-spec.md`) and implementation. Storage engines: SQLite
> (default) and Postgres (server/cluster mode) behind one trait; blobs on local disk or
> S3-compatible object stores. Decision rationale: ADR-0005.

---

## 1. Entity-relationship overview

```mermaid
erDiagram
    PRINCIPAL ||--o{ API_KEY : holds
    PRINCIPAL ||--o{ JOB : submits
    PRINCIPAL ||--o{ SESSION : owns
    PRINCIPAL ||--o{ BUDGET : constrained_by
    PRINCIPAL ||--o{ AUDIT_EVENT : generates

    JOB ||--o{ RUN : has
    JOB ||--o{ PAGE : processes
    JOB }o--|| DATASET : writes_to
    JOB }o--|| SCHEDULE : spawned_by

    PAGE ||--|| SNAPSHOT : captures
    SNAPSHOT ||--o{ ARTIFACT : stores
    PAGE ||--o{ EXTRACTION : yields

    DATASET ||--o{ DATASET_ITEM : contains
    MONITOR ||--o{ DIFF_EVENT : emits
    SESSION }o--|| PROFILE : uses
    PLUGIN_INSTANCE }o--|| PLUGIN : instance_of
```

## 2. Core entities

### 2.1 Principal (identity — humans *and* agents)

| Field | Type | Notes |
|---|---|---|
| `id` | ULID (`prn_…`) | |
| `kind` | enum | `owner` (local CLI/Studio), `human`, `agent`, `plugin`, `service` |
| `name` | text | unique, e.g. `research-agent-3` |
| `scopes` | set | base: `scrape`, `crawl`, `extract`, `session`, `job`, `dataset`, `monitor`; grants: `net:private`, `robots:override`, `credential:use`, `profile:mount`, `session:evaluate`, `session:cdp`, `dataset:export`, `webhook:register`, `plugin:install`, `llm:egress`, `stealth:enable`, `env:use`; `admin` |
| `budgets` | list | typed caps (below) |
| `created_at` / `revoked_at` | ts | soft revoke |

Budgets (enforced per calendar day unless `window` set): `pages_per_day`, `bytes_per_day`,
`concurrent_sessions`, `concurrent_jobs`, `llm_calls_per_day` (when LLM configured), plus per-session caps (`session_minutes`, set at session creation / in session scripts). Local
owner principal has unlimited budget by default — budgets exist to *protect* the owner from
runaway agents, which is the point of the wedge.

### 2.2 Job / Run / Page / Snapshot

- **Job** (`job_…`): `op` (crawl|scrape.batch|extract.batch|export|dataset.reprocess), `spec` (JSON of op
  input), `state` (queued|running|paused|completed|failed|canceled), `submitted_by`
  (principal), `idempotency_key`, `stats` (pages, bytes, errors, retries, duration),
  `created_at/started_at/finished_at`, `run_id` (current Run: attempt #, lease owner/heartbeat/expiry in **all** backends, fencing token).
  cluster mode).
- **Run** (`run_…`): one attempt at a job — `attempt`, `lease_owner`, `lease_until`, `heartbeat_at`, `started_at`, `finished_at`, `error`, `fencing_token` (a stale worker holding an old token cannot commit results).
- **Page** (`pg_…`): belongs to job; unique on `(job_id, canonical_url)` so crash-replay cannot double-enqueue or double-charge; `url`, `canonical_url`, `depth`, `status_code`,
  `snapshot_id`, `fetched_at`, `duration_ms`, `render` (bool), `error` (code), `dedup`
  (new|canonical-dup|content-dup), `simhash`. A `dataset.reprocess` job's spec names the source dataset + schema/recipe, `pipeline_version` and strategy; its stats carry coverage (`snapshots_present`, `snapshots_missing`) and the resulting `dataset_version` (§2.3). The page row is the *event*; content lives in
  the snapshot.
- **Snapshot** (content-addressed): `sha256` of raw bytes + `content_type` + `charset` +
  `final_url` + `etag`/`last_modified` + `fetched_at` + `tls` (SNI, ALPN) + `har_id?`.
  Blob storage key = `sha256`; two identical fetches of the same bytes = one snapshot. The
  snapshot is what conditional GETs validate, what monitors diff, what cache control
  addresses.
- **Artifact** (`art_…`): rendered/derived blobs with content addressing: `markdown`,
  `screenshot` (PNG/JPEG), `pdf`, `har`, `links.json`, `extract.json`. Artifacts reference
  (snapshot_id, pipeline_version, options_hash) — deterministic pipeline → identical
  artifact hash (NFR-8).

### 2.3 Dataset / DatasetItem

- **Dataset** (`ds_…`): named append-log owned by a principal (ACL-enforced on every read/export), with schema hints; `stats` (items, first/last
  seq, bytes); `retention` policy — enum `keep` (local default) or `days:<n>` (server-mode template default `days:90`); never silently infinite in server mode.
- **DatasetItem**: monotonic `seq`, `job_id`, `page` ref, `dedup_key` (url or
  url+content-hash), `payload` (the extraction/row), `first_seen_at`/`last_seen_at`,
  `change_count`. Incremental re-crawls update `last_seen` and bump `change_count` when
  content differs; exports support `?since=` for incremental sync.
- **DatasetVersion** (FR-46, Phase 2): reprocessing publishes a new **immutable** version of a dataset — `(dataset_id, version_seq, job_id, recipe_hash, pipeline_version, options_hash, created_at, coverage{snapshots_present, snapshots_missing})`. Items in a version reference their source snapshot and source `seq`; prior versions stay addressable and untouched (determinism: `extraction-spec.md` §5.1). The recall index (FR-47) is a derived, rebuildable BM25/FTS index over snapshots/items, ACL-scoped per principal — never a source of truth and never a web index.

### 2.4 Extraction

`Extraction` record per page (or item): `schema_id`, `data` (validated JSON),
`provenance` (strategy id, selector/query, node path(s), confidence), `validation`
(ok|coerced|failed), `strategy_chain` (ladder steps attempted), `llm_usage` (when LLM
strategy used: prompt/response tokens, model, cost_not_recorded — Nyx never computes money,
only tokens).

### 2.5 Session / Profile

- **Session** (`ses_…`): `principal`, `profile?`, `browser` (runtime id), `cdp_target`
  (context id), `started_at`, `last_active`, `ttl_idle`, `actions_count`, `budget_usage`,
  `state` (active|paused|crashed|failed|closed), `recording` (HAR + action log refs).
- **Profile** (`prof_…`): encrypted blob of cookies/localStorage/IndexedDB/credentials +
  metadata (label, per-principal ACL). Key sealing: passphrase-derived key in v1 (OS-keychain backend in v2); see `../05-engineering/security-and-compliance.md` §5.
- **ActionLog**: ordered `(session, seq, action, args_hash, result_ref, at)` — the
  audit-grade record that powers re-run/replay and Studio recording.

### 2.6 Schedule / Monitor / Webhook / Audit

- **Schedule** (`sch_…`): `op`, `spec`, `cron` (5-field) or `interval`, `enabled`,
  `next_fire`, `last_job_id`, `dataset`.
- **Monitor** (`mon_…`): `targets` (URL list or dataset ref), `frequency` (interval or
  schedule), `threshold` (simhash hamming distance; a change fires only when distance **> threshold**, default 3), `source` (`url` | `rss` | `atom`), `mode` (html|markdown|
  extraction), `diff_storage`.
- **DiffEvent** (`dif_…`): `monitor`, `url`, `snapshot_before/after`, `simhash_distance`,
  `diff` (structured: added/removed blocks, field-level for extractions), `webhook_delivery`.
- **Webhook** (reg): `events[]`, `url` (https or file:// or command:// locally), `secret`,
  `state` (active|dead-lettered).
- **AuditEvent** (`aud_…`): append-only: principal, op, resource ids, policy decisions
  (robots_disallow override, stealth usage, private-host allow), timestamps. Never contains
  page content; ids only. Retention configurable; exportable CSV/JSONL.

### 2.7 Plugin

**Plugin** (registry entry, content-hashed): `id`, `version`, `hash` (sha256 of component),
`capabilities` (`fetch` host-scoped, `storage.append` dataset-append only — **never ambient filesystem/process**, `clock`, `random`, extract/session hooks; conditional `secrets.<alias>` grants subject to `security-and-compliance.md` §4), `licence` (SPDX expression — required for indexed plugins; Apache-2.0 covers Nyx code, not third-party plugins or scraped content), `author`,
`entry_points`, `signature` (if published with one). **PluginInstance** (runtime): lease
on a job/pipeline stage with resource caps (fuel, memory, wall-clock).

## 3. Storage schemas (SQLite shown; Postgres equivalents via same trait)

```sql
-- illustrative DDL; migrations own the truth at implementation time
CREATE TABLE principals (
  id TEXT PRIMARY KEY, kind TEXT NOT NULL, name TEXT UNIQUE NOT NULL,
  scopes TEXT NOT NULL,           -- JSON array
  created_at TEXT NOT NULL, revoked_at TEXT
);
CREATE TABLE budgets (
  principal_id TEXT NOT NULL, kind TEXT NOT NULL,      -- pages_per_day | bytes_per_day | ...
  limit_v INTEGER NOT NULL, window TEXT,                -- 'day' default
  used_v INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (principal_id, kind)
);
CREATE TABLE jobs (
  id TEXT PRIMARY KEY, op TEXT NOT NULL, spec TEXT NOT NULL,
  state TEXT NOT NULL, submitted_by TEXT NOT NULL REFERENCES principals(id),
  idempotency_key TEXT, dataset_id TEXT, stats TEXT, error TEXT,
  created_at TEXT NOT NULL, started_at TEXT, finished_at TEXT,
  lease_owner TEXT, lease_until TEXT, heartbeat_at TEXT, fencing_token INTEGER NOT NULL DEFAULT 0, run_id TEXT  -- leases in ALL backends, not PG-only
);
CREATE UNIQUE INDEX jobs_idem ON jobs(idempotency_key) WHERE idempotency_key IS NOT NULL;

CREATE TABLE snapshots (
  sha256 TEXT PRIMARY KEY, final_url TEXT NOT NULL, content_type TEXT,
  etag TEXT, last_modified TEXT, fetched_at TEXT NOT NULL, bytes INTEGER,
  storage_key TEXT NOT NULL,         -- blob path / object url
  visibility TEXT NOT NULL DEFAULT 'public',  -- public | principal:<id> | profile:<id>
  last_accessed_at TEXT
);
CREATE TABLE pages (
  id TEXT PRIMARY KEY, job_id TEXT NOT NULL REFERENCES jobs(id),
  url TEXT NOT NULL, canonical_url TEXT, depth INTEGER,
  status INTEGER, snapshot_sha TEXT REFERENCES snapshots(sha256),
  render INTEGER, duration_ms INTEGER, error TEXT, dedup TEXT,
  simhash BLOB, fetched_at TEXT NOT NULL
);
CREATE INDEX pages_job ON pages(job_id);
CREATE UNIQUE INDEX pages_job_url ON pages(job_id, canonical_url);  -- replay/idempotency guard
CREATE TABLE artifacts (
  id TEXT PRIMARY KEY, kind TEXT NOT NULL, snapshot_sha TEXT NOT NULL,
  options_hash TEXT NOT NULL, recipe_hash TEXT NOT NULL DEFAULT '', pipeline_version TEXT NOT NULL, plugin_hashes TEXT,
  storage_key TEXT NOT NULL, created_at TEXT NOT NULL
);
CREATE UNIQUE INDEX artifacts_dedupe ON artifacts(kind, snapshot_sha, options_hash, recipe_hash, pipeline_version);

CREATE TABLE datasets (id TEXT PRIMARY KEY, name TEXT UNIQUE NOT NULL, owner_principal_id TEXT NOT NULL REFERENCES principals(id), stats TEXT, retention TEXT);
CREATE TABLE dataset_items (
  ds_id TEXT NOT NULL REFERENCES datasets(id),
  seq INTEGER NOT NULL, dedup_key TEXT, payload TEXT NOT NULL,
  page_id TEXT REFERENCES pages(id), snapshot_sha TEXT REFERENCES snapshots(sha256),
  first_seen_at TEXT NOT NULL, last_seen_at TEXT, change_count INTEGER DEFAULT 0,
  PRIMARY KEY (ds_id, seq)
);
CREATE UNIQUE INDEX ds_items_dedupe ON dataset_items(ds_id, dedup_key);

-- sessions, profiles, action_log, schedules, monitors, diff_events,
-- webhooks, audit_events, plugins, runs, job_events, pins: analogous shape (see migration set).
-- job_events(job_id, seq, type, payload, created_at): durable ordered event log behind SSE
-- replay and MCP progress. pins(snapshot_sha, principal_id, reason, created_at): GC references.
```

Why this shape:

- **Snapshot/artifact separation** keeps the DB small (indexes + refs) while blobs land in
  cheap storage; the unique index on `(kind, snapshot, options, recipe, pipeline)` is the mechanical
  guarantee that re-running a pipeline never duplicates work (idempotent transforms).
- **Cursor pagination** is trivial: `(ds_id, seq)` and job pages by `(job_id, fetched_at)`.
- **Cluster mode** swaps these tables to Postgres with advisory-lease columns added
  (`lease_owner`, `lease_until`) on jobs — the only cluster-specific schema delta.

## 4. Content addressing & cache behavior

1. Every fetched response → `sha256(bytes)` snapshot; HTTP cache keys are
   `(visibility, canonical_url, vary_headers)` → snapshot ref + `etag`/`last_modified`. Anonymous fetches are `public`; any fetch carrying cookies, a profile, or an `Authorization` header is namespaced to that principal/profile and never served across principals. `Set-Cookie` responses are not reusable across principals.
2. `cache: "use"` serves artifact from content-addressed store without network;
   `"revalidate"` does conditional GET (304 → same snapshot id, response flags
   `cache_hit: revalidated`); `"fresh"` always refetches.
3. Monitors diff snapshots; crawl dedup uses `simhash` (64-bit) stored per page: hamming
   distance ≤ 3 treats as content-duplicate for crawl dedup (configurable), while monitors fire only when distance **> threshold** (default 3) — the same number, two explicitly different comparisons; distance tracked across re-
   crawls for `change_count`.
4. Blob GC: blobs are retained while referenced by (a) active jobs, (b) datasets within
   retention, (c) monitors' last N snapshots (default 2), (d) pin markers. Everything else
   enter a two-phase sweep: marked, held in a trash window (default 7 days, configurable), then deleted (`nyx store gc --dry-run` first-class). Blob writes go tempfile→fsync→rename/object-put **before** the referencing DB commit, so GC can never delete a blob whose row commits late.


5. **Canonicalisation & robots mechanics** (owned by `nyx-crawl`/`nyx-fetch`; markdown link-cleanup in `extraction-spec.md` reuses the same tracking-parameter list): scheme/host lower-cased, default ports and fragments dropped, tracking parameters (`utm_*`, `fbclid`, `gclid`, …) removed for dedup keys (original URL preserved on the Page row). SimHash is computed over normalised extracted text, never raw HTML. robots.txt is fetched once per host per job, cached 6h (configurable), honoured unless the `robots:override` grant with reason is present; a robots `Crawl-delay` raises the per-host delay floor.

## 5. Retention, privacy, and export (no lock-in)

- Defaults: job Page rows + logs retained 30 days (expiry **tombstones** the row; snapshots still referenced by datasets persist via `snapshot_sha`),
  audit events 90 days, webhook dead-letter records 7 days; dataset retention is the §2.3 enum (server-mode template `days:90`); all configurable in `nyx.toml [retention]`.
- PII posture: configurable redaction (emails/phones/IDs regex + NER-less heuristics) at
  extraction time — documented in `security-and-compliance.md` §6; profile/credential blobs
  encrypted at rest; the DB file itself is not treated as secret storage.
- Export paths for *everything*: datasets (JSONL/CSV/Parquet), snapshots (raw HTTP
  responses), artifacts (markdown/screenshots), jobs (full run logs), schema migrations
  (SQL dumps) — "deleting Nyx never orphans your data" is a design contract, and
  `nyx export --everything` exists as a single command (vision non-goal 5).


## 6. Consistency & concurrency model

- SQLite: WAL, `busy_timeout=5000`; many readers plus one writer at a time across processes (**no process file-lock** — the DB engine arbitrates); each process serialises its own writes (single connection or writer actor) and retries `SQLITE_BUSY` with backoff before failing retryable (`storage_busy`). CLI short paths may open a second
  connection under the same rules. When `nyx serve` runs it is the preferred executor and the only scheduler (scheduler lease); embedded personalities claim queued jobs atomically while alive. Validated by Spike S1 (Phase 1).
- Postgres: transactional job state transitions; `SELECT … FOR UPDATE SKIP LOCKED` claims batches in cluster mode (lease columns + fencing tokens exist in **all** backends; SQLite claims via guarded `UPDATE … WHERE state='queued'`); idempotent page keys `(job_id, canonical_url)` make replay safe.
- Ordering guarantees: dataset `seq` monotonic per dataset; page events ordered by commit
  time; SSE streams replay from durable `job_events` in per-job `seq` order; webhook at-least-once with event ids.
