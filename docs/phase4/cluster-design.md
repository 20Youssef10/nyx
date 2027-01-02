# Nyx — Phase 4 Batch 1: cluster design (FR-14 gate artefact)

> **Status:** Batch 1 design gate document (2 January 2027). ADR-grade:
> this document is the normative cluster design Batch 2 implements.
> Companion: [`architecture.md`](architecture.md) §2 (design brief,
> amended per §0.2 below) and [`PHASE4.md`](PHASE4.md) Batch 1
> (execution plan and gate). **No cluster implementation code lands
> with this document.** Security and architecture sign-offs are
> chief-briefed after this document lands (`PHASE4.md` Batch 1
> acceptance: both sign-off records committed before any Batch 2
> commit); this document does not self-certify them.
>
> **Authority:** repo `AGENTS.md` > `product-spec.md` §8 >
> `testing-and-benchmarks.md` §6 > `architecture.md` (as corrected
> here) > this document (Batch 1 decisions). Where this document and
> `architecture.md` disagree, §0.2 records the correction and this
> document governs Batch 2.
>
> **Method:** every claim about present-day behaviour below was
> verified against the tree at `bf001bd` (plus the Step 0 commits)
> during Batch 1, with file references. No builds/tests were run
> (maintainer-machine rule); no probes were run in this batch (§11
> specs them as Batch 2 entry checks with pre-registered pass
> criteria).

---

## 0. Decision summary and corrections to `architecture.md`

### 0.1 Decisions (one line each)

