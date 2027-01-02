# Nyx — Phase 4 architecture (cluster, PDF, CDP attach compatibility, admin/operations)

> **Status:** design brief for Phase 4 implementation batches; this document
> is the Batch 1 (cluster design gate) artefact. Companion:
> [`PHASE4.md`](PHASE4.md) (execution plan: batches P4R dispositions, gates —
> written by the parallel planning track; this document designs to its
> gates and does not duplicate the plan). **Authority:** repo `AGENTS.md`
> (locked decisions and traps) > `docs/planning/03-specs/product-spec.md`
> §8 (v1/v2 scope ledger; v1.0 = Phase 3 exit, declared 31 December 2026
> in `docs/phase3/PHASE3.md`) >
> `docs/planning/05-engineering/testing-and-benchmarks.md` §6 (quality
> gates) > the specs cited inline. Roadmap Phase 4:
> `docs/planning/06-delivery/roadmap.md` lines 99–112 (goal, bullets,
> exit criteria: "3-worker cluster crawl on 1M-page fixture corpus,
> linear-ish scaling, zero double-processing (lease/idempotency proofs);
> ops runbook exercised end-to-end (backup, restore, upgrade, rollback)").
>
> **Batch gates this design satisfies** (parallel plan): Phase 4 Batch 0 =
> quick fixes (answer-by-URL corpus fix, §1 — touchpoints only, no other
> quick-fix scope); Batch 1 = this cluster design gate, before any cluster
> code; Batch 2 = cluster implementation (§2); Batch 3 = PDF (§3);
> Batch 4 = CDP-compat spike → subset (§4); Batch 5 = admin/observability
> (§5); Batch 6 = ops runbook exercised end-to-end (§6, §7).
>
> **Verification note (31 December 2026):** every external fact not
> already pinned in-tree is marked `verify at implementation: <source>`
> and must be re-checked against the primary source (crates.io,
> docs.rs, registries, vendor docs) and date-stamped at implementation
> time. Nothing unverified is asserted as fact anywhere in this brief.
> No builds or tests were run to produce this document (maintainer-machine
> rule, `AGENTS.md`); implementation batches verify on GitHub Actions.
> In-tree claims cite the file that proves them.

---

## 0. Scope ledger and locked constraints

### 0.1 Which §8 FRs Phase 4 builds (and which it explicitly does not)

`product-spec.md` §8 places FR-8, FR-9, FR-14, FR-20, FR-26 (full),
FR-27 and FR-35 in v2.0/v2.x (Phases 4–5); the roadmap Phase 4 bullets
name only the Phase 4 slice. The disposition below is normative for
Phase 4 arbitration; anything marked "no-build" needs a §8 amendment
or a chief arbitration recorded in `PHASE4.md` before implementation.

| FR | Disposition | Where |
|---|---|---|
| FR-14 cluster crawl | **Build** (design gate first — currently undesigned) | §2, Batches 1–2 |
| FR-8 PDF parsing | **Build** (born-digital text; OCR out) | §3, Batch 3 |
| FR-9 CDP attach compatibility | **Build as spike-gated subset** (no "drop-in" language without per-class proof) | §4, Batch 4 |
| FR-34 observability slice (`/metrics` polish, structured logs) | **Build slice** (dashboards, cluster metrics; OTel traces not built) | §5, Batch 5 |
| FR-33 slice (principals UI, audit export, retention) | **Build slice** (operator admin; not orgs) | §5, Batch 5 |
| FR-41 slice (`nyx studio` multi-instance profiles) | **Build slice** (profile bundle semantics) | §5.5, Batch 5 |
| NFR-9 slice (platform signing from Phase 4) | **Pipeline hooks + honest status** (certificates are an owner/key-custody decision; unsigned-but-checksummed wording stands until a mechanism exists — security §7) | §7.1, Batch 6 |
| FR-20 recipe sharing (public export/import) | **No-build in Phase 4.** The Phase 3 F-1 gate stands: internal serialised recipes + file export exist; no public import surface without a §8 amendment. Sharing semantics belong to the Phase 5 operated index if ever adopted | §0.2 |
| FR-26 full (OS keychain) | **No-build.** Passphrase-sealed vault v0 (Phase 3) remains the only vault; worker credentials are env-held API keys (§2.5) | §0.2 |
| FR-27 session fleets / team quota APIs | **No-build.** Sessions stay serve-local in cluster v1 (§2.7); existing per-principal budgets are the quota surface | §2.7 |
| FR-35 orgs/multi-tenancy | **No-build.** Principals (§5) are the v1 identity model; the Batch 5 admin UI is operator tooling over principals, not tenancy | §5.1 |

### 0.2 Locked constraints carried into Phase 4 (do not relitigate)

- Single binary `nyx` with `serve` / `mcp` / `worker` personalities;
  local-first, no accounts/telemetry. Rust core only; SDKs shell to
  the binary, never DB-direct (`NYX_BINARY`/PATH discovery).
- **Only `nyx serve` fires schedules** (scheduler lease, Spike S1).
  §2.2 shows how that composes with multi-node: the scheduler role is
  a lease on the existing singleton row, held only by `serve`
  personalities; workers never tick.
- Atomic lease/fencing claims in **all** backends; **no** file-lock
  model, **no** `--no-lock` blob mode. §2.4 keeps those invariants and
  adds the heartbeat renewal the present code lacks.
- Browser layer engine-agnostic: `BrowserRuntime` trait, no CDP types
  above it (ADR-0004). The FR-9 attach endpoint (§4) is the one place
  a raw CDP wire exists — below the trait, inside a dedicated browser
  process, and labelled as such.
- Determinism = pure pipeline over the same snapshot + options (incl.
  `recipe_hash`, plugin hashes) + pipeline version + deterministic
  strategy (NFR-8). PDF determinism terms are pinned in §3.4. Render
  determinism is given snapshot bytes, not given URL.
- SSRF: fetch path resolve-once/pinned-IP/per-redirect; render path
  all Chromium traffic through the Nyx filtering proxy. R1 stands:
  UDP/WebRTC containment is **environment-incapable/unproven**
  (`network_isolated` stays false; TCP-only non-claim in
  `SECURITY.md`/`README.md`) — cluster workers change nothing here.
- Page content is always `source_trust: untrusted_web_content`; it
  never authorises tools, credentials, scopes, private hosts, or
  `evaluate`. Cluster workers treat fetched bytes identically.
- Identities never merge: owner / provisioned agent principals /
  server API-key principals; dangerous powers need grant scopes
  (security §10). §2.5 adds worker principals as a fourth, narrow
  kind — never merged with the other three.
- Optional MCP ops (`answer`, `search`) are always advertised and
  return `configuration_required` (503) until configured — never
  hidden. `search` provider adapters are Phase 5; unchanged.
- R12 screencast partial-pass wording stands verbatim wherever live
  view is mentioned (§5.4 does not re-claim it).
- R7 stands carried-measured (median 192.82 pps at `42da35a`, store
  91–94% of phased worker-ms, tx-dominated). Cluster design must not
  quote the superseded "~38% post-R3" figure as current, and Batch 2's
  scaling evidence (§2.10) re-measures on PG rather than assuming.
- R11 publication gate stands: names decided (`nyx-py` import `nyx`,
  `@nyx-js/sdk`, `nyx-*`, Docker `shinzero/nyx`; bare `nyx` taken);
  professional trademark clearance is an owner gate on all publishing.
  §7 designs the pipeline so publishing stays gated by construction.
- Dependency direction (`scripts/check-deps.py` ALLOWED map is
  operative): surfaces → `nyx-iface` → platform → engine → store,
  with the two documented exceptions. `nyx-iface` defaults stay
  serde/schemars only (utoipa opt-in for `nyx-server`; tokio never
  enters it). New edges are enumerated and justified in §8.2.
- No Phase 4 work reopens: file-lock/single-writer blob models;
  Redis as a required component (ADR-0005: Postgres frontier, Redis
  never required); a Playwright wire-protocol clone (FR-9 forbids);
  stealth in core (ADR-0008, Phase 5 sidecar).

### 0.3 Present-day inventory (verified in-tree, 31 December 2026)

The cluster design builds on machinery that mostly exists. What is
actually in the tree today, and the gaps Phase 4 must close:

| Area | Exists today (evidence) | Gap |
|---|---|---|
| Store trait | `StateStore` unified trait (`nyx-store/src/lib.rs:5244`): enqueue/claim/complete frontier, `complete_page` single-tx (frontier+pages+snapshot row+dataset append+link enqueue), job claim/complete/fail, scheduler lease, budgets (`try_reserve_usage`), audit. SQLite (`lib.rs`) and PG (`pg.rs`) implementations with identical fencing semantics (pg.rs module docs) | No heartbeat/renewal API; no host/priority columns; no worker registry; PG batch claim loops LIMIT 1 per row |
| Frontier | Table both backends: PK `(job_id,url)`, `depth`, `state queued|fetching|done|failed`, `attempts`, `lease_owner/lease_until/fencing_token`, `next_attempt_at`; indexes `idx_frontier_claim{,2,_order}`. `claim_frontier_batch` exists (SQLite: one tx looping guarded UPDATE…RETURNING; PG: `FOR UPDATE SKIP LOCKED` LIMIT 1 loop, `pg.rs:859`) | Claim order is depth/created/url; no per-host cap in SQL; no `max_pages` gate inside the claim tx; PG claim is N round-trips per batch |
| Job leases | `jobs.lease_owner/lease_until/heartbeat_at/fencing_token`, `claim_next_job` guarded UPDATE … RETURNING (SQLite `lib.rs:2714`, PG `pg.rs:950` with `FOR UPDATE SKIP LOCKED`). Strict expiry `lease_until < now` (S1). **No renewal:** "`heartbeat_at` is stamped at claim only… a job must finish within its TTL or fencing rejects its completion" (`lib.rs:2698–2703`) | A 1M-page job cannot finish within the 300 s default TTL (`WorkerConfig.lease_ttl_secs = 300`, `nyx-jobs/src/lib.rs:59`); heartbeat renewal is §2.4's core addition |
| Scheduler lease | Singleton `scheduler_lease` row; `acquire_scheduler_lease` (PG `pg.rs:1083`, token bumped per acquire incl. same-owner renew); `JobService::tick` (`nyx-jobs/src/lib.rs:1109`) fires due schedules once per instant with idempotency key `schedule:{id}:{instant}`, creator recheck + budget reservation at fire time. `serve` ticks every 1 s (`nyx-server/src/lib.rs:4277`) with monitors inline | Correct as-is for multi-node (§2.2); monitors/webhook cleanup ride the same tick and stay coordinator-only |
| Worker execution | `run_worker_once` (`nyx-jobs/src/lib.rs:512`) claims **one whole job** and executes it in-process: claim-time recheck of the submitting principal (revoked/over-budget → fail without executing, `claim_recheck` at `:773`), then `execute` → `nyx-crawl::run_crawl` with in-process task pool. `serve` spawns 4 such loops (`SERVE_WORKERS`, `nyx-server/src/lib.rs:4158`) | Whole-job ownership does not distribute one crawl across processes (§2.3 replaces the crawl execution unit; exclusive ops keep this shape). `nyx worker` is an honest stub: `Command::Worker` → `configuration_required` exit 3 (`nyx-cli/src/main.rs:2776`) |
| Crawl driver | `nyx-crawl/src/driver.rs`: shared in-process `Shared` (one `RobotsCache`, one politeness map, atomic counters, batch claim queue `workers*2`), quiescence = claim empty **and** fresh `frontier_counts` queued==0 && fetching==0, `process_claim` = politeness reserve → fetch → blob → extract → single-tx `complete_page` with folded links | `Shared` is process-local by construction: politeness, robots cache, `done_total`/`max_pages` gate and quiescence all assume one driver invocation. §2.3 extracts the per-page processor; §2.8 makes politeness domain-wide on PG |
| Robots/politeness | `RobotsCache` per process, 6 h TTL definitive / 5 min negative (`nyx-fetch/src/lib.rs:37–42`, `ROBOTS_TTL`); driver politeness map reserves per-host fetch-start slots in-process (`driver.rs:283`), `Crawl-delay` raises the floor | Per-worker caches multiply robots fetches (acceptable, §2.8); per-process delay floors violate FR-4 domain-wide in a cluster unless PG-backed (§2.8) |
| Budgets | Atomic `try_reserve_usage` (conditional upsert on `usage_daily`, both backends; `nyx-auth::try_reserve_budget` wraps it); server-side estimator `estimate_from_spec` (Batch 0/R2 lesson: never caller-declared `max_pages` alone); settle-to-actuals on complete/fail/cancel paths in `run_worker_once` | Atomicity already PG-safe (§2.8); the cluster work is exactly-once settlement by the job-completion winner, not new reservation machinery |
| Blobs | `BlobStore` trait (`nyx-store/src/blob.rs`): local FS (temp+rename publish, write-if-absent, per-process lock) and S3 (`object_store =0.14.2` pinned; head-check dedup put, `blob.rs:254`). Ordering: blob bytes before the referencing DB tx (orphan, never dangling). Backend selection env-driven (`config.rs`): `NYX_DATABASE_URL`, `NYX_BLOB_BACKEND`, `NYX_S3_*` | S3 put race on identical content is benign-by-construction (§2.6); local FS cross-process rename is **not** a supported cluster data plane (§2.6) |
| Schema/migrations | `schema_migrations` versioned (v7 sessions, v8 vault/profiles, v9 recipes, v10 llm usage — `lib.rs:1556`ff; PG mirror `pg.rs:642`). **Correction (Batch 1, 2 Jan 2027): current is v11 (`snapshot_origins`, Batch 0 landed after this inventory was written); the cluster bump is therefore v12** (`cluster-design.md` §0.2 C1). `init_schema()` auto-migrates on every `build_state` (`nyx-server/src/lib.rs:539`). No `store migrate` command (`StoreCommand` = `gc|purge` only, `nyx-cli/src/main.rs:697`) | No advisory lock in PG `init_schema_inner` (concurrent coordinator+worker startups race DDL — §2.11); no downgrade guard (DB newer than binary); no explicit migrate command |
| Metrics/logs | `/metrics` = 5 in-process counters (`nyx_jobs_submitted_total`, `nyx_jobs_completed_total`, `nyx_jobs_failed_total`, `nyx_pages_fetched_total`, `nyx_requests_total`, `nyx-server/src/lib.rs:393–445`) + `nyx_audit_dropped_total` appended in the handler (`:2733`, sourced from `PrincipalService::audit_failure_count`). Logs are `eprintln!` text throughout; no tracing/OTel dependency in the workspace | FR-34's "OTel-compatible structured logs" is aspirational today: §5.4 inventories honestly and adds cluster gauges sourced from PG (workers have no HTTP listener in v1) |
| Sessions hosting | `nyx-session` service owns live drivers **in-process** ("no cross-process attach except through `serve` or an explicit external CDP endpoint", `nyx-session/src/lib.rs:16`); `serve` attaches a Chromium factory when discoverable, else session routes are honest 503 (`nyx-server/src/lib.rs:4181`). View tickets: 256-bit, hash-only, 60 s, single-use (Phase 3 Batch 5) | Sessions cannot move to workers without a new stateful placement design — §2.7 keeps them serve-local and §4 reuses the ticket precedent for CDP attach |
| Admin/audit/retention | Principals API exists (`admin` scope create/list/revoke). `list_audit(limit)` in store; `export --everything` writes `audit.jsonl` (CLI-local). Retention implemented only for webhook deliveries (7 d sweep in the serve tick) and blob GC two-phase trash (local; `nyx store gc`). Data-model §5 defaults (pages 30 d, audit 90 d, datasets `days:90` server template) are **not** implemented as sweeps | §5 designs the missing audit export route, retention sweeps and S3 GC |
| Studio/profiles | Studio screens: jobs, datasets, schedules, monitors, sessions/live view (`ui/src/App.tsx:31`) — no principals/admin screen. `--profile` global flag → `NYX_PROFILE` → `~/.nyx/profiles/<name>.toml` + `~/.nyx/profiles/<name>/nyx.db` (`nyx-cli/src/lib.rs:598–655`). `nyx studio` spawns a `serve` child on a free loopback port (`:2226`) | §5.5 makes a profile a config+backend bundle; §5.1 adds the admin screen |
| Deploy/CI | `deploy/docker-compose.yml` skeleton (nyx + `postgres:17-alpine`, entrypoint `serve`); Dockerfile notes Phase 4 owns publishing/multi-arch/SBOM/signing. `store-contract.yml`: PG service container + pinned SeaweedFS 4.58 binary (MinIO licence-gated upstream — evidence in that file's header), dispatch+weekly. `release-smoke.yml`: per-OS release builds + clean-machine scrape clock. Fixture server is `ThreadingHTTPServer` (`bench/fixture-server/server.py:183`) | §6 grows compose to the cluster reference; §2.10 reuses the store-contract CI shape for scaling evidence |
| PDF today | No PDF handling in `nyx-extract` (no matches); extraction-spec §6 lists "PDF: v2 parser" as the non-HTML edge case. Fetch stores any content type as snapshot bytes (10 MB `max_page_bytes` guard) | §3 is greenfield behind a new leaf crate |

---

## 1. Phase 4 Batch 0 — answer-by-URL corpus fix (touchpoints only)

Batch 0 is scoped by the plan to quick fixes; this section designs
**only** the answer-by-URL fix (Phase 3 security residual (i) /
R9-encountered: sync-scrape snapshots carry no pages-row URL linkage
and no principal attribution, so `answer` by URL cannot find them —
`nyx-jobs/src/answer.rs:476–498` falls back to the snapshot id when
`page_url_by_snapshot` misses, and the demo had to resolve by
snapshot id instead). No other Batch 0 item is designed here.

### 1.1 Root cause in today's code

- Sync scrape persists via `put_snapshot(bytes, content_type, now)`
  (`crates/nyx-jobs/src/scrape.rs:280`) — blob + snapshot row only.
  No `pages` row (no job), no `principal_id` stamp (the v7
  attribution columns exist but only the session path writes them,
  `put_snapshot_attributed`, `nyx-store/src/lib.rs:4733`).
- Scoped visibility (`snapshot_visible_to` / `list_recent_snapshots_scoped`,
  `lib.rs:4634–4701`) reaches a snapshot via (a) pages→jobs submitted
  by the caller, (b) dataset_items→jobs, or (c) `snapshots.principal_id
  = caller`. A sync scrape satisfies none for a non-owner caller:
  owner-visible only, exactly as R9 recorded.
- `answer_sources` URL branch (`answer.rs:477`) walks recent
  snapshots and compares `page_url_by_snapshot(...)` — `None` for
  sync scrapes, so the URL is never matched.

### 1.2 Design (additive schema, next version number)

> **Amendment (Batch 1, 2 January 2027 — Flag F-9 disposition,
> chief-ratified):** the shipped Batch 0 model is normative and
> supersedes the design below where they differ. Shipped (v11,
> both backends): `snapshot_origins(snapshot_id, principal_id, url,
> created_at)`, PK `(principal_id, snapshot_id, url)`; **no**
> first-writer `snapshots.principal_id` stamp on the sync path
> (visibility rides the per-(principal, snapshot, URL) origins
> clause — strictly more precise than a stamp on a content-
> addressed shared row, and it cannot steal attribution);
> write via `put_snapshot_with_origin` threading
> `creator_principal_id` from the authenticated principal;
> matching is requested-URL (`url`) only today. Batch 1 decision
> (`docs/phase4/cluster-design.md` §6): v12 adds a nullable
> `final_url` column recorded at sync-scrape write time, matched
> within the caller's own origins; frontier completions write no
> origin rows (job attribution via pages/`submitted_by` suffices).
> The text below is retained as the pre-implementation design
> record; do not implement from it where this amendment differs.

Whichever schema bump lands first in Phase 4 takes the next version
(Batch 0's fix is the expected first; cluster §2 takes the following
one — the plan records the assignment at Batch 0 entry; both are
expand-only per §2.11 rules).

1. **New table `snapshot_urls`** (both backends):
   `snapshot_id TEXT, principal_id TEXT, requested_url TEXT,
   final_url TEXT, fetched_at BIGINT`,
   PK `(principal_id, requested_url, snapshot_id)`,
   index `(principal_id, requested_url, fetched_at DESC)`.
   One row per (principal, requested URL, snapshot) scrape event —
   the same bytes scraped by two principals, or twice by one
   principal, each keep their own linkage. (Storing the URL on the
   snapshot row itself was rejected: snapshots are content-addressed
   and shared — one row cannot carry every URL that produced them.)
2. **`put_snapshot_for_scrape`** (new `StateStore` method, both
   backends): blob put (existing ordering), snapshot-row insert
   `ON CONFLICT DO NOTHING`, and — when `principal_id` is present —
   stamp `snapshots.principal_id` **only if currently NULL** (first
   attributed writer wins; never steal attribution from a session or
   job path) plus insert the `snapshot_urls` row. Existing
   `put_snapshot` delegates with no attribution (crawl driver path
   unchanged this batch).
3. **`ScrapeExecutionOptions` gains `principal_id: Option<String>`**
   (internal field, not a wire change). REST/MCP sync handlers
   already resolve the acting principal for budget reservation; they
   thread it through. CLI embedded scrape passes the owner principal
   id (`owner` bootstrap) so local corpus behaviour is unchanged in
   effect (owner caller is unscoped anyway) but the rows exist for
   uniformity.
4. **Visibility**: both scoped queries gain
   `OR EXISTS (SELECT 1 FROM snapshot_urls u WHERE u.snapshot_id = s.snapshot_id
   AND u.principal_id = ?pid)` as clause (d). No existing clause
   changes; foreign-principal reads stay indistinguishable not-found.
5. **`answer_sources` URL branch**: after the pages-linkage walk,
   query `snapshot_urls` scoped to the caller (owner = unscoped
   latest), matching `requested_url = ?url OR final_url = ?url`,
   `ORDER BY fetched_at DESC LIMIT 1`. Exact-match semantics pinned
   (the URL the caller scraped); canonicalisation is **not** added
   here — callers pass back the URL they submitted, and
   `final_url` covers the redirect case.
6. **Failure semantics**: the attribution insert rides the same
   store call as the snapshot row (one method, one failure domain
   after the blob put). If it fails, `execute_scrape` returns the
   store error (`storage_busy`, retryable) — the caller may re-scrape;
   no unattributed-but-successful scrape is introduced. A crash
   between blob put and row insert leaves today's behaviour
   (orphan blob fodder for GC), never a dangling row.

### 1.3 Tests and docs (Batch 0 acceptance shape)

- Store contract (SQLite + PG legs): attributed put → scoped
  visibility for the owning principal, not-found for a foreign
  principal, `snapshot_urls` round-trip, first-writer-wins on
  `principal_id`.
- Jobs answer test reproducing the Phase 3 demo diagnostic:
  provisioned agent principal scrapes by URL (sync path), then
  `answer{url}` resolves and cites that snapshot; foreign agent by
  the same URL gets `NotFound`.
- Snapshot-id resolution unchanged (regression).
- Docs: demo README wording (answer-by-URL now works for sync
  scrapes; the snapshot-id workaround note is retired), R9 residual
  rewording in `PHASE4.md` (planner-owned).

Explicitly out of Batch 0: stamping `principal_id` on crawl-driver
snapshots (the driver goes through `complete_page`, whose snapshot
insert semantics the cluster batch revisits in §2.6 — one change at
a time), pages rows for sync scrapes, and any change to `recall`'s
column set beyond clause (d) visibility.

---

## 2. Cluster architecture (FR-14) — the centrepiece

### 2.1 Topology decision

```mermaid
flowchart TB
    subgraph coord["Coordinator — nyx serve --mode cluster (exactly one expected)"]
        API["REST + MCP /mcp + Studio :7410"]
        SCHED["Scheduler loop (1 s tick)<br/>schedules · monitors · webhook cleanup"]
        SUP["Supervisor duties (opportunistic, §2.3)"]
    end
    subgraph workers["Worker pool — nyx worker --mode worker (N processes)"]
        W1["worker-1<br/>frontier batches · exclusive jobs"]
        W2["worker-2"]
        WN["worker-N"]
    end
    PG[("Postgres — state<br/>jobs · frontier · leases · registry")]
    S3[("S3-compatible blobs<br/>(SeaweedFS reference, §6)")]
    TGT["Target hosts (fetch)"]
    API --> PG
    SCHED --> PG
    W1 --> PG
    W2 --> PG
    WN --> PG
    W1 --> S3
    W2 --> S3
    WN --> S3
    W1 --> TGT
    W2 --> TGT
    WN --> TGT
```

**Decisions:**

1. **Postgres is the control plane; there is no worker RPC in v1.**
   Workers talk to PG (and S3) directly through the existing
   `StateStore`/`BlobStore` traits, exactly as multiple personalities
   already share one SQLite file single-node (Spike S1 model,
   extended to a server database). No new coordinator↔worker wire
   protocol, no heartbeat RPC, no job-assignment service. This is
   the planning architecture §4.3 shape ("no separate code path in
   the API — REST/MCP/SDK are unaware of cluster size") made
   concrete, and it keeps the failure surface boring: if a worker
   can reach PG it can work; if it cannot, it backs off (§2.9).
2. **Coordinator = `nyx serve --mode cluster`.** Responsibilities:
   REST + MCP-over-HTTP + Studio; the **only** scheduler (schedules
   firing, due monitor checks, webhook dead-letter cleanup — all
   riding the existing 1 s tick, `nyx-server/src/lib.rs:4277`); job
   submission and budget reservation (unchanged); session hosting
   (§2.7). The coordinator's internal executor pool
   (`SERVE_WORKERS` loops) is **disabled by default in cluster
   mode** (`--coordinator-workers 0`, configurable ≥0 for small
   deployments that want the coordinator to also execute); workers
   are the executors. Sessions/vault stay coordinator-local.
3. **Worker = `nyx worker`**, the existing stub personality
   (`nyx-cli/src/main.rs:385`), completed. CLI shape:
   `nyx serve [--mode server|cluster] [--addr …] [--coordinator-workers N]`
   and `nyx worker [--mode worker] [--worker-id ID] [--workers N] [--batch-size N]`.
   `serve --mode server` is today's behaviour bit-for-bit (the
   default when `--mode` is absent). `worker --mode cluster` and
   `serve --mode worker` are usage errors (exit 2). This adopts the
   `api-spec.md` §5 spellings (`serve [--mode server|cluster]`,
   `worker [--mode worker]`) that Phase 2 left aspirational.
4. **Exactly one coordinator is the supported topology; two are
   tolerated, not supported.** A second `serve --mode cluster`
   against the same PG finds the scheduler lease held and serves
   API/submit traffic but never ticks (its scheduler loop observes
   `LeaseLost` every second and stays quiet — existing `tick`
   semantics). Sessions hosted on coordinator A are not reachable
   from coordinator B (process-local drivers, §2.7) — an operator
   misconfiguration the runbook (§6) names. No leader-election
   protocol beyond the existing singleton lease row is built:
   the lease **is** the election, and it already survived Spike S1
   race tests (`scheduler_race_multi_store_fires_exactly_once`).
   **Correction (Batch 1 gate, 2 Jan 2027 — A1):** "never ticks"
   holds only once the gate amendments land: a tick that outlives
   the 60 s TTL admits a concurrent second ticker today (token
   discarded, C4), so the second coordinator *can* tick in that
   window until Batch 2 adds per-fire revalidation + CAS advance
   (`cluster-design.md` §4 as amended). The tolerated-second
   topology's safety then rests on the corrected §4 proof, not on
   entry-only acquire.
5. **Scheduling precedent preserved verbatim:** only `serve`
   personalities ever call `tick`. Workers have no scheduler code
   path wired in their composition root (the function exists in
   `nyx-jobs`; the worker binary simply never calls it — and a
   contract test asserts a worker process creates zero
   schedule-fired jobs when run alone against a due schedule).
6. **No Redis, ever, in v1** (ADR-0005). Frontier, leases, registry
   and counters all live in PG tables the store trait already owns
   or §2.4 adds.

### 2.2 Scheduler composition and split-brain rules

- The scheduler lease TTL/tick cadence are unchanged (60 s TTL,
  1 s tick, token bumped per acquire — `pg.rs:1083`).
- **Split-brain rule S1:** at most one `serve` process holds the
  lease at any DB-clock instant; `fire_due_schedules`/tick
  re-validates owner+token before firing (existing `LeaseLost`
  path). **Correction (Batch 1, 2 Jan 2027 — C4,
  `cluster-design.md` §0.2/§4):** `JobService::tick` today
  discards the acquire token and `serve` passes the shared
  constant owner `"serve-scheduler"`, so a second coordinator can
  acquire by the same-owner arm; monitors also run regardless of
  lease outcome. Cluster mode therefore requires a per-process
  unique owner + lease-gated monitors (Batch 2 obligation); the
  invariant's present-day protection is the deterministic job id +
  `schedule:{id}:{instant}` idempotency key. **Extended
  correction (Batch 1 gate, 2 Jan 2027 — A1/C9):** that protection
  covers exactly-one *job row* only. The tick-path replay refund
  (`id != job_id`, `nyx-jobs/src/lib.rs:1215`) never fires on tick
  replay (deterministic id equals the replayed row id), so budget
  double-reserves on replay today; and `next_due` advance is an
  unconditional UPDATE that overlapping tickers can regress.
  Batch 2 therefore also owes per-fire token revalidation, CAS
  `next_due` advance, and a created/replayed flag making the
  replay refund exact (`cluster-design.md` §4 as amended).
  A partitioned ex-coordinator that loses PG contact cannot
  fire (its tick errors are swallowed by the loop today —
  `let _ = jobs.tick(...)` at `nyx-server/src/lib.rs:4286` — and
  Batch 2 surfaces a `scheduler_lease_lost_total` metric, §5.4,
  instead of silence).
- **Split-brain rule S2:** job submission is safe from any
  coordinator (or the single-node personalities): idempotency keys
  are DB-unique (`jobs.idempotency_key`), so a retried submit
  replays the original job instead of double-enqueueing.
- **Split-brain rule S3:** clock regression/duplication of job ids
  is prevented by the caller-generated ULID-style ids already in
  use; two coordinators generating ids independently collide only
  on the idempotency unique index, which resolves to replay.
- Monitors and webhook delivery stay on the lease holder's tick.
  Delivery is at-least-once with durable delivery rows (existing
  semantics); coordinator-only delivery avoids two coordinators
  racing the same delivery row in the common case, and the row
  state machine remains the correctness backstop if it ever races.

### 2.3 Execution model: supervisor + frontier-worker split

Today `run_worker_once` claims a whole job and the claiming process
runs the entire crawl. That shape cannot distribute one crawl over
processes, and (no renewal) cannot even survive its own TTL. The
cluster execution unit is therefore split in two, **by op kind**:

- **Frontier ops** (`crawl`, `scrape.batch`, `extract.batch`):
  distributed at page granularity over the durable frontier.
- **Exclusive ops** (everything else — `export`,
  `dataset.reprocess`, `monitor.run`, …): whole-job execution by
  the claiming process, exactly as today, **plus** heartbeat
  renewal (§2.4) so long exports stop losing fencing mid-run.

For frontier ops, two roles exist; one process may play both, and
roles transfer on lease expiry without disturbing in-flight pages:

- **Supervisor** (holds the *job* lease, `jobs.fencing_token` =
  supervisor epoch): seeds the frontier (idempotent — PK
  `(job_id,url)` collapses re-seeds), renews the job lease,
  watches for the terminal predicate (§2.3.1), and on completion
  performs the fencing-guarded `complete_job` transition and the
  exactly-once budget settlement. Any worker task may attempt
  supervisor takeover when the job lease is expired or the job is
  still `queued` (`claim_next_job` existing semantics) — takeover
  bumps the epoch and invalidates only the old supervisor's
  completion right, **not** any in-flight page work (page fencing
  is per-frontier-row, §2.4).
- **Frontier worker** (holds *batch* leases, per-row fencing):
  claims a batch of due frontier rows for a running job, processes
  pages (fetch → blob → extract → single-tx `complete_page`, the
  existing `process_claim` pipeline extracted from the driver's
  `Shared`), releases unprocessed claims on shutdown, and reports
  lease loss by simply stopping (the rows expire and are
  reclaimed).

Worker loop (per process, `cfg.workers` page tasks sharing one
robots cache, one heartbeat task, one registry heartbeat):

```
loop {
  recheck worker principal (revoked/expired → drain current batch, exit §2.5)
  try supervisor claim/takeover for the oldest queued-or-expired-running
     frontier job (claim_next_job); if this process claimed one:
     seed frontier if needed (idempotent), record supervisor epoch
  pick a running job with due frontier rows (store query §2.4.3,
     rotating across candidate jobs oldest-first)
  claim_frontier_batch(job, owner=worker-w{i}, batch, host-cap,      // §2.4
                       max_pages gate inside the claim tx)
  if batch empty: check terminal predicate if supervisor (§2.3.1);
     sleep 250 ms ± jitter; continue
  for each claim: renew batch lease if due (§2.4), verify job still
     running + submitter not revoked at batch granularity (§2.8),
     reserve host start (PG, §2.8), process page
  if supervisor: after batch, evaluate terminal predicate
}
```

The single-node driver (`run_crawl`, CLI embedded crawl, bench)
keeps its current in-process shape on SQLite/server modes — Batch 2
must not destabilise it. The refactor extracts `process_claim`'s
per-page pipeline into a callable that takes explicit
`(store, robots_cache, host_reserver, cfg, claim, owner)` instead of
the coarse `Shared<S>`; both the existing driver and the cluster
loop drive it. That extraction is the highest-blast-radius change
in Batch 2 and is gated by the existing driver/crawl test suites
staying green unchanged.

#### 2.3.1 Terminal predicate and the `max_pages` gate

A frontier job is terminal when **either**:

- **Quiescence:** `frontier_counts.queued == 0 && fetching == 0`
  (fresh read — the driver's existing rule, `driver.rs:646`), or
- **Budget reached:** `done >= max_pages` (spec-bound; `None`/0 =
  unbounded per the estimator's existing semantics).

Safety of completing on a counts read followed by `complete_job`: at
quiescence no worker holds a `fetching` row, so no in-flight
`complete_page` can enqueue new links (link enqueue folds into the
completion tx, and there is no completion in flight); seeds are
supervisor-only. The completing supervisor re-reads counts inside
its completion attempt and transitions under the epoch fence —
a racing second supervisor's epoch is stale by construction once
the first completes (state leaves `running`).

The `max_pages` gate must hold **inside the claim transaction**,
or N workers overshoot by N batches: the batch-claim tx locks the
job row (`SELECT … FOR UPDATE` on PG; the guarded-update pattern
on SQLite), reads `done`/`fetching` counts under that lock, caps
the batch at `max_pages − done − fetching` (floor 0), and only then
selects rows. Overshoot bound after this change: zero committed
pages beyond `max_pages` from new claims; pages already `fetching`
when the bound is hit are counted in `fetching`, so the bound is
exact, not approximate. (Single-node driver semantics — atomic
`done_total` in-process — are preserved; this is the distributed
reading of the same invariant.)

Cancellation/revocation mid-crawl: the claim tx verifies
`jobs.state = 'running'` under the job-row lock and
`complete_page` re-verifies it in its tx (Batch 2 adds the check
to both backends' `complete_page`). Invariant: **after a cancel
commit, zero further dataset appends land** (§2.9, I7). A revoked
submitter is detected at batch granularity (§2.8): the supervisor
fails the job with `authz_revoked` (existing claim-recheck error
kind) and settlement to frontier actuals, mirroring
`run_worker_once`'s claim-reject path today.

### 2.4 Frontier schema, claim atomicity, leases

#### 2.4.1 Schema delta (expand-only, one version bump — §2.11)

Existing `frontier` columns stand. Added (nullable or defaulted,
both backends):

| Column | Purpose |
|---|---|
| `host TEXT NOT NULL DEFAULT ''` | Denormalised lower-case host (port/brackets stripped) computed at enqueue by the store layer (pure parser mirroring `host_of` in `driver.rs:190` — grouping key for politeness, **not** a security decision; SSRF parsing stays in `nyx-fetch`). Backfilled for pre-existing rows by the migration (chunked by PK cursor; PG/SQLite UPDATE in bounded batches inside the migration — a 1M-row table must not be rewritten in one statement under a startup lock). Rows with `host=''` (migration window races) claimable with process-local politeness only |
| `priority INTEGER NOT NULL DEFAULT 0` | Claim order `priority DESC, depth ASC, created_at ASC, url ASC`. No surface exposes it in v1 (reserved for a future spec field); default 0 preserves today's order exactly |
| `heartbeat_at BIGINT` | Last batch-renewal stamp (diagnostics + lease-lag metrics) |
| `batch_id TEXT` | Claim-group id (`<worker_id>:<per-process-ulid>:<n>` — **gate correction, 2 Jan 2027 (O1):** the ULID/epoch component is normative; `<worker_id>:<n>` alone collides across process restarts and would let a restarted worker renew a dead incarnation's batch), set at claim, cleared on release/complete — batch renew/release and metrics group by it |

New tables:

| Table | Purpose |
|---|---|
| `cluster_workers(worker_id PK, principal_id, binary_version, hostname, capabilities_json, started_at, heartbeat_at, lease_until, state, stats_json)` | Registry (§2.5): one row per live worker process, heartbeat-refreshed; coordinator/Studio read-freshness from `lease_until`. Stale rows are display state, never deletion targets in v1 (pruned by retention §5.3 at ≥30 d) |
| `host_reservations(host PK, next_start_at BIGINT, crawl_delay_floor_secs BIGINT NOT NULL DEFAULT 0, updated_at BIGINT)` | PG-backed domain-wide politeness (§2.8). Host-global (not per-job): FR-4's governor is per-host across jobs |
| `worker_metric_deltas(worker_id, metric, delta, window_start, PRIMARY KEY(worker_id, metric, window_start))` | Workers have no HTTP listener; counters flush here on the heartbeat tick and the coordinator's `/metrics` aggregates (§5.4) |

Indexes: `idx_frontier_claim_v2 (job_id, state, next_attempt_at,
priority DESC, depth, created_at, url)` replaces the claim-order
index role; `idx_frontier_host_inflight (job_id, host, state,
lease_until)` serves the per-host in-flight cap count. (Index
builds on large frontiers: §2.11 maintenance-window note.)

#### 2.4.2 Claim atomicity — decision

**Decision: lease-column CAS inside a job-row-locked transaction,
with `SELECT … FOR UPDATE SKIP LOCKED` row selection on PG.
Advisory locks rejected.**

- PG batch claim (single transaction): lock job row → verify
  `running` + `max_pages` headroom (§2.3.1) → one
  `UPDATE frontier … WHERE (job_id,url) IN (SELECT … WHERE due-or-expired
  AND host-inflight < cap ORDER BY priority DESC, depth, created_at, url
  LIMIT $n FOR UPDATE SKIP LOCKED) RETURNING …`, setting
  `lease_owner`, `lease_until = db_now + ttl`, `heartbeat_at`,
  `batch_id`, `fencing_token = fencing_token + 1` per row.
  `SKIP LOCKED` means concurrent claimers never queue behind a
  peer's in-progress claim tx; the job-row lock serialises only
  the (short) claim tx per job, which is the `max_pages`/host-cap
  accounting point.
- Fallback if the `UPDATE … IN (SELECT … FOR UPDATE … LIMIT n)`
  shape misbehaves under the pinned sqlx/PG versions (Batch 1 gate
  probes it in `store-contract` before Batch 2 commits to it):
  loop the existing LIMIT-1 statement **inside one transaction**
  (**Correction, Batch 1, 2 Jan 2027 — C2:** today's PG batch
  already loops it inside one transaction, `pg.rs:2049-2083`; the
  fallback is the existing shape, cost-free to adopt). Same
  invariants, more round-trips; the job-row lock still bounds the
  gate race correctly. Either shape is one commit for the batch —
  a crashed claimer rolls back the whole batch, never half-claims.
- **Advisory locks rejected** because: session-scoped PG advisory
  locks pin a pooled connection (sqlx pool semantics make that
  fragile), transaction-scoped advisory locks hide claim state from
  diagnostics, and neither survives the "worker process died
  holding a pooled connection" analysis as cleanly as lease columns
  + expiry (the mechanism Spike S1 already proved). Lease columns
  are inspectable in SQL, which the ops runbook (§6) depends on.
- SQLite: the existing guarded
  `UPDATE … WHERE url = (SELECT … LIMIT 1)` per row inside one tx
  under the per-process write lock, extended with the same
  job-check/host-cap filters. Correct cross-process on one host
  (DB writer lock arbitrates; S1) — but see the support statement:
  **SQLite cluster (multi-process workers against one file) is
  explicitly not supported in v1.** `serve --mode cluster` and
  `nyx worker` refuse a SQLite backend at startup with
  `configuration_required` (exit 3, honest message naming PG as
  the requirement). Rationale, honestly: SQLite's single-writer
  serialisation plus `SQLITE_BUSY` retry storms under N worker
  processes would make the §2.10 scaling evidence meaningless and
  the host-reservation tx a contention point; "supported single-node"
  (serve-internal pool + embedded personalities sharing one file,
  Spike S1 topology) is **not** degraded — it is unchanged and
  remains the default. Degraded would be pretending otherwise.

#### 2.4.3 Lease parameters (defaults; config-tunable, gate-pinned)

| Lease | TTL | Renewal | Notes |
|---|---|---|---|
| Frontier batch | **180 s** | Batch heartbeat every **45 s** (TTL/4) from the process heartbeat task: one UPDATE keyed `(job_id, lease_owner, batch_id)` extends `lease_until` + stamps `heartbeat_at` for all rows in the batch | Each row's fencing token is **unchanged** by renewal (renewal is not a re-claim). A worker that misses 4 renewals (partition/crash) loses the batch at expiry; stale completions are fencing-rejected |
| Job supervisor / exclusive job | **180 s** | Same 45 s heartbeat task renews `jobs.lease_until` under `(owner, fencing_token)` (new `renew_job_lease`, §2.4.4) | Replaces today's must-finish-in-300 s cliff. Exclusive long ops (export/reprocess over 1M snapshots) become safe. **Amended (Batch 1, 2 Jan 2027 — C7):** `WorkerConfig.lease_ttl_secs` default stays 300 for single-node (no renewal there); cluster personalities pass 180 explicitly with renewal landing in the same batch (`cluster-design.md` §3.2). Existing fencing tests pin the semantics |
| Scheduler (unchanged) | 60 s | 1 s tick re-acquire by holder | Existing singleton; token bumps per acquire. **Correction (Batch 1 gate, 2 Jan 2027 — A1/C4):** today's `tick` does **not** use the returned token at all (`let _token`, `nyx-jobs/src/lib.rs:1115`) — the earlier parenthetical here was wrong. Batch 2 cluster mode holds the token and revalidates per fire (`cluster-design.md` §4) |
| Worker registry | 135 s (`lease_until`) | 45 s heartbeat upsert | Freshness = row exists with `lease_until > db_now`; coordinator gauge counts fresh rows (§5.4) |

**Renewal predicates (gate-pinned, Batch 1 gate, 2 Jan 2027 — O1):**
`renew_job_lease` matches `state='running' AND lease_owner AND
fencing_token` (0 rows = lease-lost); `renew_frontier_batch`
matches `state='fetching' AND lease_owner AND batch_id` — normative
text in `cluster-design.md` §3.2. Renewal is called only behind the
worker-principal recheck (§2.5).

**Batch size — adaptive, bounded.** Start 16. After each batch, from
the rolling mean page-processing time `m` (worker-local EWMA,
seconds; **gate-pinned parameters, 2 Jan 2027 — O4:** α = 0.2,
`m` measured fetch-start → commit excluding politeness sleep/
reserve/claim time, per-task state — `cluster-design.md` §2.7):
`time_cap = clamp(floor(60 / m), 4, 64)` (target ≤60 s of
work per batch — comfortably inside the 180 s TTL even if one
renewal is missed); grow by `max(1, batch/4)` on a clean batch, halve
on any lease-lost outcome, never outside `[4, 64]`; effective batch
= `min(grown, time_cap)`. Operator override `--batch-size` pins the
start/max for bench reproducibility (the §2.10 harness pins it).
Rationale: fixed large batches strand work on a dying worker for a
full TTL (throughput cliff + slow reclaim); fixed small batches
re-create the per-page tx cost R7 already indicts. The 60 s target
keeps reclaim latency ≈ TTL while amortising claim cost ~16–64×
over today's per-page claim on the PG path.

**Fencing token monotonicity.** Per-row counters (`jobs`,
`frontier(job,url)`, `scheduler_lease` singleton), each incremented
by exactly 1 per (re)claim **in the same UPDATE that grants the
lease**, never reset, never wall-clock-derived. Renewal does not
bump. Supervisor epoch (`jobs.fencing_token`) and per-page tokens
are independent counters: supervisor takeover invalidates only
completion rights; page reclaim invalidates only that row's prior
claimant. `i64` overflow is a non-issue at any plausible claim rate
(>10⁸ claims/day sustained for millennia) and SQL `+1` overflow
errors loudly rather than wrapping.

**Clock skew.** All lease arithmetic (`lease_until`, heartbeat
stamps, expiry predicates) for the **new** PG paths is computed
from the database clock (`clock_timestamp()` epoch) inside SQL, so
worker-clock skew cannot expire a peer's lease early or extend its
own. Caller-supplied `now` remains for backoff/`next_attempt_at`
and created-at ordering (skew there shifts retry timing by the skew
amount — liveness noise, not a safety issue). Residual honesty:
skew beyond the TTL is indistinguishable from a partition; fencing
keeps it safe (stale writers lose), reclaim keeps it live (wasted
fetches, never duplicate commits). Ops runbook (§6) requires NTP
on coordinator/workers/PG hosts as a deployment precondition, and
Batch 2 adds a `doctor` line reporting max observed
worker-vs-DB clock delta from registry heartbeats.

#### 2.4.4 Store trait additions (Batch 2 contract)

```rust
// nyx-store StateStore — additions only; existing signatures stand
// except claim_frontier_batch (internal crate; driver + tests adapt).
async fn renew_job_lease(&self, claim: &JobClaim, owner: &str,
                         lease_ttl_secs: i64) -> Result<bool, StoreError>;
async fn renew_frontier_batch(&self, job_id: &str, owner: &str, batch_id: &str,
                              lease_ttl_secs: i64) -> Result<u64, StoreError>; // rows renewed
pub struct FrontierBatchClaim { pub limit: usize, pub lease_ttl_secs: i64,
    pub host_concurrency: i64, pub max_pages: Option<i64> }
async fn claim_frontier_batch(&self, job_id: &str, owner: &str, batch_id: &str,
    claim: &FrontierBatchClaim) -> Result<Vec<FrontierClaim>, StoreError>;
async fn list_running_frontier_jobs(&self, limit: usize,
    after_job_id: Option<&str>) -> Result<Vec<String>, StoreError>; // rotation candidates
async fn reserve_host_start(&self, host: &str, delay_secs: i64,
    crawl_delay_floor_secs: i64) -> Result<i64, StoreError>;        // wait seconds (PG-backed)
async fn upsert_worker(&self, rec: &WorkerRecord) -> Result<(), StoreError>;
async fn list_workers(&self, fresh_after: i64) -> Result<Vec<WorkerRecord>, StoreError>;
async fn flush_worker_metric_deltas(&self, worker_id: &str,
    deltas: &[(String, i64)], window_start: i64) -> Result<(), StoreError>;
```

`claim_next_job`, `complete_page`, `frontier_counts`,
`acquire_scheduler_lease` keep their signatures; `complete_page`
gains the job-state re-verification (§2.3.1) internally. All of the
above land in **both** backends behind the existing trait (SQLite
implementations serve single-node correctness; cluster startup
refuses SQLite per §2.4.2 — the trait stays total, the *topology*
requires PG).

### 2.5 Worker identity and authorisation

**Decision: workers are principals — a new, narrow kind.**

- New `PrincipalKind::Worker` (iface enum addition; `server` kinds
  are API-key humans/agents and must not be reused for machines
  that hold DB credentials). Created only by owner/`admin`
  (`principal.create` with `kind: worker` — the existing admin
  gate at `nyx-auth/src/lib.rs:326`). One principal **per worker
  process identity** (`--worker-id`, e.g. `worker-1`); compose
  scale-out mints one per replica (§6.1) or shares one dev principal
  for the quickstart profile with the sharing stated in docs.
- **New scope `cluster:work`** (the only new cluster scope):
  claim/renew/complete frontier batches and exclusive jobs,
  upsert registry/metric rows, write blobs/pages/dataset items/
  job events for claimed work. It confers **nothing** else: no
  submit (`scrape`/`crawl`/`job` base scopes absent), no session
  scopes, no `admin`, no `net:private`/`robots:override` derivation
  in its own right (grants derive from the *submitting* principal
  at supervisor claim, exactly as `grant_fetch` does today,
  `nyx-jobs/src/lib.rs:839` — the worker executes with the
  submitter's derived, audited grants, never its own).
- **Authentication:** the existing API-key mechanism (argon2id hash
  + sha256 lookup hash, `PrincipalRecord`). The worker presents
  `NYX_WORKER_TOKEN` (env only, never argv/log) + worker id; the
  worker loop resolves the principal by lookup hash at startup and
  **re-reads the principal row at every claim/supervisor-takeover
  and every heartbeat** (the `claim_recheck` precedent,
  `nyx-jobs/src/lib.rs:541–610`, generalised from "submitting
  principal" to "submitting principal **and** acting worker").
  Owner-kind workers are impossible (`kind: worker` cannot be
  created as owner; `--as-owner` has no worker analogue).
- **Trust boundary, stated plainly:** a worker holding PG + S3
  credentials can, with a modified binary, write any table. Scopes
  and token checks in the stock binary are defence-in-depth
  (misconfiguration, accidental cross-talk, audit attribution),
  **not** a security boundary against a malicious worker host.
  Cluster workers are operator-trusted infrastructure on the same
  footing as `serve` itself **for PG/S3 writes**; the runbook (§6)
  says so, and docs must not claim otherwise. **Corrections (Batch 1
  gate, 2 Jan 2027 — D2/D3):** (i) asymmetry — "same footing" is
  incomplete overall: the coordinator additionally holds the vault
  passphrase path, session/profile machinery, scheduler firing and
  the admin surface, so coordinator ⊃ worker blast radius
  (credential inventory in `cluster-design.md` §5.1); workers hold
  **no** vault passphrase, **no** LLM provider key, and no session
  factory. (ii) The `llm:` rung executes **coordinator-only** in
  cluster mode (verified: sync REST/MCP only today; frontier
  `llm:` refused at submit — `cluster-design.md` §5.2). (iii) Audit:
  heartbeat/renewal rows are excluded by matrix; claim/release/
  takeover/fence-denied/revocation/scheduler-lease-loss rows are
  included under the worker principal id (`cluster-design.md`
  §5.3). (An RPC-only worker API that could enforce
  least-privilege properly is a post-v1 redesign — noted, not built.)
- **Revoked worker mid-crawl:** revocation takes effect at the
  next claim or heartbeat boundary (≤45 s + current batch). On
  detection the worker: finishes no new pages; completes the
  *current* page only if its `complete_page` was already in flight
  (atomically — either it lands fencing-valid or not at all);
  releases the remaining batch claims (`release_frontier` per row,
  fencing-guarded, before exiting); writes a best-effort audit row
  as itself (failure counted, never silent — R4 posture); exits
  non-zero. The supervisor (possibly another worker) observes
  `fetching` drain via releases/expiry and continues. Bound stated
  for operators: a revoked worker can commit at most the pages of
  its current batch that complete before its next heartbeat — data
  remains correct (fencing/PKs), attribution (audit + registry)
  shows exactly what it did.
- **Rotation:** v1 has no overlap window API. Runbook procedure:
  create new worker principal → start replacement workers → revoke
  old. Gap-free because leases, not principals, own the work.

### 2.6 Data plane

- **State:** PG via `StateStore` (unchanged trait direction:
  `nyx-crawl`/`nyx-jobs` → `nyx-store`; workers link the same
  crates as `serve`, no new crate — §8.1).
- **Blobs:** workers write snapshot bytes **directly** to the
  shared S3 bucket via `AnyBlobStore::S3` (same configured bucket/
  endpoint/credentials as the coordinator; credentials from the
  standard AWS env resolution in `AmazonS3Builder::from_env()` —
  Nyx never reads/logs them, `blob.rs:128`). Ordering invariant
  preserved per page: `put_blob` (bytes) **before** the
  `complete_page` tx (row) — crash windows produce orphan blobs
  (GC fodder), never dangling rows, on any worker.
- **Content-addressed race (identical bytes from two workers):**
  benign by construction and pinned by contract test: both compute
  `sha256:<hex>`; S3 `put` is head-check-then-PUT of *identical
  bytes to the identical key* (`blob.rs:254`); the loser of the
  snapshot-row race gets `ON CONFLICT DO NOTHING` and its page
  still references the one snapshot row. A `verify at
  implementation` item: strongly-consistent PUT semantics for the
  pinned object_store/S3-compatible endpoints used in CI (SeaweedFS
  reference + AWS) at Batch 2 — if any target endpoint were
  eventually-consistent, the head-check dedup could read a
  just-written object as absent and re-PUT identical bytes, which
  is still benign (same key, same bytes).
- **Local filesystem blobs in cluster: unsupported.** Two workers
  on one host sharing a blob dir would race the per-process lock
  assumption (`LocalBlobStore` lock is process-local, `blob.rs:56`;
  temp names use pid+counter, so cross-process publish is
  rename-if-absent and probably fine on one host — but "probably"
  is not a design). Cluster startup requires `NYX_BLOB_BACKEND=s3`
  just as it requires PG; compose's reference S3 is SeaweedFS (§6.1).
- **Snapshot attribution unchanged in meaning:** `complete_page`
  stamps the snapshot row as it does today; Batch 2 additionally
  records `fetched_by` (worker id) in the page job-event payload
  (observability only, no schema). The Batch 0 `principal_id`
  first-writer-wins rule (§1.2) applies identically when a worker
  writes a snapshot a sync scrape already attributed.

### 2.7 Browser work in cluster — explicit in/out

| Capability | Cluster v1 | Reason |
|---|---|---|
| HTTP fetch/crawl/batch frontier work | **In** (the cluster) | Stateless per page; the existing driver pipeline |
| Render-required pages inside a crawl | **Out — rejected honestly** | Today's crawl driver is HTTP-only (`fetch_url_with_cache`, `driver.rs:379`); rendering in crawl does not exist single-node either. A frontier job whose spec demands render (`render: always`) is refused at submit in cluster mode with `configuration_required` (503) naming the limitation, rather than silently downgraded to HTTP. `render: auto` pages that the HTTP path cannot satisfy fail per-page as they do today (no silent browser fallback was ever promised in the driver) |
| Interactive sessions, live view, profiles/vault | **Out — coordinator-local only** | Live drivers are process state (`nyx-session`); credentialed profiles are process-per-profile by construction (Phase 3). Sessions are created/held by the coordinator's factory exactly as today; workers never host them |
| CDP attach-in endpoint (§4) | **Out of workers** — coordinator hosts attach sessions on dedicated browser processes it launches | Same process-locality; §4.5 |
| On-demand render jobs dispatched to workers | **Out (hook only)** | Registry `capabilities_json` may advertise `render: false` today; a future render-batch claim type would use the same lease machinery. Not built |

Claim fitted only where CI proves it (AGENTS.md platform-cell rule):
if Batch 2 later adds worker rendering, it ships behind the same
per-cell proof gate. It is not in the Batch 2 scope this design
commits to.

### 2.8 Backpressure, budgets, politeness at cluster scale

- **Backpressure is pull-based:** workers claim only when their
  local batch queue is empty (existing driver pattern). PG holds
  the buffer (frontier rows); there is no push channel to overload.
  Empty-claim polling backs off to 250 ms ± 50 ms jitter (PG load
  documented in runbook; `LISTEN/NOTIFY` wakeup is a future
  optimisation, rejected for v1 simplicity).
- **Budgets stay submit-time atomic.** `try_reserve_usage`'s
  conditional upsert is already safe under concurrent PG
  transactions (contract-tested contention denial). Workers never
  reserve per page. Settlement happens **exactly once**, by the
  supervisor that wins the `complete_job` transition, reconciling
  the reservation to frontier actuals (`done`, `done+failed` —
  the `frontier_actuals` rule) precisely as `run_worker_once`
  does today (`nyx-jobs/src/lib.rs:617–643`). Pre-registered
  overrun bound for the Batch 2 gate test: committed pages never
  exceed the reservation estimate except by (a) requests counted
  for redirects/robots inside `fetch` (the documented sync-map
  remainder class) and (b) pages committed by in-flight batches
  between a revocation/cancel commit and workers' next batch
  boundary — bounded by `processes × cfg.workers × batch_max`
  (**gate correction, 2 Jan 2027 — A3:** the unit is the task-stream;
  at defaults W=3 × 4 × 64 = **≤768**, not `workers × batch_size`
  per process — `cluster-design.md` §7), asserted in the
  PG contract suite with 3 real worker processes.
- **Politeness — in cluster mode (decision; gate-amended scope A2:
  interval domain-wide, in-flight cap per-(job, host) — point 1):**
  1. *Per-host in-flight cap* (FR-4 default 2): enforced in the
     claim SQL via the `host_inflight` count (§2.4.1) — a batch
     never contains a third concurrent claim to a host at cap,
     across all workers **for the same job**. **Gate correction
     (Batch 1 gate, 2 Jan 2027 — A2):** the cap is **per-(job,
     host)** (the count and `idx_frontier_host_inflight` are keyed
     `(job_id, host)` under that job's row lock); *N* concurrent
     jobs to one host admit up to `2N` in flight. Only the
     fetch-start interval (point 2) is domain-wide. Decision +
     reason in `cluster-design.md` §2.4. Cap is config
     (`--host-concurrency`, default 2), mirroring today's
     in-process map semantics.
  2. *Minimum fetch-start interval*: `reserve_host_start` performs
     one atomic PG update per page fetch (cluster mode only; the
     single-node driver keeps its in-memory reserve — same rule,
     cheaper home). It returns the wait until the reserved slot;
     the worker sleeps, then fetches. **Gate correction (Batch 1
     gate, 2 Jan 2027 — D1):** all reserve quantities are capped —
     max interval 3,600 s, max stored floor 3,600 s, horizon clamp
     `next_start_at ≤ db_now + 86,400 s`, schema CHECKs + reserve-SQL
     `LEAST` (`cluster-design.md` §7); uncapped PG politeness state
     is a persistent domain-wide fetch lockout. `Crawl-delay` floors raise
     `crawl_delay_floor_secs` via `GREATEST` update when any worker
     learns them. First-fetch learning window (one page per worker
     before a peer's delay propagates) is documented, bounded by
     worker count, and accepted — robots delay is a floor-raising
     signal, not a hard safety property.
  3. *Robots cache stays per-worker* (acceptable, honestly): every
     worker fetches `robots.txt` once per host per 6 h TTL
     (existing `ROBOTS_TTL`), so cluster-wide robots traffic is
     ~N× single-node but each worker honours the same rules within
     TTL staleness — identical staleness semantics to today,
     multiplied fetch count. A PG robots cache was considered and
     rejected for v1: it would need invalidation/negative-TTL
     plumbing in the hot path to save a 6-hourly text fetch.
  4. Bench fixture profiles use `politeness_delay_secs = 0` (the
     R7 measurement precedent) with ≥200 hosts so caps don't bind
     the scaling measurement (§2.10); production defaults keep
     FR-4 floors. The reserve tx cost on PG is measured in the
     Batch 1 gate micro-bench (§2.10) before Batch 2 commits to
     the numbers above — if it dominates, the fallback (same
     invariants, different mechanism) is host-sharded batch claims
     (a worker claims only hosts it currently owns in-flight);
     recorded as a gate decision, not silently swapped.

### 2.9 Failure modes

| Failure | Behaviour (cluster v1) | Data safety |
|---|---|---|
| Worker process death (`kill -9`) | Heartbeats stop; frontier batch leases expire ≤180 s; job supervisor lease expires ≤180 s; peers reclaim rows (token bump) and/or take over supervision; unprocessed local queue returned via `release_frontier` only on graceful exit (kill-9 relies on expiry) | No committed data lost (per-page tx); refetch of in-flight pages only |
| Worker partition (PG reachable, coordinator unreachable) | Workers keep claiming/completing via PG (coordinator is not in the page path); API/scheduling unavailable but crawl progress continues | Full |
| Coordinator death | API/sessions/scheduling down; workers continue current jobs to completion (supervisor duties are worker-transferable, §2.3); no new schedule fires until a coordinator restarts and takes the lease. Submits fail fast at the API layer | Full; schedules delayed, never doubled (lease + idempotency key) |
| Second coordinator started | Scheduler lease denies its tick (rule S1, §2.2); submits/executions remain safe via DB uniques; sessions split by process (operator error, runbook warns) | Full |
| PG unavailable / slow | Claims and completions fail; workers back off (existing bounded busy-retry → sleep → retry loop, no spin); blob puts already landed become orphans if their tx cannot commit; on recovery, expiry/reclaim resumes everything. No degraded file-lock fallback is ever taken (locked decision) | Full |
| PG failover (managed HA) | **Out of scope for v1's own guarantees:** a single PG primary is the reference topology; pooled connections fail over at the sqlx/driver layer if the operator runs HA PG (`verify at implementation: sqlx 0.9 pool behaviour on failover, 31 Dec 2026`). Lease columns make a failover-safe (no split-brain writes to a divergent primary would be an operator topology error, same class as two PG primaries anywhere) | Fencing prevents stale commits after reconnect |
| Clock skew | Lease maths on DB clock (§2.4.3); skew > TTL ≡ partition for liveness; fencing keeps commits exactly-once regardless | Full (safety), liveness degrades gracefully |
| Poison page (hangs parser/fetcher) | Fetch deadline (20 s default) + size caps bound the network side; extraction runs on ≤10 MB bodies; attempts cap (3) terminal-fails the row; a panicking page task fails its batch loudly (worker exits the batch, leases expire/explicit release) instead of corrupting shared counters — panic = process-level fault isolation by design: Batch 2 wraps per-page processing so a panic cannot strand counters in `fetching` beyond TTL. **Gate correction (Batch 1 gate, 2 Jan 2027 — A4/I13):** attempts increment today only in `complete_page`'s failure arm, so a process-fatal poison (never reaches `complete_page`) reclaim-looped forever; Batch 2 increments `attempts` **at reclaim inside the claim tx** (both backends) and terminally `failed`s the row (with its `lease_expired` pages row) at the bound — `cluster-design.md` §2.8 | Row terminally failed (`done`/`failed` terminal under arbitrary worker deaths, I13); job continues |
| S3 unavailable | Blob put fails **before** any DB tx: page outcome = retryable store failure, batch released/backed off; supervisor does not fail the job on transient store errors (bounded retries already in `retry_busy`/`retry_pg`) | No dangling rows; orphans GC'd |
| Disk pressure on PG host | Operator concern (runbook §6: PG growth is frontier+pages+events; retention sweeps §5.3 bound it) | — |

### 2.10 Scaling evidence design (roadmap exit criterion 1)

Pre-registered before the Batch 2 scored run (numbers below are the
proposal the Batch 1 gate freezes; loosening after dispatch requires
a recorded amendment, Phase 3 precedent):

- **Fixture:** generated 1M-page static corpus (seeded generator
  next to `bench/fixture-server/generate_fixture.py`, new
  `bench/fixture-server/generate_cluster_fixture.py` in Batch 2):
  ≥200 hosts (hostnames routed to the loopback fixture server),
  deterministic page bodies (same URL → same bytes on every run —
  required for the dataset-hash invariant below), mean body ~2–4 KiB,
  link graph fully connected at depth ≤2 from seeds so the frontier
  never starves. Fixture server: existing `ThreadingHTTPServer`
  (proven to ~200 pps single-node; Batch 2 measures whether *it*,
  not Nyx, becomes the ceiling and records that honestly — a
  fixture-bound ceiling is a fixture finding, not a cluster claim).
- **Topology under test:** PG 17 service container + SeaweedFS
  binary, pin-and-sha256 reused from `store-contract.yml` (re-verify
  at Batch 2), one coordinator process, W worker **processes**
  (1, 2, 3) spawned by the harness — true process/lease contention,
  not threads in one process.
- **Correctness invariants (the "zero double-processing" proof):**
  asserted in SQL after quiescence + one TTL drain:
  1. `SELECT job_id,url,COUNT(*) FROM pages GROUP BY 1,2 HAVING COUNT(*)>1` = ∅
     (PK-enforced tripwire — a failure means the schema contract broke).
  2. Dataset items: distinct `dedup_key` count = item count for the
     crawl dataset (exactly-once append per URL).
  3. Frontier terminal: `queued=0 ∧ fetching=0`;
     `done + failed` = distinct enqueued URLs; `done` = pages rows
     = dataset items (crawl dataset).
  4. **Order-independent dataset hash equality vs single-node
     baseline:** `SHA256` over the sorted set of
     `(canonical_url, snapshot_sha, status, simhash)` must match
     between the 1-worker PG run and each multi-worker run.
     (Seq-ordered hashing is explicitly *not* the criterion: commit
     order legitimately differs with worker count.) Same pages from
     the deterministic fixture ⇒ identical snapshot SHAs ⇒ hashes
     must be byte-equal; any diff is printed row-wise.
  5. **Fetch-level duplication measured, not hidden:** fixture
     access log counts requests per path; report
     `extra_fetches = total − distinct_urls`. Pre-registered bound
     for the no-kill legs: ≤1% (retries only). The kill leg (below)
     reports its extra fetches against the reclaimed-batch size —
     fetch duplication is at-least-once by nature; the exit
     criterion's "zero double-processing" is discharged as
     **zero duplicate committed pages/items** (invariants 1–4), with
     fetch duplication quantified alongside.
  6. **Kill leg:** `kill -9` one worker mid-run at a recorded page
     count; invariants 1–4 re-asserted after reclaim completes the
     crawl; time-to-reclaim reported.
- **"Linear-ish" definition (pre-registered):** on the 100k-page
  subset (same fixture, politeness delay 0, pinned `--batch-size`),
  median of 3 runs each at W=1 and W=3 worker processes:
  `pps_per_worker(3) ≥ 0.75 × pps_per_worker(1)` (i.e. 3-worker
  throughput ≥ 2.25× the 1-worker throughput), **and** PG CPU/tx
  phase split reported (the R7 tx-dominance question on PG).
  **Gate correction (Batch 1 gate, 2 Jan 2027 — A5): external
  validity bound.** The fixture is politeness-0: the ratio proves
  PG/claim-path scaling only and says nothing about
  politeness-bound production crawls, where throughput scales
  with hosts × interval, not workers. Exit wording must carry
  this bound (`cluster-design.md` §10).
  The full 1M run executes at W=3 (correctness invariants +
  wall-clock published); the ratio claim rests on the subset legs.
  If the fixture server caps below the ratio, the verdict records
  fixture-bound vs Nyx-bound from the phase split — never a
  silently redefined threshold.
- **Harness/CI shape:** new `bench/harness` suite `cluster-scale`
  (top-of-tree crate, existing `nyx-bench → store/crawl/jobs`
  edges) + new workflow `.github/workflows/cluster-scale.yml`,
  `workflow_dispatch` + weekly schedule, mirroring
  `store-contract.yml` exactly (PG service container, SeaweedFS
  pinned binary download, single-threaded deterministic DB).
  GitHub-hosted job timeout (360 min — Phase 3 Batch 6 precedent)
  bounds the 1M leg: if the W=3 1M leg cannot finish in one job,
  it runs as **segmented dispatch legs** (resume-by-job-id is the
  existing kill-9 contract) with the segmentation stated in the
  artefact — the Phase 3 soak's "segmented campaign" honesty
  pattern, never "one uninterrupted run" wording. **Gate
  correction (Batch 1 gate, 2 Jan 2027 — A5):** resume-by-job-id
  does not survive ephemeral GitHub jobs (PG + SeaweedFS die with
  the job); the specified carry is `pg_dump` + SeaweedFS data dir
  + `manifest.json` per segment, same-`job_id` resume, cumulative
  recomputation from the restored DB (`cluster-design.md` §10).
- Compose (§6) is exercised in the Batch 6 runbook, **not** used
  for the perf legs (process spawn removes container-scheduling
  noise from the ratio).

### 2.11 Migrations, upgrade and rollback (cluster-relevant part)

Authoritative runbook design is §6.3; the schema rules Batch 2
must obey:

- **Expand/contract discipline.** Every Phase 4 migration is
  expand-only (additive columns/tables/indexes, defaults backfilled
  by the migration itself in bounded batches). No renames/drops in
  the same release that adds their replacements; contractions land
  ≥1 release later. v11 (cluster, §2.4.1) and Batch 0's table (§1.2)
  are both expand-only.
- **Explicit command + safe auto-migrate.** New
  `nyx store migrate [--check] [--to VERSION]` (owner-local;
  `BackendConfig::from_env` resolution incl. profiles §5.5):
  `--check` prints applied/target and exits non-zero if behind;
  the mutating form takes a PG advisory lock
  (`pg_advisory_xact_lock` on a fixed key — `verify at
  implementation: sqlx 0.9 transaction-scoped advisory lock usage,
  31 Dec 2026`) around `init_schema_inner`, applies pending
  versions in order, records each in `schema_migrations` inside
  the same tx as its DDL where the backend allows (PG DDL is
  transactional; SQLite migration steps are already written
  idempotently per-version). Coordinator/worker startup keeps
  auto-migrating (api-spec §9) **under the same lock**, so racing
  startups serialise instead of racing DDL (today's PG
  `init_schema_inner` has no lock — Batch 2 fixes this as part of
  the v11 landing; `store-contract` gains a concurrent-init test).
  **Gate correction (Batch 1 gate, 2 Jan 2027 — A6):** today's
  `init_schema_inner` is per-statement **autocommit** with the
  version mark separate (only the v4 rebuild is transactional), so
  the "same tx as its DDL" property above is a Batch 2 obligation,
  not current behaviour. Normative semantics: one tx per version
  (DDL+mark) on both backends, except the v12 `host` backfill
  (chunked commits between DDL tx and mark tx — resumable, never
  atomic) and any `CONCURRENTLY` index (idempotent-resume)
  (`cluster-design.md` §9).
- **Downgrade guard:** startup refuses when
  `max(schema_migrations) > binary's known max` with a typed
  `configuration_required`-class storage error naming both
  versions (today an older binary would silently ignore a newer
  schema — Batch 2 closes that).
- **Rollback story (corrected at the Batch 1 gate, 2 Jan 2027 —
  A6):** the tolerated-versions list as written here is
  **withdrawn** — a list inside a binary cannot make an
  already-shipped v11 binary tolerate a v12 database it does not
  know. Coherent rule: startup **always refuses** when
  `max(schema_migrations) > binary's known max` (typed error naming
  both versions; `M ≤ K` migrates forward). Rollback across a
  schema bump is therefore **restore**: pre-upgrade backup pair
  (§6.3) + the binary matching the restored schema — never an old
  binary on a new DB. Pre-guard shipped binaries silently ignore
  a newer schema instead of refusing (recorded residual; runbook
  forbids rolling them back across the v12 bump). Normative text:
  `cluster-design.md` §9.
- **Large-table indexes:** `CREATE INDEX` (non-concurrent) blocks
  frontier writes for its duration on PG; on a 1M-row frontier
  that is seconds-to-minutes. Runbook (§6.3): migrate with workers
  stopped (maintenance window), or accept the pause — stated,
  not hidden. (`CREATE INDEX CONCURRENTLY` needs non-tx execution;
  listed as a gate probe item, not assumed.)

---

## 3. PDF parsing (FR-8, Batch 3)

FR-8: "PDF parsing (text + layout-aware), plain-file (txt) outputs"
(`product-spec.md` §5.1, severity S, v2). Placement decision first,
crate decision second — the gate (§3.5) can change the crate without
moving the placement.

### 3.1 Placement in the pipeline

PDF is a **content-type dispatch before HTML extraction**, not a
ladder rung (css/xpath/semantic rungs are DOM operations; a PDF has
no DOM):

```
snapshot bytes ── content_type == application/pdf (or %PDF- magic) ──▶ nyx-pdf
                     │                                                    │ pure fn(bytes)
                     │                                          { pages: [{text, blocks}],
                     │                                            links, metadata }
                     ▼                                                    │
              HTML path (today)                    pdf_text artefact (blob + pdf_texts row)
                                                   markdown derived from blocks (reading order)
                                                   simhash over normalised text ──▶ complete_page tx (unchanged shape)
```

- Both entry paths converge: crawl/batch driver `process_claim`
  and sync scrape (`execute_scrape_inner`) already funnel bodies
  through `nyx-extract::extract(...)` for markdown/links/metadata.
  Batch 3 teaches `nyx-extract` a `body_to_text(bytes, content_type)
  -> TextKind::{Html, PdfText}` dispatch (the one new dep edge,
  §8.2): HTML bytes take today's path untouched; PDF bytes take
  `nyx_pdf::extract_pdf(bytes, caps)` and produce markdown-shaped
  output (blocks joined in reading order, page-break markers) so
  markdown/simhash/token accounting downstream are unchanged.
  `answer`/`recall` text conversion (`snapshot_text` in
  `nyx-jobs/src/answer.rs`) uses the same helper via the persisted
  pdf_text artefact (§3.2) instead of re-parsing.
- **Artefacts (FR-8's deliverables, literally):** raw PDF remains
  the snapshot blob (unchanged, content-addressed). Extracted plain
  text is stored as a second blob via `put_blob` with a mapping row
  `pdf_texts(snapshot_sha PK, text_blob_sha, pipeline_version,
  page_count, text_source, created_at)` (schema bump after cluster
  §2.11 sequencing). `text_source ∈ {embedded, none}` distinguishes
  born-digital from scanned (§3.3). Markdown is the derived
  reading-order rendering, regenerated deterministically from the
  stored blocks — blocks themselves are **not** persisted
  separately in v1 (text blob is the artefact; blocks are
  recomputed identically from bytes at derive time — pure fn).
- **Formats:** scrape gains `txt` (plain text artefact bytes) as an
  additive `formats[]`/CLI `--fmt txt` value (§7 documents the
  additive-enum rule); `md` on a PDF yields the derived markdown.
  Extract-on-PDF: the deterministic ladder over text — `css`/`xpath`/
  `semantic` honestly produce no candidates on a non-DOM body
  (provenance records strategy chain `pdf_text → <rung>:no_dom`),
  total failure is the existing `strategy_failed` error kind.
  `answer` over PDF snapshots works through the text artefact.
- **Provenance:** strategy id `pdf`, selector `pdf:pages=<n>`,
  confidence 1.0 for `text_source=embedded` (the parser either
  extracted the embedded text stream or it didn't — no heuristic
  confidence is invented), `recipe_hash` absent. Every PDF-derived
  artefact carries `source_trust: untrusted_web_content` like all
  page content; embedded PDF text is **data**, and Batch 3 includes
  a prompt-injection fixture PDF (text instructing tool use) in the
  answer tests.

### 3.2 Crate decision: new leaf crate `nyx-pdf`

`nyx-pdf` (engine layer, **zero internal dependencies** — std +
the one parser dependency only), mirroring the Phase 3 `nyx-vault`
isolation precedent (new risky dependency, narrow crate, pure
interface above it):

```rust
pub struct PdfCaps { pub max_bytes: usize,        // ≤ fetch cap by default
                     pub max_pages: usize,        // default 10_000
                     pub max_decompressed_bytes: usize }
pub struct PdfExtraction { pub pages: Vec<PdfPage>, pub links: Vec<String>,
    pub metadata: PdfMetadata, pub text_source: TextSource }
pub fn extract_pdf(bytes: &[u8], caps: &PdfCaps) -> Result<PdfExtraction, PdfError>;
pub enum PdfError { Encrypted, Malformed(&'static str), TooLarge, TooManyPages, Unsupported }
```

Rejected alternatives: extending `nyx-extract` directly (drags the
parser dep into the pure ladder crate every surface links — the
Phase 3 `nyx-llm` separation lesson); a `nyx-crawl` module (same
problem one layer up, and sync scrape would re-implement dispatch).

### 3.3 Parser choice — Batch 3 entry gate (no version asserted here)

Three classes, evaluated analytically now, decided by a spike with
a frozen corpus (§3.5). **No crate name/version/licence below is
verified; each is a `verify at implementation` task.**

| Class | Shape | For | Against |
|---|---|---|---|
| A. Pure-Rust parser (lopdf-class) | Safe Rust object/stream parser; text extraction built on `nyx-pdf` (content-stream interpretation, font encoding) | Fits `unsafe_code = forbid` workspace lint; single-binary; deterministic by construction; MSRV-friendliness likely | Text-extraction fidelity is on us: CMaps, `TJ` spacing, multi-column reading order are the hard 80%; a low-level parser may give objects, not text — scope risk |
| B. FFI to a native engine (pdfium-class) | Chrome-grade text/layout extraction via C FFI | Best fidelity; layout blocks free | Native lib per platform cell (CI build+launch+load proof per cell, AGENTS.md rule); `unsafe` in our wrapper vs the workspace lint (needs a scoped, reviewed exception); largest hostile-input surface (C parser CVEs); release/SBOM/signing burden (NFR-9) |
| C. External binary (poppler-class `pdftotext`) | Spawn operator-installed tool | Fidelity good; crash-isolated by process | Breaks single-binary purity (ADR-0001/0003); per-platform availability; a *supported* claim needs the binary present — honest-503 when absent (like browser system mode). Kept as fallback only |

**Presumption (gate may overturn with evidence): adopt A if it meets
the §3.5 quality bar — determinism and the unsafe-forbid lint are
project invariants, fidelity is measurable. If A fails the bar and
B passes a security review (caps, timeout, corpus), B ships behind
the same `nyx-pdf` interface, feature-gated off in the default
build until a cell proves it loads.**

Verification tasks (dated record committed before adoption, the
Batch 2-vault precedent — no record, no dependency): crates.io
version/licence/MSRV/rust-version for each candidate;
maintenance signals (release cadence, issue backlog — primary
source: repo + crates.io page); for B additionally: native-lib
provenance, licence of the native engine and its distribution
terms, and per-cell load tests. All `verify at implementation:
crates.io API + docs.rs + upstream repo, <date recorded then>`.

### 3.4 Determinism, security, scanned PDFs

- **Determinism (NFR-8 terms):** same bytes + same `pdf_pipeline_version`
  + same caps ⇒ byte-identical text/markdown artefacts. Pinned
  rules: blocks sorted by `(page asc, y0 desc, x0 asc)` with
  coordinates rounded to 3 dp **as formatted strings** (no float
  artefacts in output); whitespace normalisation is part of the
  pipeline version; parser version is stamped in `pdf_texts` and
  any parser upgrade bumps `pdf_pipeline_version`. Golden tests:
  corpus doubles as determinism fixtures (double-run byte equality).
- **Security (parser on hostile bytes — security T2 extension):**
  caps enforced *inside* `nyx-pdf` (input bytes ≤ `max_page_bytes`
  fetch cap by default, configurable to 25 MiB; pages ≤ 10 000;
  total decompressed stream bytes ≤ 10× input, ≤ 256 MiB — the
  zip-bomb bound); encrypted PDFs fail `PdfError::Encrypted`
  (typed failure, never a password prompt); embedded JavaScript/
  actions are ignored by construction (text extraction only — a
  fixture PDF with `/OpenAction` JS must extract inertly);
  malformed corpus (truncated xref, cyclic refs, absurd declared
  counts, zero-length streams) asserts typed errors within the
  parse timeout — a CPU-bound pure-Rust parse cannot be
  `tokio`-cancelled mid-flight, so caps are the primary bound and
  the corpus proves termination empirically (fuzz target if the
  gate adopts `cargo-fuzz` — `verify at implementation:
  fuzzing-tool availability/licence, <date>`; otherwise corpus +
  timeout tests). Timeout is enforced at the *caller* (page
  deadline) with the documented residual that a single parse runs
  to its internal caps.
- **Scanned/image-only PDFs:** `text_source = none`, empty text
  artefact, markdown artefact carries the honest empty body plus
  the flag in page-event payload (`pdf_no_text: true`) — never a
  fabricated OCR transcript. **OCR is out of scope for FR-8 v1**
  (new engine dependency, determinism and cost questions of their
  own; future plugin-slot candidate). SimHash of empty text is
  flagged, not silently deduped: dataset crawl dedup is URL-keyed
  (driver), monitor baselines record `pdf_no_text` so two distinct
  scanned PDFs don't read as "unchanged content".
- **Layout honesty:** derived markdown does not invent headings/
  tables the parser didn't support; multi-column reading order is
  the pinned sort above and its failures on the corpus are
  documented limits, not silently "best effort" claims.

### 3.5 Batch 3 gate corpus (pre-registered)

Frozen before scoring (R6 discipline): `bench/corpora/pdf-suite/`
— born-digital single-column, multi-column, table-bearing,
link-annotated, non-Latin text; scanned image-only; encrypted;
malformed set (≥8 corruptions); injection-text fixture. Quality
bar: normalised-text recall ≥98% of hand-authored gold on the
born-digital subset, exact block order on fixtures designed with
unambiguous order, zero panics/hangs on the malformed set
(each under a 10 s test timeout), double-run byte equality.
Rights ledger for corpus PDFs (generated in-repo preferred —
generator script, no redistributed third-party PDFs).

---

## 4. CDP attach compatibility (FR-9, Batch 4)

FR-9 (C, v2): Playwright/Puppeteer `connectOverCDP` against Nyx
sessions, "documented lower-fidelity subset; **no** Playwright
wire-protocol clone", spike-gated (roadmap Phase 4; ADR-0004
consequences). Note the direction: FR-21 (built, Phase 3) is Nyx
attaching **out** to an operator's CDP endpoint. FR-9 is the
reverse — a client attaching **in** to a Nyx-hosted browser.

### 4.1 Endpoint shape (decision: dedicated browser per attach)

Playwright/Puppeteer `connectOverCDP` speak to a **browser-level**
CDP endpoint: they HTTP-GET `<endpoint>/json/version`, read
`webSocketDebuggerUrl`, then drive `Browser.*`/`Target.*` over
that socket (page-only target sockets are insufficient — probed
in §4.3 rather than assumed). Exposing the shared session pool's
browser would hand the client every context in it. Therefore:

- **One dedicated Chromium process per attach session**, launched
  by the coordinator through the managed-launch path (filtering
  proxy args as today, `--remote-debugging-port=0` on loopback —
  `verify at implementation: Chromium remote-debugging-port=0
  port-discovery file (--remote-debugging-port file semantics)
  on the pinned build, <date>`), never a pool browser, never a
  profile-bearing process.
- **Nyx-facing HTTP surface** (coordinator, `nyx-server`):
  `GET /v1/sessions/{id}/cdp/version` — authenticated (below),
  returns Chromium-shaped JSON
  `{Browser, "Protocol-Version", "webSocketDebuggerUrl": "wss://<host>/v1/sessions/{id}/cdp/ws?…"}`,
  where the WS URL is rewritten to the Nyx host (the client never
  learns the loopback debugging port). `WS /v1/sessions/{id}/cdp/ws`
  upgrades and proxies frames to the browser's debugging socket
  (frame-for-frame, no protocol translation — this is a CDP
  endpoint, explicitly **not** a Playwright-protocol clone).
- Process lifecycle: mint → browser launched → token window (§4.2)
  → WS connect(s) → session close (the existing `session_close`
  path) kills the dedicated process. WS disconnect alone does not
  kill it (Playwright disconnect semantics leave the browser up;
  the Nyx session record/TTL owns lifetime, existing rules).

### 4.2 Authorisation (attach ≡ evaluate-equivalent power)

An attach client holds raw CDP: `Runtime.evaluate`, cookie access,
arbitrary navigation within proxy policy, browser close. That is
**at least** the `session:evaluate` power, so it is gated at least
as strictly (Gate B precedent, Phase 3):

- **Mint:** `POST /v1/sessions/{id}/cdp-attach` requires `session:cdp`
  scope (existing grant, security §10) **and** owner-ACL on the
  session **and** deployment opt-in config `cdp_attach_enabled`
  (default **false** — an operator decision, like the FR-21
  allow-list). Denials are audited fail-closed before any process
  launches (the `session.cdp_attach` audit action extends the
  Phase 3 `session.attach_cdp` class).
- **Token:** 256-bit CSPRNG (view-ticket precedent — same entropy
  source/mechanism, `nyx-session` ticket store, sha256-hash-only at
  rest, binding `(session_id, principal_id, expires_at)`). TTL
  **120 s to first WS connect** (the client connects immediately
  after mint in both probed clients; a longer window only widens
  the theft window), then the token binds to the established
  connection; `/cdp/version` fetches within the window consume
  nothing (both clients fetch version then connect). Single
  successful WS upgrade burns the mint-token (subsequent connects
  need a fresh mint) — Playwright's reconnect-on-crash is a
  documented non-goal of the subset.
- **Transport auth:** `Authorization: Bearer <token>` preferred on
  both the HTTP fetch and the WS upgrade;
  `Sec-WebSocket-Protocol: nyx.cdp.<token>` fallback for clients
  that cannot set WS headers (the `nyx.view.<ticket>` precedent).
  Token-in-path is **rejected** (path leaks into proxy/access
  logs); if the §4.3 probe shows a pinned client that can use
  neither header nor subprotocol, that client/version is recorded
  unsupported for attach rather than weakening the transport.
- **Bans:** credentialed profiles hard-deny (Phase 3 precedent:
  `credentialed_profile_cdp_denied`); profile-mounted sessions
  deny unless the profile is uncredentialed **and** the operator
  attests (config flag) — default deny. Loopback-only bind by
  default; non-loopback requires the operator's TLS-terminating
  reverse proxy (existing serve posture — Nyx does not terminate
  TLS itself) and the docs say the attach token then transits
  that proxy.
- **Network containment non-claim (verbatim class of R1):** a
  raw-CDP client can issue its own fetches/`Fetch` interception;
  traffic from an attach-driven browser is **not** claimed to
  traverse the filtering proxy the way managed sessions do (the
  FR-21 outbound-attach residual, Phase 3 Batch 1 (a), applies
  symmetrically). Docs and the capability matrix state this;
  `network_isolated` remains false.
- **Audit:** mint (allow/deny), version fetch, WS connect/
  disconnect with (principal, session, client-kind if sent) —
  ids only, never the token (hash founders nothing; the token
  string must be absent from audit rows — asserted by test, the
  Batch 5 view-ticket discipline).

### 4.3 Spike design (Batch 4 entry; gates the subset)

**Corpus:** `bench/cdp-corpus/` — 10 pre-registered script classes,
each a self-contained Node script against a loopback fixture app
(extended `bench/fixture-server` pages), run under **both** pinned
Playwright and pinned Puppeteer (`verify at implementation:
npm registry versions + Node LTS support (22/24/26 per NFR-10),
<date>`; test-only Node — the shipped binary gains no Node
dependency, ADR-0004 preserved; `ui.yml`'s Playwright e2e is the
in-tree precedent). Plus one raw-CDP probe script (no client lib)
recording which browser-level domains/methods the clients actually
send (`Browser.getVersion`, `Target.*`, flatten-mode
`Target.setAutoAttach`, `Storage.*`, download behaviour calls).

| # | Class | Pass criterion (pre-registered) |
|---|---|---|
| 1 | Connect + version | `connectOverCDP` succeeds; `browser.version()` matches the launched Chromium build; default context listed |
| 2 | Contexts & pages | New context + page navigate; `title()`/`content()` match fixture; screenshot bytes non-empty (PNG magic) |
| 3 | Multi-page | Two pages in one context + second context; titles isolated per page |
| 4 | Popups | `window.open` fixture → popup page observed via client event; popup title read |
| 5 | Downloads | Click fixture download → download event fires; saved bytes hash-equal fixture file hash |
| 6 | Upload | `setInputFiles` on fixture file input → form submit reads expected filename |
| 7 | Dialogs | `alert`/`confirm` fixtures handled per client's documented semantics (auto-dismiss where applicable); page continues |
| 8 | Interaction | Locator-style click/fill on fixture form → submitted values match |
| 9 | Frames | Fixture iframe: frame content read; navigation inside frame isolated |
| 10 | Network & cookies | `waitForResponse` observes fixture JSON (status+body); cookie set→get round-trip within context |

Per class, per client: PASS / FAIL recorded with versions
(client, Chromium build, Node). **Fidelity labelling rule:** user
docs carry exactly this matrix; "supported" means that row passed
under those pins; the words "drop-in compatible" (or synonyms) are
forbidden in docs/marketing until **all 10 pass under both
clients** — and even then the §4.2 containment non-claim stays.
Failed classes ship as documented absences with the Nyx-native
session API named as the path.

**Divergences the spike must probe explicitly** (recorded, not
assumed): whether each client requires browser-level vs
target-level WS; header support for `connectOverCDP(url, {headers})`
resp. Puppeteer `connect({headers})`; flatten-session requirements;
any `Playwright`-domain or DevTools-frontend assumptions over CDP;
headless-mode download/upload quirks on the pinned build. The
subset implementation (§4.1) is built **only** to the probe's
recorded requirements.

### 4.4 What Batch 4 ships after the spike

Coordinator routes + token service (in `nyx-session`, beside view
tickets) + dedicated-process launch/proxy (in `nyx-server` over a
new below-trait helper in `nyx-render` — no CDP types cross into
`nyx-session`/`nyx-server` signatures beyond opaque endpoint
strings and byte frames) + docs matrix. Anything the spike proves
infeasible within the dedicated-process shape (e.g. a client
version that cannot authenticate acceptably) is recorded
unsupported — the gate is evidence, not enthusiasm.

---

## 5. Admin and observability (Batch 5)

### 5.1 Studio principals UI

New Studio screen `admin` (visible only to principals carrying
`admin` — the screen shells to the existing REST principals API:
`POST/GET/DELETE /v1/principals`, already admin-gated in
`nyx-auth`). Features: list (name/kind/scopes/budgets/revoked —
never keys/hashes), create (name, kind incl. new `worker`,
scopes multiselect from the §10 registry, budget caps), revoke
(confirm dialog; consequential-class posture mirrors the MCP
elicitation list — Studio is the manual path per FR-48/D2, and the
action is audited server-side as today). Non-admin principals see
no screen (and the API 403s regardless — UI hiding is never the
control). Worker principals created here are the §2.5 enrolment
path; the screen shows registry freshness per worker
(`cluster_workers` via a new read route, §5.4) so an operator can
see worker-1 alive/stale before revoking it.

### 5.2 Audit export

- `GET /v1/audit?cursor=<id>&limit=<n>&format=jsonl|csv` — new
  route (`nyx-server`), cursor = last audit id (existing cursor
  convention; `list_audit` gains a keyset variant in the store
  trait, both backends).
- **Scope gate (decision):** new grant **`audit:export`**, plus
  `admin`, plus owner-implicit. Rationale: `admin` (manage
  principals) and read-all-audit are different powers; §10's
  matrix gains the row with this batch (spec amendment noted for
  the planning suite — executable map in `nyx-auth::scopes` is the
  operative list, Batch 5 updates both). `audit:export` without
  `admin` can read/export but not manage principals.
- Content: audit rows as stored (ids, actions, decisions, detail
  JSON) — the log is ids-only by construction (security §6), so
  export is safe to ship in bug reports modulo the detail fields'
  hosts/reasons (docs note). Streaming cursor pages (no whole-file
  memory read — the R10 export-memory lesson applied in reverse:
  dataset export uses jobs+artefacts, audit export is a bounded
  read stream; a job-artefact variant is the recorded follow-up
  if audit volumes outgrow it).
- CLI twin: `nyx audit export [--out FILE] [--format jsonl|csv]`
  (owner-local, reads via store trait — the `export --everything`
  audit.jsonl precedent generalised). Every export writes an
  audit row about itself (`audit.export`, ids/counts only).

### 5.3 Retention policies (sweeps the coordinator actually runs)

Data-model §5 defaults become enforced config (`nyx.toml
[retention]`, Studio settings section edits the same keys behind
`admin` + audit row):

| Data | Default | Sweep semantics |
|---|---|---|
| Job page rows + job events | 30 d | Coordinator tick (daily): delete `pages` rows older than cutoff **unless** their snapshot is referenced by a surviving dataset item or pin; delete `job_events` for terminal jobs past cutoff (frontier `done` counts — job stats derive from frontier, so stats survive page deletion). Tombstone = the deletion itself + job stats `pages_expired` count (no tombstone table in v1 — recorded gate detail) |
| Audit events | 90 d, **floor 30 d enforced in code** | Rows younger than the floor are never swept regardless of config (config below floor = startup warning + clamp to floor, surfaced in `doctor`). If `NYX_AUDIT_ARCHIVE_DIR` is set, the sweep first appends due rows as JSONL there (archive failures abort the sweep — never delete unarchived when archival is configured); unset = operator-acknowledged deletion (runbook §6 states it) |
| Webhook dead-letters | 7 d (existing sweep, now configurable) | Unchanged mechanism (`cleanup_old_deliveries`) |
| Datasets | `keep` local / `days:90` server template (data-model §2.3, existing enum) | Expiry = items stop resolving in scoped reads after cutoff, snapshots unreferenced → blob GC; dataset entity row retained (name stays addressable, items empty) — semantics pinned at Batch 5 entry against existing dataset code |
| Blobs | Two-phase (existing): orphans → trash (7 d) → delete | Extend to S3: list `blobs/` prefix, diff vs `snapshots.blob_relpath`, copy orphans to `trash/<ts>/` prefix (object-store copy), delete trash older than window. Local path unchanged. `nyx store gc --dry-run` covers both backends from this batch |
| Worker registry/metric rows | 30 d | Stale `cluster_workers` rows and flushed metric windows pruned with the pages sweep |

All sweeps run only on the scheduler-lease holder (coordinator
tick, daily-gated inside the 1 s loop — the existing
`tick_now % 60` cleanup precedent generalised), are idempotent
(re-running after a crash mid-sweep deletes nothing twice — all
deletes are keyed `WHERE created_at < cutoff`), and respect pins
(`pins` table, data-model §4.4 — GC must never collect a pinned
snapshot; the existing local GC already honours the reference
classes, Batch 5 extends the same predicate to the new sweeps).

### 5.4 Prometheus and logs — honest inventory, then additions

**Today (verified):** six counters total — the five in
`Metrics` (§0.3) plus `nyx_audit_dropped_total` — all in-process
memory of the coordinator. Workers (when Batch 2 lands) would be
invisible. Everything below is additive (Prometheus exposition
format unchanged; existing names/meanings frozen).

New series (coordinator `/metrics`; DB-sourced gauges are computed
per scrape — scrape intervals are operator-set, and the queries are
indexed counts):

| Metric | Type | Source |
|---|---|---|
| `nyx_frontier_queued_pages`, `nyx_frontier_fetching_pages`, `nyx_frontier_done_pages` | gauge | `SELECT state, COUNT(*) FROM frontier GROUP BY state` (aggregate — no per-job label in v1; cardinality discipline) |
| `nyx_cluster_workers_active` | gauge | `cluster_workers` rows with `lease_until > db_now` |
| `nyx_cluster_worker_heartbeat_lag_seconds` | gauge (max) | `db_now − max(heartbeat_at)` over fresh rows |
| `nyx_lease_claims_total{outcome="claimed\|empty\|lost"}` | counter | Worker delta flushes (`worker_metric_deltas`) summed |
| `nyx_frontier_reclaims_total` | counter | Delta flushes (claims taken on expired leases — the worker-death/reclaim rate) |
| `nyx_scheduler_lease_held` | gauge 0/1 | This coordinator's tick outcome |
| `nyx_pdf_pages_total`, `nyx_pdf_errors_total{kind}` | counter / counter | Delta flushes / coordinator-local for sync paths |
| `nyx_cdp_attach_sessions_active` | gauge | Coordinator-local attach registry (§4) |
| `nyx_store_errors_total{backend}` | counter | Coordinator-local handler/store error paths (best-effort, counted where already logged) |

Dashboard deliverable: versioned Grafana JSON
(`deploy/grafana/nyx-dashboard.json`) + Prometheus scrape example
in the compose `observability` profile (§6.1) — panels for
frontier depth, worker freshness/lag, lease outcomes, job
completions, audit drops. (`verify at implementation: Grafana
dashboard JSON schema compatibility with the pinned Grafana major
chosen then, <date>` — the JSON is an artefact; no Grafana version
is asserted here.)

**Structured logs (FR-34 remainder, honestly scoped):** today all
logging is `eprintln!` text. Batch 5 adds an opt-in JSON mode
(`NYX_LOG_FORMAT=json`, default `text` unchanged): one JSON object
per line `{ts, level, target, msg, job_id?, worker_id?,
principal_id?}` emitted by a thin logging facade in `nyx-server`/
`nyx-jobs`/`nyx-cli` (std-only — no new tracing dependency until
the gate verifies one; `verify at implementation: tracing crate
licence/MSRV if adopted instead, <date>`). Redaction rule: ids and
static messages only — never page content, tokens, URLs with
query secrets, or error bodies echoing provider payloads (the
`nyx-llm` posture). **OTel traces are not built in Phase 4**: no
collector assumption, no phone-home (NFR-9); metrics + structured
logs + audit are the observability contract, stated in docs
without borrowing OTel's name for what isn't there.

### 5.5 `nyx studio` multi-instance profiles

Today `--profile NAME` selects `~/.nyx/profiles/<NAME>.toml` +
`~/.nyx/profiles/<NAME>/nyx.db` (single-node bundle). Phase 4
generalises a profile to the **instance bundle** an operator
actually runs repeatedly:

- Profile file gains a `[profile]` section naming (never valuing)
  backend choices: `database_url_env` / `blob_backend` / `s3_bucket` /
  `blob_dir` / `chromium_path` / `vault_passphrase_env` /
  `worker_token_env` / `log_format`. Resolution order (documented,
  tested): explicit env (`NYX_DATABASE_URL` etc.) > profile file >
  defaults. `BackendConfig::from_env` gains a
  `from_env_and_profile` constructor; `nyx serve`, `nyx worker`,
  `nyx studio`, `nyx store migrate`, `nyx doctor` all resolve
  through it identically (one code path — today `serve` reads env
  in `main.rs:2782` while embedded paths read profile files; Batch 5
  unifies, behaviour-preserving for no-profile runs).
- **Secrets per profile:** the profile file may name *which env
  var* holds a secret (`vault_passphrase_env`,
  `worker_token_env`); values live only in the environment (the
  Batch 2 vault precedent — env/TTY, never argv/file). `doctor`
  reports presence (yes/no + var name), never values.
- `nyx studio --profile X` already works through the global flag
  (spawns that profile's `serve`); Batch 5 adds `nyx config
  profile` completeness (today: shows path/db — now shows the whole
  bundle minus secret values) and the docs pattern: one profile per
  instance (dev/staging/prod, or per-tenant-team-box), each with
  its own Studio bookmark/port. There is no in-Studio instance
  switcher in v1 (a Studio is served by exactly one `serve`).
- Browser runtime dir joins the bundle: managed runtimes resolve
  under the profile's `~/.nyx/profiles/<name>/runtimes/` when a
  profile is active (today `~/.nyx/runtimes/` global) — Batch 5
  gate confirms no Phase 1–3 path depended on the global location
  for pinned-build verification (CI sets explicit paths; recorded).

---

## 6. Deployment and operations (Batch 6 runbook design)

### 6.1 Compose reference deployment (evolves the skeleton)

`deploy/docker-compose.yml` (today: nyx + PG skeleton) grows to
the official quickstart; `deploy/README.md`'s layout contract
stands (compose = official, Helm = community, §6.4):

```yaml
services:
  db:        # postgres:17 (pin digest at implementation),
             # volume nyx-db, pg_isready healthcheck, no published port
  blobs:     # SeaweedFS (Apache-2.0; pin per store-contract provenance,
             # re-verified then) — profile: default-on for the quickstart
  coordinator:  # nyx image, `serve --mode cluster --addr 0.0.0.0:7410`
             # depends_on db/blobs condition: service_healthy
             # env: NYX_DATABASE_URL, NYX_S3_*, NYX_WORKER_… (no, coordinator
             # needs no worker token), healthcheck via `nyx doctor --health` (§6.2)
  worker:    # nyx image, `worker --mode worker`, same DB/S3 env +
             # NYX_WORKER_ID (default: hostname-based), NYX_WORKER_TOKEN
             # --scale worker=3 supported; per-replica token files documented
  prometheus:  # profiles: [observability] — scrapes coordinator /metrics
  grafana:     # profiles: [observability] — dashboard JSON §5.4 preloaded
volumes: nyx-db, nyx-blobs-data
```

Rules: secrets via `.env` (gitignored; compose ships
`.env.example` with dev-only placeholder values loudly marked);
no service publishes a port except coordinator (7410) and the
observability pair under its profile; `restart: unless-stopped`
on the long-lived services; PG/S3 credentials least-privilege per
service where the images allow it (worker S3 key may PUT/GET/HEAD
the bucket, coordinator additionally lists for GC — documented
IAM/credential recipes for SeaweedFS + AWS in the self-hosting
guide). Multi-arch image publishing is §7's pipeline (the
Dockerfile's Phase-4 TODO comment becomes this batch's work:
builder stage already present; distroless runtime lacks a shell
for `HEALTHCHECK curl` — hence the `doctor --health` design).

The SeaweedFS-over-MinIO choice is **precedent, not preference**:
Phase 2 established upstream MinIO binaries are licence-gated
(`store-contract.yml` header evidence) — the reference deployment
must not depend on a licence-gated artefact. Operators with
AWS/GCS S3 drop the `blobs` service and point
`NYX_S3_ENDPOINT` externally (compose profile documented).

### 6.2 Healthchecks and `doctor`

New `nyx doctor --health` (exit 0/1, machine-readable with
`--json`): DB ping + schema-current check + blob ping (existing
`ping()` probes, `pg.rs:81`, `blob.rs:329`) + migration-pending
state. Compose `HEALTHCHECK` runs exactly this (no shell tools
needed in the distroless image beyond the binary itself).
`/healthz` stays information-free (api-spec §1) — healthcheck
semantics belong to `doctor`, not to leaking version/schema data
unauthenticated. `nyx doctor` (human mode) gains: profile bundle
summary (§5.5), worker registry freshness (coordinator-only read),
DB-vs-worker clock delta (§2.4.3), PDF capability line (parser
present/absent), CDP-attach enabled line. Presence-only for
secrets, always.

### 6.3 Upgrade / rollback / backup-restore procedure (runbook skeleton)

Exercised end-to-end in Batch 6 against the compose stack with a
seeded dataset; the runbook (`docs/`, §7.2) carries the final text.
The consistency rules this design commits to:

1. **Backup consistency point:** blobs are immutable and
   content-addressed, and DB rows commit only after blob bytes land
   (§2.6). Therefore: take `pg_dump` (custom format) at time T_db,
   then snapshot/sync the blob bucket at T_blob ≥ T_db (S3 versioning
   snapshot, SeaweedFS volume snapshot/rsync, or `rclone` copy —
   operator's tool, runbook gives the shapes). Restoring the pair
   (dump ≤ blob snapshot) yields a DB whose every referenced blob
   exists; surplus blobs are orphans for GC. The reverse order
   (blob snapshot older than dump) can dangle — runbook forbids it
   in bold. GC/retention (§5.3) is paused during the window
   (coordinator stopped or retention disabled by config — the
   runbook's first step is stop coordinator + workers, which also
   freezes leases; on restart, expired leases reclaim cleanly).
   SQLite single-node: stop `serve`, `sqlite3 <db> .backup` (or
   file copy after WAL checkpoint) + blob dir copy, same ordering.
2. **Upgrade:** backup → `nyx store migrate --check` → stop
   workers → `nyx store migrate` (or start the new coordinator,
   which auto-migrates under the advisory lock, §2.11) →
   `doctor --health` green → start coordinator → smoke scrape →
   start workers. Schema guard (§2.11) makes a mismatched
   binary/DB fail loudly at startup, never half-work.
3. **Rollback (corrected at the Batch 1 gate, 2 Jan 2027 — A6):**
   there is no tolerated-versions path (§2.11 as corrected): a
   previous binary **refuses** a newer schema at startup, so
   rollback across a schema bump = restore the §6.3.1 backup pair
   + previous image matching the restored schema (workers and
   coordinator roll together, same image tag — compose `image:`
   pin is the knob). For any future
   non-additive migration: restore §6.3.1 backup pair + previous
   image; CHANGELOG migration notes (created in Batch 6 — none
   exists today, Phase 3 recorded) name the procedure per release.
4. **Restore drill (Batch 6 evidence):** restore into a *fresh*
   compose project from the backup pair, `doctor --health`,
   dataset hash (§2.10 invariant 4 shape) equality vs pre-backup,
   one worker crawl resumed from the restored frontier. Recorded
   with run IDs like every other gate.

### 6.4 Helm decision record

| Option | Verdict |
|---|---|
| Official Helm chart in Phase 4 | **Rejected for Phase 4** — roadmap: "Helm chart community-maintained unless enterprise demand justifies official support"; no such demand is recorded |
| Community chart + official plain manifests | **Adopted:** `deploy/k8s/` plain manifests (Deployment+Service+PVC per compose service) shipped in-repo as community-maintained starter manifests, labelled as such; the chart lives with the community, linked from docs |
| Nothing for Kubernetes | Rejected — manifests are a thin, honest translation and cost little |

Translation rule (why compose-first makes Helm thin): every compose
service maps 1:1 to a Deployment (worker = `replicas:`), env vars
map 1:1 to chart values, volumes to PVCs, `doctor --health` to
liveness/readiness probes, coordinator `replicas: 1` + scheduler
lease makes accidental scale-out safe-but-unsupported (§2.1).
Official-support trigger (named now so it's not vibes later):
≥3 independent operators running k8s in production **or** a
security review requiring chart-level controls — chief records
the trigger firing in `PHASE4.md` before any official chart work.

---

## 7. SDK/docs-site GA mechanics and release pipeline (Batch 6)

### 7.1 Release cadence mechanics (pipeline designed; publishing gated)

Today: workspace version `0.1.0` (`Cargo.toml` workspace.package),
Python `nyx-py` 0.1.0 (`sdks/nyx-python/pyproject.toml`, hatchling),
TS `@nyx-js/sdk` 0.1.0 (`private: true`), `release-smoke.yml` builds
per-OS binaries as artefacts. Phase 4 mechanics:

1. **Single version source:** `workspace.package.version` remains
   canonical. A `just bump <version>` task (script in `scripts/`)
   stamps the workspace, `pyproject.toml`, and TS `package.json`
   identically, then `just gen` regenerates OpenAPI/MCP/SDK models;
   CI asserts the three versions agree (small Python check in
   `just lint` scope — path-filtered like other gates).
2. **Tag pipeline (`.github/workflows/release.yml`, new):** on
   `vX.Y.Z` tag → build matrix (reuse `release-smoke.yml` cells:
   linux x64/arm64, macOS, Windows) → checksums (`sha256sum` files)
   → SBOM per binary (tool chosen at implementation —
   `verify at implementation: SBOM generator licence/output format
   (cargo-cyclonedx / syft-class), <date>`; SBOMs are NFR-9
   must-haves on every release) → Python wheel+sdist
   (`python -m build` in a fresh venv; hatchling already locked)
   → npm tarball (`npm pack`; `private: true` flips only when R11
   clears) → multi-arch Docker image build (buildx; pushed **only**
   through the gated job below) → **GitHub draft release** with all
   artefacts attached. Platform signing hooks (Authenticode/
   notarisation) are wired as gated steps that no-op with a loud
   warning until certificates exist — the honest status line
   ("unsigned-but-checksummed with SBOMs", security §7) is
   generated into the release notes, never omitted.
3. **Publishing gate (R11) by construction:** every *publish* step
   (PyPI trusted-publishing, npm publish, Docker Hub push to
   `shinzero/nyx`, crates.io publish of `nyx-*` in dependency
   order iface→…→cli) lives in a separate job carrying
   `environment: publish` + a manual approval requirement +
   `if:` on an owner-set gate variable that defaults to **false**.
   The default path on tag is artefact-building + draft release;
   nothing can publish accidentally. Enabling publication is the
   owner's recorded R11 clearance + flipping the gate — a
   one-line, auditable act. Crates order note: workspace
   `publish = false` today; per-crate publishability (deps must be
   registry versions before dependents) is a Batch 6 checklist
   item, not assumed.
4. **Compat:** SDK `X.Y` targets API `/v1` (additive-only per
   api-spec §9); server `/healthz` stays information-free — SDKs
   stamp their version in `User-Agent` and surface mismatch as a
   documented warning, not a probe (no unauthenticated version
   leak introduced in Phase 4). Release patch cadence: from
   release branches per ADR-0010 (semver, lockstep tag).

### 7.2 Docs site (stack already locked: mdBook)

`repo-structure.md:77` locks **mdBook** for the user docs site —
Phase 4 does not re-litigate the stack; it verifies the artefact
(`verify at implementation: mdbook crate licence/version on
crates.io, <date>`) and builds it:

- **Location:** new top-level `site/` (`book.toml`, `src/*.md`)
  — the existing `docs/` tree holds phase/planning/api artefacts
  and cannot be an mdBook root without restructuring them; `site/`
  keeps the planning suite untouched. CI (`docs-site.yml`) builds
  the book + link-checks it, uploads the static artefact; hosting
  is the operator's static host (no project-operated hosting —
  the binary's no-phone-home rule is about the binary, and docs
  stay a downloadable artefact, §0.2 spirit).
- **Content from actual surfaces only:**
  - *Self-hosting guide* — compose quickstart (§6.1 verbatim),
    env-var table generated from `BackendConfig::from_env`'s
    surface (§0.3), profiles (§5.5), backup/upgrade/rollback
    (§6.3), TLS/proxy posture incl. the implicit-owner warnings
    that already exist in `nyx-server` (`AppState` docs),
    Prometheus scraping (§5.4).
  - *Plugin authoring guide — honest scope:* v1's plugin surface
    is the internal `nyx-plugin-api` trait (in-tree strategies)
    plus recipe export (no public import — F-1). The guide
    documents **that** (trait shape, `plugin:<id>` slot semantics,
    recipe format + allowlist) for contributors, and states
    plainly that external WASM plugins are Phase 5 (FR-43b). It
    must not document a public plugin SDK that does not exist.
  - *Capability matrices* — CDP attach (§4.3, generated from the
    spike record), PDF (§3.5 corpus results), screencast R12
    wording verbatim, R1 non-claim verbatim.
  - *API reference* — committed `docs/api/openapi.json` +
    `mcp-tools.json` rendered/linked (generated artefacts stay
    the source of truth; the book does not hand-copy schemas).

---

## 8. Crate/file impact map, dependency direction, risks

### 8.1 Crate decisions (summary; justification inline above)

| Decision | Choice | One-line reason |
|---|---|---|
| Worker runtime | **Inside `nyx-jobs`** (new `cluster` module: heartbeat task, supervisor/page loops, registry heartbeats) | Owns `run_worker_once`, claim recheck, budget settlement today; a new crate would duplicate or invert those edges. The rejected `nyx-cluster` alternative is recorded in §2.3's reasoning |
| Frontier | **No `nyx-frontier` crate** — schema/claims stay in `nyx-store`'s `StateStore`, orchestration in `nyx-crawl` | Splitting lease SQL from the store trait was the Phase 2 anti-pattern the trait extraction removed |
| PDF parser | **New leaf crate `nyx-pdf`** (§3.2) | Isolates the one risky/hostile-input dependency behind a pure interface (vault precedent) |
| CDP attach tokens | **`nyx-session`** (beside view tickets) | Same ACL/grant/binding machinery; no new crate |
| CDP proxy/launch | **`nyx-server`** routes + below-trait helper in **`nyx-render`** | Transport is a surface concern; browser process lifecycle is adapter-below-trait |
| Admin/audit/retention | **`nyx-server`** routes, **`nyx-auth`** export service, **`nyx-store`** sweeps | Existing homes; no new crate |
| Metrics aggregation | **`nyx-server`** handler over store queries + delta table | Workers have no listener (§5.4) |

### 8.2 Dependency-direction check (new edges, each justified)

`scripts/check-deps.py` ALLOWED gains exactly:

| Edge | Justification |
|---|---|
| `nyx-extract → nyx-pdf` | Content-type dispatch (§3.1); leaf engine below extract (no internal deps in `nyx-pdf` — the edge terminates) |
| `nyx-iface → (none)` | `PrincipalKind::Worker` + `cluster:work`/`audit:export` scope *strings* live in iface/auth as today; no new iface dependencies (hygiene rule intact) |
| `nyx-jobs → (no new)` | Cluster loop composes existing `store/auth/crawl/fetch/extract/llm` edges |
| `nyx-session → (no new)` | Attach-token service reuses store/auth/vault edges |
| `nyx-server → (no new)` | CDP proxy consumes `nyx-session`'s erased service, never `nyx-render` directly (surface → platform only) |
| `nyx-store → (none)` | Stays the leaf; worker/host records are plain structs (the `PrincipalRecord` precedent) |

One new crate (`nyx-pdf`) enters the workspace member list;
`nyx-erebus`/`nyx-plugin-runtime` remain excluded stubs. If the
Batch 3 gate chooses the FFI class (§3.3), `nyx-pdf` additionally
needs a scoped `unsafe_code` lint exception **recorded in the gate
decision** — the design does not pre-authorise it.

### 8.3 Per-batch crate/file impact map

| Batch | Crates touched | Files/areas (new marked ✦) |
|---|---|---|
| 0 — quick fix | `nyx-store`, `nyx-jobs`, (`nyx-server`/`nyx-mcp` handler threading) | store: `snapshot_urls` schema (next version), `put_snapshot_for_scrape`, scoped-query clause (both backends, both files); jobs: `scrape.rs` opts threading, `answer.rs` URL branch; tests: store contract + jobs answer |
| 1 — cluster design gate | — (docs only) | this file; ADR-0011 (cluster topology) proposed in `docs/planning/04-adrs/` ✦ if the chief wants it formalised (recommendation: yes — the PG-as-control-plane + supervisor-split decisions outlive the phase) |
| 2 — cluster impl | `nyx-store`, `nyx-jobs`, `nyx-crawl`, `nyx-cli`, `nyx-server`, `nyx-auth`, `nyx-iface` | store: v-next schema (host/priority/heartbeat/batch_id, workers, host_reservations, metric deltas), renew APIs, batch-claim rewrite, advisory-locked migrations + downgrade guard, `store migrate` plumbing; jobs: `cluster` module ✦ (heartbeat, supervisor/page loops, registry), `run_worker_once` gains renewal for exclusive ops; crawl: extract `process_claim` core, host reserve hook; cli: `serve --mode`, real `worker` personality; server: `--mode cluster` wiring, internal pool default-off; iface/auth: `PrincipalKind::Worker`, `cluster:work` scope |
| 3 — PDF | **`nyx-pdf` ✦ new**, `nyx-extract`, `nyx-jobs`, `nyx-store` | pdf: crate + caps + corpus tests; extract: dispatch + `txt` handling; store: `pdf_texts` schema; jobs: answer/recall text via artefact; bench: `pdf-suite` corpus ✦ |
| 4 — CDP spike→subset | `nyx-session`, `nyx-server`, `nyx-render` | session: attach-token service; server: `/cdp/version` + `/cdp/ws` proxy routes; render: dedicated-process launch helper below the trait; bench: `cdp-corpus` ✦ (Node, test-only); spike record under `docs/phase4/` ✦ |
| 5 — admin/observability | `nyx-server`, `nyx-auth`, `nyx-store`, `nyx-cli`, `ui/` | server: audit route, retention settings routes, metrics aggregation; auth: `audit:export` scope + export service; store: audit keyset, retention sweeps, S3 GC, metric-delta reads; cli: `audit export`, profile bundle resolution; ui: admin screen + retention settings ✦ |
| 6 — ops runbook + GA | `deploy/`, `site/` ✦, `scripts/`, `.github/workflows/` | compose cluster reference, grafana dashboard, k8s manifests (community-labelled), runbook exercised + recorded, `release.yml` ✦ (gated publish), `cluster-scale.yml` runs, CHANGELOG created; docs site content |

Every batch: `just lint → just test → just gen` green on CI
(maintainer-machine rule), `store-contract.yml` dispatch for any
store-touching batch, security delta review before any new power
is reachable (cluster work scopes, CDP attach, audit export).

### 8.4 Top risks and mitigations

| # | Risk | Mitigation (owned where) |
|---|---|---|
| **R4-1** | **Distributed-driver refactor destabilises single-node crawl semantics** — extracting `process_claim` from `Shared` and splitting supervisor/page roles touches the Phase 1 kill-9/resume contract that everything else stands on; PG per-page tx costs (claim+reserve+complete+blob ≈ 3–4 tx/page) may make PG the bottleneck before worker count matters (R7's tx dominance, amplified) | Batch 1 gate probes the PG claim shapes in `store-contract` and micro-benches reserve+claim cost *before* Batch 2 commits (§2.8 fallback recorded); single-node driver path kept intact behind the extracted core with its suites as regression gates; scaling verdict reports phase splits honestly (§2.10) |
| **R4-2** | **PDF parser choice trades fidelity against the unsafe-forbid lint and hostile-input safety** — pure-Rust text extraction may miss the §3.5 bar (multi-column order, CMap coverage); FFI buys fidelity with a C attack surface and per-cell native-lib proof burden | Spike-gated decision with frozen corpus + date-stamped verification record (§3.3/§3.5); caps inside the parser; presumptive pure-Rust with FFI only behind the same interface after security review; scanned/OCR honestly out |
| **R4-3** | **CDP attach-in oversells or over-exposes** — raw browser CDP is evaluate-equivalent power; a pooled-browser shortcut would leak contexts, and "drop-in" language ahead of evidence would mislead migrators (the exact failure FR-9's spike gate exists to prevent) | Dedicated process per attach, default-off opt-in, hash-only short-lived tokens, credentialed-profile hard deny (§4.2); per-class matrix labelling rule with the drop-in ban (§4.3); containment non-claim verbatim |
| R4-4 | PG is a single point of failure/liveness (failover out of scope) | Stated plainly (§2.9); fencing makes failover *safe*; HA PG is operator layer; runbook documents the topology honestly |
| R4-5 | Clock skew across worker hosts silently degrades reclaim timings | DB-clock lease maths (§2.4.3) + `doctor` delta reporting + NTP precondition in runbook |
| R4-6 | Release pipeline accidentally publishes (R11) or claims signing that doesn't exist | Publish steps gated by construction (§7.1.3); signing hooks no-op loudly with honest status text (security §7 wording) |
| R4-7 | Scope colonisation: FR-20/26-full/27/35/eyebrow v2 items creep into Phase 4 batches | §0.1 disposition is normative for arbitration; each batch's plan entry cites its FR rows |

---

## Appendix A. Interface contract summary (for Batch 1 gate review)

**CLI:** `nyx serve [--mode server|cluster] [--addr ADDR]
[--coordinator-workers N]` · `nyx worker [--mode worker]
[--worker-id ID] [--workers N] [--batch-size N]` ·
`nyx store migrate [--check] [--to V]` · `nyx store gc [--dry-run]`
(extended to S3) · `nyx audit export` · `nyx doctor --health` ·
`nyx scrape --fmt txt` (additive).

**REST additions:** `GET /v1/audit` (`admin`+`audit:export`) ·
`GET /v1/cluster/workers` (`admin`) · retention read/write under
existing admin posture · `POST /v1/sessions/{id}/cdp-attach`
(`session:cdp`) · `GET /v1/sessions/{id}/cdp/version` +
`WS /v1/sessions/{id}/cdp/ws` (attach token) · cluster-mode submit
rejection of `render: always` frontier specs
(`configuration_required`). `just gen` regenerates OpenAPI/MCP/SDK
artefacts for every wire-visible change above.

**Scopes:** new `cluster:work`, `audit:export`. Unchanged grants
keep their §10 meanings; `session:cdp` gains the attach-in mint as
a second, separately-audited use (recorded in the §10 amendment
Batch 4/5 carry).

**Env additions:** `NYX_WORKER_ID`, `NYX_WORKER_TOKEN`,
`NYX_PG_MAX_CONNECTIONS`, `NYX_LOG_FORMAT`, `NYX_AUDIT_ARCHIVE_DIR`,
profile-named secret vars (§5.5). Existing `NYX_DATABASE_URL` /
`NYX_BLOB_*` / `NYX_S3_*` resolution gain the profile layer beneath
them (precedence §5.5).

## Appendix B. Cluster invariants (one-liners for the Batch 2 test plan)

- **I1** One frontier row, one live claim: PK `(job_id,url)` + lease/expiry + per-row fencing ⇒ at most one unexpired claimant per URL at any DB-clock instant.
- **I2** Committed page exactly once: fencing-guarded `complete_page` + PKs ⇒ ≤1 pages row and ≤1 dataset item per `(job, canonical_url)` regardless of fetch count.
- **I3** Stale writers commit nothing: every completion re-checks `(owner, fencing_token)` inside its transaction.
- **I4** Job completes at most once: `running → completed` is a fencing CAS; only the winner settles budgets (settle-to-actuals, exactly once).
- **I5** Schedules fire at most once per instant: scheduler-lease singleton + idempotency key `schedule:{id}:{instant}` (existing, unchanged). **Gate amendment (2 Jan 2027 — A1):** mechanism as amended in `cluster-design.md` §4 — unique-owner acquire + per-fire revalidation + CAS `next_due` + created/replayed-flag refund; today's tick-path refund is dead on replay (deterministic id), so the budget half of I5 is a Batch 2 obligation, not current behaviour.
- **I6** No dangling snapshots: blob bytes land before the referencing DB tx, on every worker (orphans, never dangling rows).
- **I7** After a cancel commit: zero further dataset appends (claim-tx and complete-tx job-state checks).
- **I8** Politeness on PG: fetch-starts ≥ delay apart **domain-wide** (host-global reserve, capped per D1); per-host in-flight ≤ cap **per (job, host)** across workers for that job (gate-amended scope, 2 Jan 2027 — A2: concurrency to one host ≤ cap × concurrent jobs; robots *rules* per-worker cached, §2.8.3).
- **I9** Budgets: submit-time holds are atomic in PG; concurrent workers overshoot a cap only within the pre-registered in-flight-batch bound (processes × `cfg.workers` × batch_max — gate-corrected units, 2 Jan 2027 — A3), then settle to actuals once (I4).
- **I10** Worker death is liveness-only: lease expiry + reclaim resumes progress; committed pages/items are never lost or duplicated (I2), and refetch duplication is measured (§2.10.5), not denied.
- **I13** (added at the Batch 1 gate, 2 Jan 2027 — A4) Reclaim terminates: reclaim of an expired-`fetching` row counts as an attempt (claim tx, both backends); at the bound (3) the row terminally `failed`s — every frontier row reaches a terminal state under arbitrary worker deaths (`cluster-design.md` §2.8).

— End of brief.