| # | Decision |
|---|---|
| D-TOPO | Exactly one coordinator (`serve --mode cluster`, sole scheduler, executor pool OFF by default) + N workers (`worker --mode worker`); PG is the control plane; **no worker RPC in v1** — workers claim via the `StateStore` trait directly. |
| D-CLAIM | Lease-column CAS inside a job-row-locked transaction with `FOR UPDATE SKIP LOCKED`; single-statement batch claim preferred, LIMIT-1-loop-in-one-tx fallback (already today's PG shape) chosen by the §11 probe criteria. |
| D-LEASE | TTL 180 s (job + frontier batch), heartbeat 45 s, new `renew_job_lease`/`renew_frontier_batch`; fencing +1 per (re)claim, never on renewal; supervisor epoch independent of per-page tokens. |
| D-SCHED | Coordinator-only firing via the existing singleton lease (id = 1, TTL 60 s); Batch 2 must use a per-process unique owner in cluster mode and lease-gate monitors/cleanup (both absent today — correction C4). |
| D-IDENT | Ratify `PrincipalKind::Worker` + single scope `cluster:work`; API-key auth; recheck at every claim and heartbeat; `audit:export` ratified for Batch 5. |
| D-DATA | Blobs to shared S3 before the completion tx (existing ordering); local-FS blobs refused in cluster mode; **F-9:** sync origins gain a recorded `final_url` (v12), frontier completions write no origin rows (pages carry requested + final URL already). |
| D-SCALE | Pre-registered: 1M-page fixture, ≥200 hosts, 2–4 KiB pages, politeness 0 in fixture; `pps/worker(W=3) ≥ 0.75 × pps/worker(W=1)` median-of-3 on the 100k subset; extra fetches ≤1% no-kill (§10). |

### 0.2 Corrections register (`architecture.md` vs code at `bf001bd`)

Recorded here and annotated in `architecture.md` where marked.
Executable sources govern (repo `AGENTS.md` authority order).

| # | `architecture.md` claim | Reality in code | Disposition |
|---|---|---|---|
| C1 | Schema "current v10" (§0.3); "v11 (cluster)" (§2.4.1, §2.11, §8.3) | v11 shipped in Batch 0 (`snapshot_origins`, `nyx-store/src/lib.rs:1336-1346`, both backends). Cluster bump is therefore **v12** | Design uses v12 throughout; §0.3/§2.11 annotated |
| C2 | §2.4.2: today's PG batch "loops it per statement, each its own tx" | PG `claim_frontier_batch` already loops the LIMIT-1 statement **inside one transaction** (`pg.rs:2049-2083`: `pool.begin()`, loop on `&mut *tx`, `tx.commit()`); SQLite likewise one tx (`lib.rs:2054-2107`) | Fallback in §2 is the existing shape, not a new one; §2.4.2 annotated |
| C3 | (TTL discussion implies frontier TTL is the driver default) | Driver default `lease_ttl_secs = 30` (`nyx-crawl/src/driver.rs:88`) applies only to direct callers; the jobs path overrides with `WorkerConfig.lease_ttl_secs = 300` (`nyx-jobs/src/lib.rs:59,913,933`), so **serve-path frontier TTL today is 300 s** | §3 states both; cluster 180 s is a new explicit config, not a default change (see C7) |
| C4 | §2.2: tick "re-validates owner+token before firing"; monitors ride the lease | `JobService::tick` discards the token (`let _token`, `nyx-jobs/src/lib.rs:1115-1119`) and never revalidates per schedule; `serve` passes the **constant owner `"serve-scheduler"`** (`nyx-server/src/lib.rs:4287`), so any second coordinator with the same string satisfies the acquire UPDATE's `owner = $1` arm (`pg.rs:1117`) and can tick; monitors run **unconditionally** after the tick attempt (`nyx-server/src/lib.rs:4291`), lease or not. Double-fire protection today rests on the deterministic job id `job_{id}_{instant}` + idempotency key `schedule:{id}:{instant}` UNIQUE replay + schedule advance | §4 mandates per-process unique owner + lease-gated monitors in cluster mode as Batch 2 work, with proof tests; §2.2 annotated |
| C5 | (no claim) — verified absent: `complete_page` job-state check | Both backends' `complete_page` recheck only the frontier row `(owner, fencing_token, state='fetching')` (`pg.rs:2261-2279`, `lib.rs:2340-2359`); neither checks `jobs.state`. A page in flight when its job is cancelled can still append its dataset item today | I7 (§12) adopted as a Batch 2 obligation: add the job-state check inside both completion txs |
| C6 | §1.2 `snapshot_urls` + first-writer stamp + `requested OR final` matching | Shipped Batch 0 model is `snapshot_origins` requested-only, no stamp (F-9) | §6 decision + `architecture.md` §1.2 amendment (dated) |
| C7 | §2.4.3: "`WorkerConfig.lease_ttl_secs` default changes 300 → 180" | Changing the global default would also shorten single-node frontier/job TTLs where no renewal exists — a behaviour change outside cluster scope | **Amended:** default stays 300; cluster worker/coordinator configs pass 180 explicitly with renewal landing in the same batch |
| C8 | §0.3 scheduler row: "token bumped per acquire incl. same-owner renew" | True (`pg.rs:1115`), but see C4: bump-per-acquire with discarded token gives no mutual exclusion between same-owner processes | Folded into C4 |

No other material divergence was found: job TTL 300 s and absence of
any renewal API (`heartbeat_at` stamped at claim only,
`lib.rs:2733-2735`), frontier PK/columns/indexes and claim order
(`depth, created_at, url`), guarded-UPDATE job claim with
`FOR UPDATE SKIP LOCKED` on PG (`pg.rs:970-991`), blob-before-tx
ordering (`driver.rs:430-434` before `complete_page`), atomic
`try_reserve_usage`, scheduler singleton id = 1 with 60 s TTL and
1 s tick, `SERVE_WORKERS = 4` in-process loops (`nyx-server/src/lib.rs:4159,4303`),
and the honest `nyx worker` stub (`nyx-cli/src/main.rs:385,2776`)
all match `architecture.md`'s inventory.

---

## 1. Topology and roles

```
coordinator  nyx serve --mode cluster     REST + MCP + Studio; sole scheduler
                                          (lease singleton, §4); sessions local;
                                          internal executor pool OFF by default
workers      nyx worker --mode worker     N processes; claim frontier batches
                                          and exclusive jobs via StateStore
control      Postgres                     jobs/frontier/leases/registry/reserves
data         S3-compatible bucket         snapshot blobs (shared)
```

Normative points:

1. **Postgres is the control plane; there is no worker RPC in v1.**
   Workers link the same `nyx-store`/`nyx-jobs` composition as
   `serve` and claim through the trait. No coordinator↔worker wire
   protocol, heartbeat RPC, or assignment service is built.
2. **Coordinator = `nyx serve --mode cluster`.** Hosts REST,
   MCP-over-HTTP and Studio; is the only personality that fires
   schedules (§4); hosts sessions (§2.7 of `architecture.md`:
   process-local drivers, unchanged). Its internal executor pool
   (`SERVE_WORKERS` loops today) is **off by default** in cluster
   mode (`--coordinator-workers 0`; ≥1 permitted for small
   deployments, where the coordinator then also acts as a worker
   under the same lease/fencing rules). `serve --mode server`
   (today's behaviour) remains the default when `--mode` is absent.
3. **Workers = `nyx worker --mode worker`**, completing the stub at
   `nyx-cli/src/main.rs:385,2776`. `worker --mode cluster` and
   `serve --mode worker` are usage errors (exit 2).
4. **Exactly one coordinator is supported; a second is tolerated,
   not supported.** A second cluster coordinator serves API/submit
   traffic (safe: idempotency keys are DB-unique) but, with the §4
   unique-owner requirement, cannot tick while the first holds the
   lease. Sessions on coordinator A are unreachable from B
   (process-local) — an operator misconfiguration the runbook
   names. No leader election beyond the singleton lease row.
5. **Single-node paths are unchanged.** `run_crawl`
   (`nyx-crawl/src/driver.rs:681`), the in-process driver `Shared`,
   CLI embedded crawl and bench keep their current shape on
   SQLite/server modes. The only extraction is `process_claim`
   (`driver.rs:364`) into a callable taking explicit
   `(store, robots_cache, host_reserver, cfg, claim, owner)` so both
   the existing driver and the cluster loop drive the same per-page
   pipeline (fetch → blob → extract → single-tx `complete_page`).
   Batch 2 acceptance keeps the existing driver suites green
   unchanged — that is the regression gate for the extraction.
6. **No Redis, ever, in v1** (ADR-0005).

## 2. Frontier design (normative)

### 2.1 Schema delta (v12, expand-only, both backends)

Existing `frontier` columns stand (`job_id, url, depth, state,
attempts, lease_owner, lease_until, fencing_token, next_attempt_at,
created_at, updated_at`; PK `(job_id, url)` — `pg.rs:215-228`).
Added:

| Column | Definition |
|---|---|
| `host TEXT NOT NULL DEFAULT ''` | Lower-case host (port/brackets stripped) computed at enqueue in the store layer with a pure parser mirroring `host_of` (`driver.rs:190`). Grouping key for politeness only — never a security decision (SSRF parsing stays in `nyx-fetch`). Backfilled by the migration in bounded PK-cursor batches (a 1M-row table is not rewritten in one statement under a startup lock). `host = ''` rows (migration-window enqueue race) are claimable under process-local politeness only. |
| `priority INTEGER NOT NULL DEFAULT 0` | Claim order `priority DESC, depth ASC, created_at ASC, url ASC`. No wire surface in v1; default 0 preserves today's order exactly (`pg.rs:886`). |
| `heartbeat_at BIGINT` (nullable) | Last batch-renewal stamp (diagnostics, lease-lag metrics). |
| `batch_id TEXT` (nullable) | Claim group `<worker_id>:<n>`, set at claim, cleared on release/complete; renew/release group by it. |

New tables (v12):

| Table | Purpose |
|---|---|
| `cluster_workers(worker_id PK, principal_id, binary_version, hostname, capabilities_json, started_at, heartbeat_at, lease_until, state, stats_json)` | Worker registry. Heartbeat-refreshed (§3); freshness = `lease_until > db_now`. Stale rows are display state; pruned ≥30 d by Batch 5 retention. |
| `host_reservations(host PK, next_start_at BIGINT, crawl_delay_floor_secs BIGINT NOT NULL DEFAULT 0, updated_at BIGINT)` | Domain-wide fetch-start politeness (§7). Host-global, not per-job. |
| `worker_metric_deltas(worker_id, metric, delta, window_start, PK(worker_id, metric, window_start))` | Workers have no HTTP listener in v1; counters flush on the heartbeat tick; the coordinator's `/metrics` aggregates (Batch 5 §5.4 of `architecture.md`). |

Indexes: `idx_frontier_claim_v2 (job_id, state, next_attempt_at,
priority DESC, depth, created_at, url)` takes the claim-order role;
`idx_frontier_host_inflight (job_id, host, state, lease_until)`
serves the per-host in-flight count. Index builds on a large
frontier pause PG writes for their duration — §9 maintenance-window
rule applies.

### 2.2 Batch claim (normative shape)

**Decision: lease-column CAS inside a job-row-locked transaction,
with `SELECT … FOR UPDATE SKIP LOCKED` row selection on PG.
Advisory locks rejected** (session-scoped advisory locks pin pooled
connections; lease columns are SQL-inspectable, which the ops
runbook depends on; Spike S1 already proved the mechanism).

Single transaction per batch claim:

```
BEGIN;
  SELECT state, spec FROM jobs WHERE id = $job FOR UPDATE;      -- job-row lock
  -- predicate P1: job still running (else claim nothing)
  -- predicate P2: max_pages headroom (see §2.3)
  UPDATE frontier f
     SET state='fetching', lease_owner=$owner,
         lease_until = db_now() + $ttl, heartbeat_at = db_now(),
         batch_id = $batch_id, fencing_token = f.fencing_token + 1,
         updated_at = db_now()
   WHERE (f.job_id, f.url) IN (
     SELECT url FROM frontier
      WHERE job_id = $job
        AND ((state='queued' AND next_attempt_at <= db_now())
             OR (state='fetching' AND (lease_until IS NULL OR lease_until < db_now())))
        AND host_inflight(job_id, host) < $host_cap          -- per-host cap, §2.4
      ORDER BY priority DESC, depth ASC, created_at ASC, url ASC
      LIMIT $effective_n
      FOR UPDATE SKIP LOCKED)
   RETURNING url, depth, attempts, fencing_token, host;
COMMIT;
```

**Fallback (pre-designed, probe-chosen — §11):** loop the existing
LIMIT-1 statement (`PG_CLAIM_FRONTIER_SQL`, `pg.rs:879-888`)
**inside one transaction** — which is already today's PG and
SQLite shape (correction C2). Same invariants, more round-trips.
Either shape is one commit per batch: a crashed claimer rolls back
the whole batch, never half-claims.

SQLite: the existing guarded per-row UPDATE inside one tx under the
write lock, extended with the same P1/P2/host filters. But see the
support statement in §9: **multi-process SQLite cluster is not
supported in v1**; cluster personalities refuse SQLite at startup.

### 2.3 `max_pages` gate inside the claim tx (exact predicate)

Inside the job-row lock, Batch 2 reads frontier counts under that
lock and computes:

```
effective_n = min(requested_batch,
                  max(0, max_pages_spec − done_count − fetching_count))
```

where `max_pages_spec` is the job spec's bound (`None`/0 = unbounded
per the estimator's existing semantics, `nyx-jobs/src/lib.rs:907-921`
— note the jobs path maps 0 → huge, and `max_pages` absent → 100;
the claim gate consumes the *effective* bound the supervisor
derived at claim time, stored on the claim, never re-read from
caller input). If `effective_n = 0`, the claim returns empty and
the supervisor evaluates the terminal predicate (§2.5). Because
`fetching` is counted, the bound is exact: **zero committed pages
beyond `max_pages` from new claims**, across any worker count.
Single-node driver semantics (atomic in-process `done_total`,
`driver.rs:627-631`) are preserved; this is their distributed
reading.

### 2.4 Per-host in-flight cap inside the claim tx

`host_inflight(job, host)` = count of rows for `(job_id, host)` in
state `fetching` with unexpired lease, computed under the job-row
lock (rows selected in §2.2 order are admitted only while their
host's count — including rows already admitted by this claim — is
`< host_cap`). Default `host_cap = 2` (`--host-concurrency`),
mirroring today's in-process map semantics (`driver.rs:283`).
Enforcement is in SQL/tx, not worker-local software: two workers
cannot both admit a third concurrent claim to one host because
admission is serialised by the job-row lock and the count is read
inside the same tx.

### 2.5 Op split: supervisor vs frontier worker vs exclusive

By op kind (dispatch today at `nyx-jobs/src/lib.rs:903-959`):

- **Frontier ops** — `crawl`, `scrape.batch`, `extract.batch`:
  distributed at page granularity.
  - **Supervisor** (holds the *job* lease; `jobs.fencing_token` =
    supervisor epoch): seeds the frontier idempotently (PK
    `(job_id,url)` collapses re-seeds), renews the job lease (§3),
    watches the terminal predicate — quiescence
    (`queued == 0 && fetching == 0` on a fresh count, the driver's
    existing rule `driver.rs:650-652`) **or** `done >= max_pages`
    — and on completion performs the fencing-guarded
    `complete_job` transition and the exactly-once budget
    settlement (§7). Takeover: any worker task may claim supervision
    when the job is `queued` or its job lease is expired
    (`claim_next_job` semantics today); takeover bumps the epoch,
    invalidating only the old supervisor's completion right, never
    in-flight page work.
  - **Frontier worker** (holds *batch* leases, per-row fencing):
    claims a batch (§2.2), processes pages through the extracted
    `process_claim` core, releases unprocessed claims on graceful
    shutdown (`release_frontier`, fencing-guarded), and on lease
    loss simply stops (rows expire and are reclaimed).
- **Exclusive ops** — everything else (`dataset.export`,
  `dataset.reprocess`, `monitor.run`, …): whole-job execution by
  the claiming process exactly as today (`run_worker_once`,
  `nyx-jobs/src/lib.rs:512`), **plus** heartbeat renewal (§3) so a
  long export cannot lose fencing mid-run.

A single worker process may play supervisor and frontier-worker
roles (possibly for different jobs); roles transfer on lease expiry
without disturbing in-flight pages.

### 2.6 Render-in-crawl refused in cluster mode

A frontier job whose spec demands rendering (`render: always`,
`RenderMode::Always` — `nyx-iface/src/lib.rs:52-60,406`) is
**refused at submit in cluster mode** with `configuration_required`
(503-class typed error naming the limitation). Never a silent
downgrade to HTTP. Rationale: today's crawl driver is HTTP-only
(`fetch_url_with_cache`, `driver.rs:379`); rendering in crawl does
not exist single-node either, and a cluster that quietly fetched
unrendered bytes would corrupt the caller's declared semantics.
`render: auto` pages the HTTP path cannot satisfy fail per-page as
they do today. Refusal-path test owed by Batch 2 (§13).

### 2.7 Adaptive batch sizing (normative)

Start 16. After each batch, from the worker-local EWMA mean
page-processing time `m` (seconds):

```
time_cap = clamp(floor(60 / m), 4, 64)
grow by max(1, batch/4) on a clean batch; halve on any lease-lost outcome
effective batch = min(grown, time_cap)   -- always within [4, 64]
```

Target ≤60 s of work per batch — comfortably inside the 180 s TTL
even with missed renewals. `--batch-size` pins start/max for bench
reproducibility (the §10 harness pins it). Fixed-large strands work
on a dying worker for a full TTL; fixed-small recreates the
per-page tx cost R7 indicts (§10, P4R-5).

## 3. Leases, heartbeats, fencing

### 3.1 Today's state (verified — corrections C3/C7 apply)

| Lease | Today | Renewal today |
|---|---|---|
| Job (`jobs.lease_until`) | TTL **300 s** (`WorkerConfig.lease_ttl_secs`, `nyx-jobs/src/lib.rs:59`); `heartbeat_at` stamped at claim only (`lib.rs:2748`, `pg.rs:972`) | **None.** "a job must finish within its TTL or fencing rejects its completion" (`lib.rs:2733-2735`). A 1M-page job cannot survive 300 s today. |
| Frontier row | TTL **300 s** on the serve path (jobs overrides with the job TTL, `lib.rs:913,933`); 30 s only for direct driver callers (`driver.rs:88`) | **None.** |
| Scheduler singleton | TTL **60 s**, 1 s tick, token +1 per acquire (`pg.rs:1103-1126`) | Re-acquire per tick (unchanged). |
| Worker registry | Does not exist | — |

### 3.2 Cluster parameters (normative)

| Lease | TTL | Renewal |
|---|---|---|
| Frontier batch | **180 s** | Batch heartbeat every **45 s** (TTL/4), one UPDATE keyed `(job_id, lease_owner, batch_id)` extending `lease_until` + stamping `heartbeat_at` for all rows in the batch. |
| Job supervisor / exclusive job | **180 s** | Same 45 s heartbeat task renews `jobs.lease_until` under `(owner, fencing_token)` via the new API below. |
| Scheduler | 60 s (unchanged) | 1 s tick re-acquire by holder (§4). |
| Worker registry | 135 s `lease_until` | 45 s heartbeat upsert. |

New store APIs (Batch 2 contract, both backends — SQLite impls
serve single-node correctness; cluster startup refuses SQLite
per §9):

```rust
async fn renew_job_lease(&self, claim: &JobClaim, owner: &str,
                         lease_ttl_secs: i64) -> Result<bool, StoreError>;
async fn renew_frontier_batch(&self, job_id: &str, owner: &str, batch_id: &str,
                              lease_ttl_secs: i64) -> Result<u64, StoreError>; // rows renewed
```

`claim_next_job`, `complete_page`, `frontier_counts`,
`acquire_scheduler_lease` keep signatures; `complete_page` gains
the job-state re-verification (§3.4) internally in both backends.
`claim_frontier_batch` gains the §2.2 predicates (internal crate
API; driver + tests adapt).

The 300 → 180 change is **cluster-config only** (correction C7):
`WorkerConfig`'s default stays 300 for single-node; cluster
personalities construct their config with 180 + renewal. Expiry
remains strict (`lease_until < now` reclaimable; equality still
valid — S1 boundary, `lib.rs:2730-2732`).

### 3.3 Fencing

Per-row monotonic counters (`jobs`, `frontier(job,url)`,
`scheduler_lease` singleton), each **+1 per (re)claim in the same
UPDATE that grants the lease, never on renewal, never reset, never
wall-clock-derived**. Renewal under a stale token matches zero rows
and reports `false`/0 — that is the worker's lease-loss signal.
Supervisor epoch (`jobs.fencing_token`) and per-page tokens are
**independent counters**: supervisor takeover invalidates only
completion rights; page reclaim invalidates only that row's prior
claimant. `i64` overflow is a non-issue at any plausible claim
rate, and SQL `+1` overflow errors loudly rather than wrapping.

### 3.4 Stale-writer exclusion (I3) and the cancel check (I7)

Every completion rechecks `(owner, fencing_token)` **inside its
transaction** — true today for frontier rows (fencing touch,
`pg.rs:2261-2264`). Batch 2 additionally requires, inside the same
`complete_page` tx in **both** backends:

```
SELECT state FROM jobs WHERE id = $job_id FOR UPDATE;  -- or equivalent guard
-- proceed only if state = 'running'
```

(inside the tx begun by `complete_page`, so the check and the
append are atomic against a concurrent cancel commit — correction
C5: this check does not exist today). Claim tx likewise verifies
`jobs.state = 'running'` under the job-row lock (§2.2, P1).
Invariant: **after a cancel commit, zero further dataset appends
land** (§12, I7; cancel interactions spelled out there).

### 3.5 Clock skew

New PG cluster paths compute lease arithmetic from the **database
clock** (`clock_timestamp()` epoch) inside SQL, so worker-clock
skew cannot expire a peer's lease early or extend its own.
Caller-supplied `now` remains for backoff/`next_attempt_at` and
created-at ordering (skew there is liveness noise only). Existing
paths keep caller-`now` semantics (single-node same-host assumption,
unchanged). Skew beyond the TTL is indistinguishable from a
partition; fencing keeps commits safe, reclaim keeps progress.
Runbook precondition: NTP on coordinator/worker/PG hosts; Batch 2
`doctor` reports max observed worker-vs-DB clock delta from
registry heartbeats.

### 3.6 Worker death → reclaim

Heartbeats stop → batch leases expire ≤180 s and the job
(supervisor) lease expires ≤180 s → peers reclaim rows (token
bump) and/or take over supervision. Graceful exit releases
unprocessed claims explicitly; `kill -9` relies on expiry.
Committed pages are never lost (per-page tx); in-flight pages are
refetched — fetch duplication is measured, not denied (§10).

## 4. Scheduler analogue (F-7, normative)

**Decision: coordinator-only firing via the existing scheduler
lease singleton. Workers never tick.**

Mechanism in code today (verified): singleton row `scheduler_lease`
`id = 1` (`CHECK (id = 1)`, `pg.rs:170-176`); `acquire_scheduler_lease`
upserts with `fencing_token + 1` per acquire, succeeding iff
`lease_until < now OR owner = $1` (`pg.rs:1103-1126`); `JobService::tick`
(`nyx-jobs/src/lib.rs:1109-1237`) acquires with TTL 60 s
(`scheduler_lease_ttl_secs`, default 60), lists due schedules,
fires each due schedule once per tick with deterministic job id
`job_{id}_{instant}` and idempotency key **`schedule:{id}:{instant}`**
(`lib.rs:1124-1125`), rechecks creator revocation/budget at fire
time, advances `next_due` after enqueue. `serve` ticks every 1 s
with owner `"serve-scheduler"` (`nyx-server/src/lib.rs:4278-4299`).

**Corrections that bind Batch 2 (C4):** today the token is
discarded in `tick`, the owner string is a shared constant (so a
second coordinator can acquire by the same-owner arm), and
monitors/webhook cleanup run in the serve loop regardless of lease
outcome. Therefore Batch 2 cluster mode **must**:

1. pass a **per-process unique owner** (e.g.
   `serve-scheduler-<ulid>`) in cluster mode, so the acquire UPDATE
   genuinely denies a second coordinator's tick until expiry;
2. **gate monitors + webhook cleanup on lease-held** in cluster
   mode (run them only when the tick acquired the lease);
3. keep the token-returning acquire and surface
   `scheduler_lease_lost_total` instead of the current swallowed
   `let _ =` (observable, never silent).

Single-node `serve --mode server` behaviour is unchanged in this
batch's design (unique-owner is a cluster-mode property; the gate
in (2) applies to the cluster loop composition).

**Takeover semantics:** lease TTL 60 s, tick 1 s. A dead
coordinator's lease expires ≤60 s after its last acquire; the
surviving/restarted coordinator acquires (token bump) and resumes
firing. Instants missed while no coordinator held the lease are
skipped, not caught up (existing documented policy, `lib.rs:1104-1106`:
exactly one job per due schedule per tick).

**Double-fire proof obligations (Batch 2 implements; design states
the proof):** at most one *effective* fire per `(schedule, instant)`
because (a) only the lease holder ticks (unique owner, §4.1 above),
(b) the job id is deterministic per instant (PK collision →
replay), (c) the idempotency key `schedule:{id}:{instant}` is
DB-UNIQUE (second enqueue returns the existing job; the tick's
reservation delta is refunded on replay, `lib.rs:1215-1220`), and
(d) `next_due` advance removes the instant from the due set.
Named Batch 2 tests (§13): two coordinators racing one due
schedule fire exactly one job; coordinator killed mid-tick (after
enqueue, before advance) refires on takeover and still yields one
job; lease takeover after TTL expiry fires the next instant exactly
once; `schedule:{id}:{instant}` replay returns the original job id
with no duplicate budget reservation.

## 5. Worker identity

**Ratified: `PrincipalKind::Worker` + single scope `cluster:work`.**

- New `PrincipalKind::Worker` (today: Owner/Agent/Server only,
  `nyx-iface/src/lib.rs:1394-1402`; kind strings in
  `nyx-auth/src/lib.rs:220-232`). Created only by owner/`admin`
  (existing admin gate, `nyx-auth/src/lib.rs:326-327` pattern);
  one principal per worker-process identity (`--worker-id`).
  `kind: worker` cannot be created as owner.
- **`cluster:work`** is the only new cluster scope: claim/renew/
  complete frontier batches and exclusive jobs, upsert
  registry/metric rows, write blobs/pages/dataset items/job events
  for claimed work. It confers nothing else — no submit scopes
  (`scrape`/`crawl`/`job` absent), no session scopes, no `admin`.
  Fetch grants (`net:private`, robots override) derive from the
  **submitting** principal at supervisor claim
  (`grant_fetch` precedent, `nyx-jobs/src/lib.rs:839-849`), never
  from the worker's own scopes.
- **Authentication:** existing API-key mechanism (argon2id hash +
  lookup hash). Worker presents `NYX_WORKER_TOKEN` (env only, never
  argv/log) + worker id; resolves its principal at startup and is
  **re-read at every claim/supervisor-takeover and every heartbeat**
  (the `claim_recheck` precedent, `nyx-jobs/src/lib.rs:773-804`,
  generalised: submitting principal **and** acting worker).
- **Revocation ≤ batch boundary:** revocation of the worker (or
  submitter) takes effect at the next claim/heartbeat (≤45 s +
  current page). On detection the worker finishes no new pages;
  the *current* page may land iff its `complete_page` was already
  in flight (atomically fencing-valid or not at all); the remaining
  batch is released (`release_frontier` per row, fencing-guarded);
  best-effort audit row as itself (failure counted, never silent);
  exit non-zero. A revoked worker can thus commit at most the pages
  of its current batch completing before its next heartbeat —
  data stays correct (fencing/PKs), attribution shows exactly what
  it did.
- **Trust boundary (stated plainly, docs must not claim otherwise):**
  a worker holding PG + S3 credentials can, with a modified binary,
  write any table. Scopes/token checks in the stock binary are
  defence-in-depth (misconfiguration, accidental cross-talk, audit
  attribution), **not** a security boundary against a malicious
  worker host. Workers are operator-trusted infrastructure on the
  same footing as `serve`. Rotation: create new principal → start
  replacements → revoke old (leases, not principals, own the work;
  no gap).
- **`audit:export` ratified** for Batch 5 (`architecture.md` §5.2):
  read/export audit without principal-admin power; executable scope
  list in `nyx-auth::scopes` is operative; Batch 5 updates it and
  the §10 matrix together.

## 6. Data plane

- **Blobs before tx (existing ordering, preserved):** workers write
  snapshot bytes directly to the shared S3 bucket
  (`NYX_BLOB_BACKEND=s3`, credentials via standard AWS env
  resolution in `AmazonS3Builder::from_env()` — Nyx never reads/logs
  them), then commit via the single-tx `complete_page`. Crash
  windows orphan blobs (GC fodder, §8), never dangling rows.
- **Identical-content race benign by construction:** two workers
  fetching identical bytes compute the same `sha256:<hex>` key;
  S3 put is head-check-then-PUT of identical bytes to the identical
  key; the snapshot-row race loser gets `ON CONFLICT DO NOTHING`
  and its page references the one snapshot row. Even under an
  eventually-consistent endpoint the worst case is a re-PUT of
  identical bytes to the identical key — benign. (Strong-consistency
  verification against the pinned endpoints is a Batch 2
  implementation check, not a design assumption.)
- **Local-FS blobs unsupported in cluster:** `LocalBlobStore`'s
  lock is process-local; cross-process publish on one host is
  "probably fine", which is not a design. Cluster startup requires
  PG **and** `NYX_BLOB_BACKEND=s3` (§9 refusal).
- **Snapshot attribution unchanged:** frontier completions stamp
  snapshots exactly as today; the supervisor/worker id is recorded
  in the page job-event payload (observability only).
- **F-9 `final_url` decision (normative).** Two halves:
  1. **Sync-scrape origins (`snapshot_origins`, shipped Batch 0):
     record requested + final URL.** v12 adds nullable
     `final_url TEXT` to `snapshot_origins` (both backends,
     expand-only; PK unchanged). `put_snapshot_with_origin` gains
     the final URL from the fetch outcome (`outcome.final_url` is
     already available at the write site, `nyx-jobs/src/scrape.rs:293,305`);
     resolution matches `url = ? OR final_url = ?` **within the
     caller's own origins only** (owner fallback unchanged). Reason:
     provenance honesty (security-batch0-delta §1c residual (i)) at
     one-column cost, with no cross-principal widening — the match
     stays inside the creator-scoped clause. PG/SQLite parity:
     v12 column + contract test on both legs is a Batch 2
     deliverable; until v12 lands, Batch 0 requested-only matching
     remains the shipped behaviour (fail-closed direction).
  2. **Frontier completions write no `snapshot_origins` rows.**
     Job attribution already flows through `pages(job_id,url)` +
     `pages.final_url` + `jobs.submitted_by`, which scoped queries
     honour — strictly more precise than an origins row, and free
     (no extra tx per page on the path R7 indicts). `architecture.md`
     §1.2 is amended to record this (F-9 disposition).

## 7. Budgets and politeness in cluster

- **Submit-time reservation unchanged:** atomic `try_reserve_usage`
  conditional upsert (both backends, contract-tested); workers
  never reserve per page. Server-side estimator from spec (never
  caller-declared `max_pages` alone) unchanged.
- **Settle by completion winner (I4):** exactly-once settlement by
  whoever wins the `running → completed` CAS, reconciling to
  frontier actuals (`done`, `done+failed` — `frontier_actuals`,
  `nyx-jobs/src/lib.rs:749-757`), precisely as `run_worker_once`
  settles only on `complete_job == true` (`lib.rs:614-644`).
  Cancel is the competing winner (§12, I4/I7).
- **Overshoot bound (pre-registered, numeric).** Two distinct
  bounds, not conflated:
  - *vs `max_pages`:* **0** committed pages beyond the bound from
    new claims (§2.3 predicate counts `done + fetching` under the
    job-row lock).
  - *vs estimate/daily caps at a cancel/revoke instant:* pages
    committed after the cancel/revoke commit are **0** (§3.4);
    pages *charged* beyond the estimate are bounded by in-flight
    work at that instant ≤ `W_processes × batch_max` fetched pages
    (W=3, batch≤64 → ≤192), plus the documented sync-map remainder
    class (redirect/robots requests counted inside fetch). Asserted
    in the PG contract suite with 3 real worker processes (§13).
- **`host_reservations` fetch-start reserve (schema §2.1):**
  `reserve_host_start(host, delay_secs, crawl_delay_floor_secs)`
  performs one atomic PG update per page fetch (cluster mode only;
  single-node driver keeps its in-memory reserve, `driver.rs:283-312`):
  `next_start_at_new = max(db_now, next_start_at) + interval`;
  `interval = max(delay_secs, crawl_delay_floor_secs)`;
  returns the wait until the reserved slot; the worker sleeps, then
  fetches. The reservation is a **start-time slot consumed by time
  passing** — there is no release-on-completion: fetch failure,
  success, or worker death all leave the slot in the past by the
  next fetch, which is exactly the politeness semantics. TTL: rows
  whose `next_start_at` is in the past impose no wait; idle rows
  are pruned by retention (Batch 5). PG unavailable ⇒ spill to
  §8 fail-closed (no fetch without a reserve in cluster mode).
  `Crawl-delay` floors raise `crawl_delay_floor_secs` via
  `GREATEST` update when any worker learns them; the first-fetch
  learning window (≤1 page per worker per host before a peer's
  delay propagates) is bounded by worker count and accepted.
- **Robots cache per-worker (accepted v1 limit, stated honestly):**
  each worker fetches `robots.txt` once per host per TTL
  (6 h definitive / short negative, `ROBOTS_TTL`,
  `nyx-fetch/src/lib.rs:38`) and honours identical rules within
  TTL staleness. Domain-wide politeness in cluster v1 =
  **per-host in-flight cap (§2.4) + fetch-start reserve (above)** —
  it is *not* rules sharing, and docs must not claim shared robots
  state. A PG robots cache was considered and rejected for v1
  (invalidation plumbing in the hot path to save a 6-hourly text
  fetch).

## 8. Failure semantics

| Failure | Behaviour (cluster v1) | Data safety |
|---|---|---|
| Worker death (`kill -9`) | Heartbeats stop; batch + supervisor leases expire ≤180 s; peers reclaim (token bump) / take over. Graceful exit releases unprocessed claims; kill-9 relies on expiry | No committed data lost; refetch of in-flight pages only (measured, §10) |
| Worker partition (PG reachable, coordinator unreachable) | Workers keep claiming/completing via PG (coordinator is not in the page path); API/scheduling unavailable, crawl progress continues | Full |
| **Coordinator death** | **Decision: workers continue** claiming/completing running jobs to completion (supervisor duties are worker-transferable, §2.5); no guard of "drain current batches only" applies. No new schedule fires until a coordinator restarts and takes the lease (§4). Submits fail fast at the API layer. *Argument:* PG is the control plane and fencing — not coordinator liveness — is the safety mechanism; drain-only would strand batches until expiry for zero safety gain and slow every coordinator restart | Full; schedules delayed, never doubled (lease + idempotency) |
| Second coordinator | Scheduler lease denies its tick (§4 unique owner); submits safe via DB uniques; sessions split by process (runbook warns) | Full |
| PG unavailable/slow | **Fail closed:** claims/completions/reserves fail; workers back off (bounded retry → sleep → retry, no spin); blob bytes already landed for an uncommittable page become orphans (§8 GC). **Never** fall back to local SQLite in cluster mode — startup already refused it (§9), and a runtime backend switch would split the control plane | Full |
| Poison page / URL loop | Fetch deadline + size caps bound the network side; attempts cap (3, `pg.rs:2340`) terminally fails the row; a panicking page task fails its batch loudly (batch released/expired) instead of corrupting shared counters — per-page processing is panic-isolated by the extracted-core boundary (§1.5). Link loops collapse on the frontier PK; depth/scope gating unchanged | Row terminally failed or reclaimed; job continues |
| Lease-expiry storm (many workers die together) | Reclaim is pull-based and token-guarded; storm cost is refetch duplication bounded by in-flight batches (§7 formula with W = dead workers), measured by the kill leg (§10). No thundering-herd guard beyond claim jitter/backoff — PG row locks serialise claims per job | Full (I2/I10) |
| Clock skew | DB-clock lease maths on new PG paths (§3.5); skew > TTL ≡ partition for liveness; fencing keeps safety | Full safety; liveness degrades |
| Blob written, tx aborted | Orphan blob (content-addressed, unreferenced). GC obligation: two-phase orphan sweep (existing local GC extended to S3 in Batch 5; Batch 2 must not regress the local leg). Orphans are never dangling rows (I6) | Full |
| S3 unavailable | Blob put fails **before** any DB tx: page outcome = retryable store failure, batch backed off; supervisor does not fail the job on transient store errors | No dangling rows |

## 9. Migrations and startup refusal

- **Expand-only:** v12 (and every Phase 4 schema change) is
  additive — columns/tables/indexes with defaults; backfills
  in bounded batches inside the migration. No renames/drops in the
  release that adds replacements; contractions ≥1 release later.
- **`nyx store migrate` (command shape):**
  `nyx store migrate [--check] [--to VERSION]` (owner-local;
  `BackendConfig::from_env` resolution incl. profiles). `--check`
  prints applied/target, exits non-zero if behind. The mutating
  form takes a **PG transaction-scoped advisory lock**
  (`pg_advisory_xact_lock` on a fixed key) around schema
  application, applies pending versions in order, records each in
  `schema_migrations` in the same tx as its DDL where the backend
  allows (PG DDL is transactional; SQLite steps are idempotent
  per-version). Idempotency: re-running a completed migrate is a
  no-op exit 0; a crashed migrate leaves either the old version
  fully applied or the new one fully applied (tx atomicity on PG).
  Coordinator/worker startup keeps auto-migrating (`init_schema()`
  at `build_state`, `nyx-server/src/lib.rs:539`; PG mirror
  `pg.rs:655`) **under the same advisory lock** — Batch 2 fixes
  today's unlocked concurrent-init race (correction noted in
  `architecture.md` §2.11) and adds a concurrent-init contract
  test. Large-table index builds (`CREATE INDEX` non-concurrent)
  pause frontier writes; runbook: migrate with workers stopped.
- **Downgrade guard:** startup refuses when
  `max(schema_migrations) > binary's known max`, **except** versions
  the binary explicitly lists as rollback-tolerated (maintained
  list in `nyx-store`; expand-only versions initially). Refusal is
  a typed storage error naming both versions — never a silent
  half-work state (today an older binary silently ignores a newer
  schema; Batch 2 closes that).
- **Backup consistency rule:** blobs are immutable/content-
  addressed and rows commit only after bytes land (§6), so:
  `pg_dump` at T_db, then blob-bucket snapshot at **T_blob ≥ T_db**.
  Restoring the pair yields a DB whose every referenced blob
  exists; surplus blobs are orphans for GC. The reverse order can
  dangle and is forbidden in the runbook. GC/retention paused
  during the window. SQLite single-node: stop `serve`, `.backup`/
  checkpointed copy + blob dir, same ordering. (Batch 6 exercises
  end-to-end.)
- **SQLite degradation statement:** single-node SQLite is
  unchanged and remains the default. Cluster mode refuses SQLite:
  `serve --mode cluster` / `nyx worker` with a SQLite database URL
  exit **3** with typed `configuration_required` error text:
  *"cluster mode requires Postgres (NYX_DATABASE_URL): SQLite
  supports single-node serve only"* (exact string is Batch 2's,
  this shape is normative). Same refusal for local-FS blobs in
  cluster mode (§6). Rationale: SQLite single-writer
  serialisation + `SQLITE_BUSY` storms under N processes would
  make §10 evidence meaningless; pretending otherwise is the
  failure mode this refusal exists to prevent.

## 10. Scaling evidence — pre-registered numbers (F-5, normative)

Fixed here, before any scored run. Loosening after dispatch
requires a recorded amendment (Phase 3 precedent).

- **Fixture:** generated 1M-page static corpus (seeded generator
  `bench/fixture-server/generate_cluster_fixture.py`, Batch 2):
  **≥200 hosts** (hostnames routed to the loopback fixture server),
  deterministic page bodies (same URL → same bytes every run),
  mean body **2–4 KiB**, link graph fully connected at depth ≤2
  from seeds so the frontier never starves. Fixture politeness
  interval: **`politeness_delay_secs = 0`** (R7 precedent) with
  ≥200 hosts so the §2.4 cap does not bind the measurement;
  production defaults keep FR-4 floors. Fixture server: existing
  `ThreadingHTTPServer`; if it caps below the ratio, the verdict
  records fixture-bound vs Nyx-bound from the phase split — never
  a silently redefined threshold.
- **Correctness invariants (asserted after quiescence + one TTL
  drain):**
  1. `SELECT job_id,url,COUNT(*) FROM pages GROUP BY 1,2 HAVING COUNT(*)>1` = ∅.
  2. Dataset items: distinct `dedup_key` count = item count
     (exactly-once append per URL) — I2.
  3. Frontier terminal: `queued=0 ∧ fetching=0`;
     `done + failed` = distinct enqueued URLs; `done` = pages rows
     = dataset items.
  4. **Order-independent dataset hash equality vs the 1-worker
     baseline:** SHA-256 over the sorted set of
     `(canonical_url, snapshot_sha, status, simhash)` byte-equal
     between W=1 and each multi-worker run; diffs printed row-wise.
     Seq-ordered hashing is explicitly *not* the criterion.
  5. **Fetch duplication measured, not hidden:** fixture access log
     per path; `extra_fetches = total − distinct_urls`;
     pre-registered bound for no-kill legs: **≤1%**.
  6. **Kill-9 leg:** `kill -9` one worker mid-run at a recorded page
     count; invariants 1–4 re-asserted after reclaim completes the
     crawl; time-to-reclaim reported.
- **"Linear-ish" (fixed):** 100k-page subset (same fixture, pinned
  `--batch-size`), **median of 3** runs each at W=1 and W=3 worker
  processes: **`pps_per_worker(3) ≥ 0.75 × pps_per_worker(1)`**
  (3-worker throughput ≥2.25× the 1-worker throughput). Full 1M
  run at W=3 (correctness + wall-clock published); the ratio claim
  rests on the subset legs.
- **Phase splits recorded (P4R-5 re-baseline):** claim / reserve /
  fetch / blob / tx / extract ms per leg, so R7's tx-dominance
  question is answered on the PG cluster path, not quoted from
  `42da35a`. Comparator denominator: Batch 0 single-node median
  **159.62 pps** @ `453d2dd` (median-of-3, shared runner, corpus
  exhaustion caveats travel with it).
- **CI shape:** new `bench/harness` suite `cluster-scale` + workflow
  `.github/workflows/cluster-scale.yml`, `workflow_dispatch` +
  weekly, mirroring `store-contract.yml` (PG 17 service container +
  SeaweedFS pinned binary/sha256, re-verified at Batch 2). If the
  W=3 1M leg cannot finish inside the 360-min job cap, it runs as
  **segmented dispatch legs** (resume-by-job-id is the existing
  kill-9 contract) with segmentation stated in the artefact —
  never "one uninterrupted run" wording (Phase 3 soak precedent).

## 11. Gate probes (Batch 2 entry checks — not run in Batch 1)

No probe was run for Batch 1: choosing between the §2.2 shapes
requires PG contention measurements on CI-class hardware, and a
honest probe needs bench-only harness code + a dispatch workflow —
disproportionate inside a docs-gated batch with no cluster code.
Instead, the probe is **pre-registered here as a Batch 2 entry
check**; Batch 2's first scored claim-path run must satisfy its
criteria before the claim shape is committed to.

**Claim-path micro-bench spec:**

- Harness: bench-only (`bench/harness cluster-claim` suite or a
  store-contract bench leg), PG 17 service container as in
  `store-contract.yml`; no product-code changes for the probe
  itself (candidate claim SQL exercised via the store trait
  test doubles or a bench-local implementation of both shapes).
- Load: W ∈ {1, 2, 3, 6, 12} claiming processes/workers against one
  100k-row frontier, batch sizes {4, 16, 64}, per-host cap 2,
  `max_pages` gate armed. Measure: claims/sec, p50/p95 claim-tx
  latency, rows/sec, PG lock-wait time; then a full-path leg
  (claim + reserve + fetch-stub + blob-stub + complete) for
  **tx count/page** (target: ≤4 amortised — claim 1/batch + host
  reserve 1 + blob put + complete tx 1 ≈ 3–4/page at batch ≥16)
  and the phase split at each W.
- **Decision thresholds (fixed):**
  - If single-statement claim p95 > 1.5× the LIMIT-1-loop p95 at
    batch 64, **or** lock-wait dominates (>25% of claim-tx time) at
    W=3: adopt the **loop fallback** (§2.2) — it is already today's
    shape (C2), so this costs nothing.
  - If host-reserve tx time >30% of full-path phase time at W=3:
    adopt the **host-sharded claim fallback** (`architecture.md`
    §2.8: a worker claims only hosts it currently owns in-flight);
    same invariants, different mechanism — recorded as the gate
    decision, not silently swapped.
  - If PG serialises below the §10 ratio at W=3 with either shape
    (pps/worker(3) < 0.75× pps/worker(1) on the micro-bench): batch
    sizing bounds [4,64] are revisited **by recorded amendment
    before** the scored run — never tuned after it.
- Results recorded as design evidence (run ID + artefact) in the
  Batch 2 status entry; probe code lives in the bench harness only,
  labelled as such.

## 12. Invariants Appendix B — ratification

`architecture.md` Appendix B I1–I10, judged against code at
`bf001bd`. **Ratified** = invariant adopted as-is. **Amended** =
invariant adopted with corrected mechanism/scope. No invariant is
rebutted.

| # | Verdict | Basis / obligation |
|---|---|---|
| I1 One row, one live claim | **Ratified** | PK `(job_id,url)` + lease/expiry + per-row fencing today (`pg.rs:879-888`); §2.2 preserves under batch claim. |
| I2 Committed page exactly once | **Ratified** | `pages` PK `(job_id,url)` + `dataset_items` PK prevent duplicate rows (PG upsert overwrites the pages row on a *fencing-valid* recompletion, which fencing makes unreachable for stale writers — `pg.rs:2288-2293`). Batch 2 test: §10 invariants 1–2. |
| I3 Stale writers commit nothing | **Ratified + extended** | Frontier owner+token rechecked inside every completion tx today (`pg.rs:2261-2279`). Batch 2 extends the same tx with the job-state check (§3.4). |
| I4 Job completes at most once; winner settles | **Ratified** | `finish_job` CAS `state='running' AND lease_owner AND fencing_token` (`pg.rs:864-876`); settlement only on `complete_job == true` (`nyx-jobs/src/lib.rs:614-644`). Cancel is the competing CAS winner and settles to actuals itself (`lib.rs:464-488`) — exactly one settle either way. |
| I5 Schedules fire at most once per instant | **Amended (mechanism)** | Invariant holds today via deterministic job id + idempotency UNIQUE + advance, **not** via token revalidation (discarded, C4). Cluster mode adds unique-owner acquire + lease-gated monitors (§4). Proof tests §13. |
| I6 No dangling snapshots | **Ratified** | Blob bytes before referencing tx on every worker (`driver.rs:430-434` → `complete_page`); orphans GC'd (§8). |
| I7 After cancel commit: zero appends | **Amended (not yet true)** | **Not guaranteed today** (C5): `complete_page` lacks the job-state check in both backends. Adopted as a Batch 2 obligation (§3.4): job-state check inside claim tx (P1) **and** complete tx. Frontier-batch interaction, spelled out: pages committed *before* the cancel commit remain and are charged via `frontier_actuals` at cancel-settle; pages in `fetching` at cancel commit may finish fetching (blob may land → orphan) but their completion tx observes `state != 'running'` and appends nothing; unclaimed `queued` rows are never claimed (P1). Cancel-after-commit test §13. |
| I8 Politeness domain-wide on PG | **Amended (scope)** | Cap (§2.4) + fetch-start reserve (§7) are domain-wide. Robots *rules* remain per-worker cached (§7) — I8's wording must not be read as shared rules state. |
| I9 Budgets: atomic holds, bounded overshoot | **Ratified with numbers** | Bound fixed in §7: 0 beyond `max_pages`; ≤ W×batch_max (≤192 at W=3) charged beyond estimate at a cancel/revoke instant; settle-to-actuals once by the I4 winner. |
| I10 Worker death is liveness-only | **Ratified** | Expiry + reclaim (§3.6); refetch duplication measured (§10.5), never denied. |

**Added:**

- **I11 (new) Cluster mode never degrades to a weaker backend.**
  PG unavailable ⇒ fail closed; SQLite/local-FS in cluster mode ⇒
  startup refusal (§9). A worker must never silently continue on a
  local store — that would split the control plane and void
  I1–I10. Batch 2 refusal tests (§13).
- **I12 (new) Declared semantics are never silently downgraded.**
  Render-demanding frontier jobs are refused in cluster mode (§2.6),
  never fetched unrendered. (Generalises the `configuration_required`
  honesty rule to execution semantics.)

## 13. Batch 2 entry checklist

Batch 2 entry gate (`PHASE4.md`): both sign-off records committed;
Batch 0 comparator recorded; §10 numbers pre-registered (this doc);
§11 probe criteria fixed. Deliverables/tests proving each item:

**Invariant proofs (named test shapes):**

- I1: two worker processes claim concurrently over PG
  (`store-contract.yml` PG leg): disjoint claim sets, union = due
  rows, no row in two batches. Test shape:
  `cluster_two_workers_never_claim_same_frontier_row`.
- I2: kill-9 + reclaim leg (§10.6): pages/dataset counts exact,
  dedup-key uniqueness asserted in SQL.
- I3: stale-token completion rejected (and counted/audited) after
  reclaim bumps the row token:
  `cluster_stale_fencing_token_commit_rejected`.
- I4: two supervisors race completion; exactly one settle
  (counters + ledger exact): `cluster_job_completes_once_settles_once`
  (settle-upward exactness reuses the Batch 0 contract shape).
- I5: §4 proof tests — two coordinators/one due schedule →
  one job; kill mid-tick → takeover refire → still one job
  (`schedule:{id}:{instant}` replay returns original id);
  expiry takeover fires next instant once.
- I6: blob-before-tx crash-window test (complete tx aborted ⇒
  blob orphan exists, no snapshot row references it).
- I7: cancel-during-batch test: cancel commits while a batch is
  `fetching`; zero dataset appends after the cancel commit;
  pre-cancel pages charged exactly once at cancel-settle:
  `cluster_cancel_after_commit_zero_appends`.
- I8: 3 workers, one host, cap 2 + interval Δ: max concurrent
  in-flight ≤2 and fetch-starts ≥Δ apart in the fixture access log
  (interval recorded; claim bounded to the fixture).
- I9: overshoot assert at W=3 (§7 formula) in the PG contract suite.
- I10: §10 kill-9 leg (invariants 1–4 hold; time-to-reclaim reported).
- I11/I12: refusal tests below.

**Migration tooling tests:** `nyx store migrate --check` exit codes;
migrate idempotent re-run; concurrent-init race (two processes
initialise simultaneously — advisory lock serialises);
downgrade guard (binary at v11 vs DB at v12 → refusal; tolerated
list behaviour); **PG v10→v11 seeded-upgrade fixture** (populated
v10 DB with pre-existing snapshots/jobs → migrate → data intact,
origins writes/visibility work — closes security residual (iv) and
QA's dataless-fixture note) **and the v11→v12 equivalent** for the
cluster bump (seeded frontier rows with `host=''` backfilled).

**Refusal-path tests:** SQLite + `--mode cluster` startup refusal
(exit 3, `configuration_required` text §9); local-FS blobs +
cluster refusal; render-`always` frontier submit refused 503 in
cluster mode, accepted (unchanged) single-node; revoked worker
cannot claim/renew/commit (current page may land, remainder
released — §5); unauthenticated worker cannot claim; worker with
only `cluster:work` cannot submit/schedule/admin (403s).

**Compose shape (Batch 2 deliverable, exercised Batch 6):**
services `db` (postgres:17, healthcheck, unpublished port),
`blobs` (SeaweedFS pinned per `store-contract.yml` provenance,
profile default-on; external S3 = drop service + env),
`coordinator` (`serve --mode cluster`, only published port 7410),
`worker` (`worker --mode worker`, `--scale` supported, per-replica
token env), optional `observability` profile (Prometheus/Grafana
Batch 5). Secrets via `.env` (gitignored) + `.env.example` with
loud dev-only placeholders. Helm: community-only (F-2) — plain
manifests if shipped, labelled community-maintained.

**§11 probe:** claim-path micro-bench run + decision recorded
before the claim shape is committed to (§11 thresholds).

## 14. Scope exclusions restated

No cluster code in Batch 1. No Redis required path. No official
Helm chart (F-2). No multi-coordinator active-active beyond the
tolerated-second (§1.4). No worker RPC (§1.1). No render dispatch
to workers (§2.6 — registry may advertise `render: false`). No
shared robots-rules cache (§7). Database-clock lease maths only on
new PG cluster paths (§3.5). Session hosting stays coordinator-
local. Single-node behaviour unchanged except the QA-D2 comment
fix (Step 0) — in particular `WorkerConfig` defaults (C7).

---

*End of Batch 1 cluster design. Sign-offs: chief-briefed after this
document lands; not self-certified here.*
