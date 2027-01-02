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
> **Batch 1 gate amendments (2 January 2027):** the architecture
> sign-off (`reviews/architecture-batch1-signoff.md`, FINAL NO
> convertible to YES on amendments A1–A6, obligations O1–O9 at its
> §12) and the security sign-off
> (`reviews/security-batch1-signoff.md`, FINAL YES conditional on
> D1–D3 plus seven Batch-2 obligations at its §10) have both been
> read in full and applied below as dated amendments (A1–A6, D1–D3;
> log at §15). Original text is annotated, not silently rewritten.
> Amended gate state: architecture NO→YES-convertible **pending
> chief verification of the A1–A6 text**; security YES recorded with
> D1–D3 now recorded here. This document still does not
> self-certify either conversion.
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
| C9 | §4 proof (c) below (and `architecture.md` §2.2): tick replay refunds the racing reservation (`lib.rs:1215-1220`); `next_due` advance removes the instant. **Added at the Batch 1 gate, 2 Jan 2027 (A1; architecture review §4/§11)** | Both halves fail on the tick path, verified in code at `8768218`: the refund condition is `id != job_id`, and on tick replay the returned id **equals** the deterministic `job_{id}_{instant}` (`lib.rs:1124`; PG `pg.rs:833`, SQLite `lib.rs:2699` return the existing row's id), so the refund never fires and budget is double-reserved until settle/day-rollover. `update_schedule_next_due` is an unconditional `UPDATE … WHERE id=$2` (PG `pg.rs:1245`, SQLite `lib.rs:3856`), so overlapping tickers can regress `next_due`. C4 is therefore necessary but not sufficient | §4 proof rewritten (Batch-2 obligations: created/replayed flag, per-fire token revalidation, CAS advance, LeaseLost discrimination); §2.2 of `architecture.md` annotated |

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
   **Amendment (Batch 1 gate, 2 Jan 2027 — O5; architecture review
   §10/§12):** that parameter list is incomplete as written.
   `process_claim` today closes over `Shared` for the event sink
   (buffered, ≤100-event/1 s kill-loss window, `driver.rs:269-273`),
   the phase-metric atomics, the dataset binding, and the
   crawl-delay feedback path (`raise_delay_floor`, PG-backed in
   cluster via `host_reservations`, §7). Batch 2 must name the
   seam's full parameter set — a small explicit context struct
   carrying store, robots cache, host reserver, cfg, dataset name,
   event sink, phase-metric sink, claim and owner is acceptable —
   before writing the cluster loop; the five-field list above is a
   sketch, not the contract.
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
| `batch_id TEXT` (nullable) | Claim group `<worker_id>:<per-process-ulid>:<n>`, set at claim, cleared on release/complete; renew/release group by it. **Amendment (Batch 1 gate, 2 Jan 2027 — O1; architecture review §3/§12):** the ULID/epoch component is normative, not decoration — `<worker_id>:<n>` alone collides after a process restart resets `n`, letting a restarted worker renew a dead incarnation's batch rows. Unique across process restarts, never reused within a process. |

New tables (v12):

| Table | Purpose |
|---|---|
| `cluster_workers(worker_id PK, principal_id, binary_version, hostname, capabilities_json, started_at, heartbeat_at, lease_until, state, stats_json)` | Worker registry. Heartbeat-refreshed (§3); freshness = `lease_until > db_now`. Stale rows are display state; pruned ≥30 d by Batch 5 retention. |
| `host_reservations(host PK, next_start_at BIGINT, crawl_delay_floor_secs BIGINT NOT NULL DEFAULT 0 CHECK (crawl_delay_floor_secs BETWEEN 0 AND 3600), updated_at BIGINT, CHECK (next_start_at <= updated_at + 86400))` | Domain-wide fetch-start politeness (§7). Host-global, not per-job. **Amendment (Batch 1 gate, 2 Jan 2027 — D1; security review §5/§10):** the caps are schema-enforced, not caller discipline — max interval and max stored floor 3,600 s, max horizon `next_start_at − updated_at ≤ 86,400 s` (numbers justified at §7); the reserve SQL additionally clamps with `LEAST` (§7), so a buggy caller cannot exceed them even before the CHECK fires. |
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

**Amendment (Batch 1 gate, 2 Jan 2027 — O2; architecture review
§2/§12): global lock-order rule (normative).** Claim txs lock
`jobs` row → frontier rows. `host_reservations` and `seq_counters`
are **never** locked inside claim or complete txs
(`host_reservations` stays a standalone single-statement tx, §7;
`seq_counters` is touched only inside `complete_page`). The
`complete_page` tx (§3.4) locks frontier → jobs — the reverse
order — which is deadlock-safe **only because** claim selection is
`SKIP LOCKED` and therefore never waits on a frontier row held by
a completing tx. Batch 2 records this rule in code comments at
both tx sites and trials the PG deadlock detector in the §11
probe at W=12 (O2/O6). Expired-`fetching` candidates in the claim
set are reclaims: their attempt accounting is §2.8, applied
inside this same tx.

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
caller input). **Amendment (Batch 1 gate, 2 Jan 2027 — O3;
architecture review §2/§12):** "stored on the claim" needs the
storage named. Today `JobClaim` is `{job_id, fencing_token}` and
the bound's derivation lives in `execute()`'s op mapping
(`nyx-jobs/src/lib.rs:906-921`: absent → 100, 0 → `usize::MAX/4`;
batch ops → `urls.len()`, `:930`). Batch 2 must factor **one**
shared `effective_limits(op, spec)` helper used by both
`execute()` and the cluster claim path, pass the bound explicitly
into `claim_frontier_batch`, and parity-test the two callers —
a cluster-only re-derivation would silently diverge from
single-node semantics. If `effective_n = 0`, the claim returns empty and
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
cannot both admit a third concurrent claim to one host **for the
same job** because admission is serialised by the job-row lock and
the count is read inside the same tx.

**Amendment (Batch 1 gate, 2 Jan 2027 — A2; architecture review
§2/§11, security review §5): the cap is per-(job, host), honestly
scoped.** The mechanism above counts one job's rows under that
job's lock; nothing serialises two jobs against one host, so *N*
concurrent jobs to one host admit up to `2N` concurrent in-flight
fetches (submitter batch-splitting multiplies concurrency
linearly, bounded in total only by submitter page budgets). The
only host-global politeness leg is the fetch-start **interval**
(`host_reservations`, §7). **Decision taken: per-job honesty, not
a cross-job mechanism.** Reason: (i) per-job is exactly today's
in-process semantics (one `Shared`/politeness map per
`run_crawl` invocation, `driver.rs:283,742` — a second job in the
same serve process already gets its own cap), so cluster mode
changes no politeness behaviour a single-node operator does not
already have; (ii) a cross-job cap needs a host-row lock inside
every claim tx (global serialisation per host across jobs, a new
lock-order edge against §2.2's rule, and a `(host, state,
lease_until)` index replacing §2.1's) for a v1 gain the
interval leg already provides in start-rate terms; (iii) FR-4
reads interval-first. Predicate and index therefore stay
**exactly** as written for the per-job scope:
`host_inflight(job_id, host) < $host_cap` over
`idx_frontier_host_inflight (job_id, host, state, lease_until)`.
Every "domain-wide" politeness claim in this document (§7, I8)
must be read as *interval host-global + cap per-(job, host)*;
§7 and I8 are amended to say so. Concurrency consequence stated
for operators: worst-case concurrent fetches to one host =
`host_cap × concurrent jobs against that host`, while fetch
**starts** remain ≥ the reserved interval apart domain-wide.
Batch-2 test obligation: the cross-job behaviour test at §13
(O9) proving both halves.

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

**Amendment (Batch 1 gate, 2 Jan 2027 — O5; architecture review
§2/§3/§10/§12): normative worker-loop sketch.** `architecture.md`
§2.3's loop is adopted normatively here (it was previously only a
sketch this document never adopted): per process,
`cfg.workers` page tasks share one robots cache, one heartbeat
task and one registry heartbeat; the loop rechecks the worker
principal (§5), attempts supervisor claim/takeover for the oldest
queued-or-expired-running frontier job, **seeds before any
frontier claim for that job** (structural guarantee: candidate
selection keys on due frontier rows, which exist only after
seeding; takeover re-seeding is PK-idempotent and must preserve
first-seen depth — `INSERT OR IGNORE`/`ON CONFLICT DO NOTHING`,
never depth overwrite, matching the driver's resume semantics),
picks a running job with due rows rotating oldest-first across
candidates, claims a batch (§2.2), and on an empty batch checks
the terminal predicate (if supervisor) then sleeps **250 ms ±
50 ms jitter** before retrying. The supervisor evaluates the
terminal predicate **after each batch and on each empty claim**
(fresh count, §2.5 above). Per-process event loss is bounded
exactly as single-node: the ≤100-event/1 s unflushed-tail window
(`driver.rs:269-273`) — events are observability, completion is
truth, unchanged. **Liveness duals (stated at the gate,
architecture review §6):** a terminal predicate that becomes true
is acted on within one supervisor lease period (≤180 s) by some
live worker, and host-cap slots free at lease expiry (≤180 s);
neither needs a new invariant number beyond I13 (§12).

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

**Amendment (Batch 1 gate, 2 Jan 2027 — O4; architecture review
§2/§12): EWMA pinned.** α = **0.2**; `m` is measured per page as
fetch-start (after the politeness sleep returns) → `complete_page`
commit wall time, **excluding** politeness sleep, host-reserve
wait and claim time (including them would shrink batches
precisely on polite hosts — a semantic choice, taken here
deliberately); adaptation state is **per task** (each of
`cfg.workers` tasks in a process holds its own EWMA and batch
size, per the `driver.rs:742` precedent). Until a task's first
clean batch completes, batch = start (16); a batch updates `m`
only if it completes without a lease-lost outcome — on
lease-lost, halve per the rule above and do not fold the partial
batch into `m`. `m = 0` (timer resolution) clamps time_cap to 64.

### 2.8 Reclaim attempt accounting — poison termination (A4/I13)

**Amendment (Batch 1 gate, 2 Jan 2027 — A4; architecture review
§5/§11): this section is new.** Today's attempts increment exists
only in `complete_page`'s failure arm (`pg.rs:2339-2340`, SQLite
`lib.rs:2419-2420`; the legacy `complete_frontier` arms are
identical, `pg.rs:2189`, `lib.rs:2235`). A page that kills its
worker process (panic in extraction, OOM on a hostile body) never
reaches `complete_page`: its row returns via lease expiry/reclaim
with `attempts` unchanged, forever — the terminal predicate never
fires, the job never completes, and every worker eventually dies
on the same row. Single-node masks this (a panicking
`process_claim` propagates to `run_crawl`'s first-error join,
`driver.rs:750-777`, and the job fails terminally); the cluster
split removes that terminality. Normative fix, both backends:

- **Where incremented:** inside the claim tx (§2.2), at the moment
  an expired-`fetching` candidate is **reclaimed** — i.e.
  selected for grant after its previous lease expired uncompleted.
  The reclaiming UPDATE sets `attempts = attempts + 1` atomically
  with the grant and returns the incremented value (so a later
  failure-arm increment composes correctly: reclaim to 1, outcome
  failure → 2, requeue; reclaim again → 3, terminal — no double
  count, no lost count). Queued-row grants, renewals (§3.2) and
  graceful releases (§2.5) never increment.
- **Terminal predicate:** if the incremented value reaches the
  bound (`attempts_new >= 3` — the existing hard bound, one bound
  in both backends), the row is **not granted**: the claim tx
  transitions it to `state='failed'`, clears
  `lease_owner`/`lease_until`/`batch_id`, stamps `updated_at`,
  and continues selecting (terminalised rows do not consume
  `effective_n` batch slots; a claim never returns empty merely
  because its first candidates terminalised). The single-statement
  §2.2 shape must implement identical observable semantics
  (bounded terminalisation pre-pass in the same tx, or the loop
  shape — Batch 2 proves whichever shape the §11 probe picks
  against this contract).
- **Dead-letter / failed-row semantics:** terminalisation writes
  the `pages` row the failure arm would have written —
  `(job_id, url, final_url=url, status=NULL, snapshot_id=NULL,
  simhash=NULL, error_kind='lease_expired', fetched_at=db_now)`,
  `ON CONFLICT` upsert as in `complete_page` — so every terminally
  failed row carries exactly one pages row with a named
  `error_kind`, and no dataset item (failure-arm parity). There
  is no separate DLQ table in v1: the failed frontier row +
  its pages row **are** the dead-letter record; the job completes
  with `failed` counted in `frontier_actuals` (§7) exactly as for
  outcome failures. No automatic requeue beyond the bound;
  re-running the work is a new job.
- **Interaction with the rest of §2:** a `failed` row is neither
  `queued` nor `fetching`, so quiescence (§2.5) can now fire
  under arbitrary worker deaths; the `max_pages` arm counts
  `done + fetching` only (§2.3) and is unaffected; the per-row
  fencing token still bumps on grant (§3.3) and the reclaiming
  grant invalidates the dead incarnation exactly as today.
- **Invariant I13** (§12): every frontier row reaches a terminal
  state (`done`/`failed`, or `queued` under a running job) under
  arbitrary worker deaths — reclaim counts as an attempt, and
  the bound is finite in both backends by construction above.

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

**Amendment (Batch 1 gate, 2 Jan 2027 — O1; architecture review
§3/§12): renewal predicates, normative.** The signatures above
drop `now` (correct: DB-clock maths, §3.5); the predicates they
must match are now pinned, and Batch 2 implements exactly these:

- `renew_job_lease`: `UPDATE jobs SET lease_until = db_now + $ttl,
  heartbeat_at = db_now WHERE id = $job AND state = 'running' AND
  lease_owner = $owner AND fencing_token = $token` — 0 rows
  updated is the lease-lost signal (§3.3).
- `renew_frontier_batch`: `UPDATE frontier SET lease_until =
  db_now + $ttl, heartbeat_at = db_now WHERE job_id = $job AND
  state = 'fetching' AND lease_owner = $owner AND
  batch_id = $batch` — returns rows renewed; 0 (or fewer than the
  batch size, per-row fencing having moved) is lease-lost for the
  remainder. `batch_id` restart-uniqueness is §2.1 (O1).
- Personality layer must recheck the live worker principal
  (kind/scope/revoked, §5) **before** calling either renew —
  a revoked stock worker that can renew without recheck never
  loses its batch and voids the ≤45 s revocation bound.
- Residual named: `created_at` ordering (`claim_next_job` and
  frontier claim order) stays app-clock across workers; skew
  reorders FIFO fairness by the skew amount — liveness noise
  only (§3.5), recorded so Batch 2 does not discover it.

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
bump, attempt incremented per §2.8) and/or take over supervision.
Graceful exit releases unprocessed claims explicitly (no attempt
consumed, §2.8); `kill -9` relies on expiry.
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

**Corrections that bind Batch 2 (C4, extended by C9 at the gate,
2 Jan 2027 — A1):** today the token is
discarded in `tick`, the owner string is a shared constant (so a
second coordinator can acquire by the same-owner arm), monitors/
webhook cleanup run in the serve loop regardless of lease
outcome, **and** (C9) the tick-path replay refund never fires
(deterministic id equals replayed id) while `next_due` advance is
unconditional. Therefore Batch 2 cluster mode **must**:

1. pass a **per-process unique owner** (e.g.
   `serve-scheduler-<ulid>`) in cluster mode, so the acquire UPDATE
   genuinely denies a second coordinator's tick until expiry.
   The owner is generated **once per process** and reused on every
   tick of that process — a per-tick ULID would change the owner
   under the holder's own stored token and break item 3's
   revalidation against itself;
2. **revalidate per fire — no discarded token.** `tick` holds the
   acquire token for the whole tick and, before firing **each**
   due schedule (and before the monitor/cleanup gate in item 4),
   revalidates owner + token + unexpired `lease_until` against
   the lease row (the shape `fire_due_schedules` already uses,
   `pg.rs:1129-1150`: token equality and `lease_until >= now`,
   else `LeaseLost`). A mismatch aborts the tick immediately —
   no further fires from a stale holder. This closes the
   tick-outlives-TTL window: entry-only acquire cannot prove
   "only the holder ticks" for a tick listing many due schedules
   or stalled on slow PG past the 60 s TTL;
3. **CAS `next_due` advance.** `update_schedule_next_due` gains an
   expected-value guard — `UPDATE schedules SET next_due = $next
   WHERE id = $id AND next_due = $observed` (both backends) —
   replacing today's unconditional update (`pg.rs:1245-1252`,
   SQLite `lib.rs:3856`). 0 rows affected means a rival tick
   already advanced this schedule: that fire stops (the job may
   already be enqueued; items 5–6 bound the consequence to a
   refunded replay, never a second job or a regressed `next_due`);
4. **gate monitors + webhook cleanup on lease-held** in cluster
   mode (run them only when the tick acquired the lease **and**
   item 2's revalidation still passes at gate time);
5. **created/replayed flag; refund-or-dedupe on replay.**
   `enqueue_job_for_principal` returns `(id, created)` (both
   backends + `AnyStore`): `created=false` iff the idempotency
   replay returned a pre-existing row. On replay the tick
   **refunds its reservation exactly** (`record_delta` by
   `-est_pages`/`-est_requests`) and dedupes by continuing with
   the existing job id — regardless of id equality. This is the
   refund proof (c) claimed and today's `id != job_id` test
   cannot deliver on the tick path (C9). The submit path moves
   to the same flag (equivalent there — replayed id differs from
   the random submit id, `lib.rs:380,412` — but the flag is the
   truth in both paths, not the heuristic);
6. **discriminate `LeaseLost`.** The cluster loop matches the
   tick result: `LeaseLost` ⇒ skip monitors/cleanup, emit the
   item-4 audit transition (§5 matrix) and bump
   `scheduler_lease_lost_total`; other errors ⇒ also skip
   monitors/cleanup (fail-closed: lease state unproven) under a
   distinct error metric. Never the current undifferentiated
   `let _ =` (`nyx-server/src/lib.rs:4287`).

Single-node `serve --mode server` behaviour is unchanged in this
batch's design (unique-owner is a cluster-mode property; the gate
in (2) applies to the cluster loop composition).

**Takeover semantics:** lease TTL 60 s, tick 1 s. A dead
coordinator's lease expires ≤60 s after its last acquire; the
surviving/restarted coordinator acquires (token bump) and resumes
firing. Instants missed while no coordinator held the lease are
skipped, not caught up (existing documented policy, `lib.rs:1104-1106`:
exactly one job per due schedule per tick).

**Double-fire proof (Batch 2 implements; design states the proof,
as amended at the gate, 2 Jan 2027 — A1; architecture review
§4/§11).** The proof as first written here rested on (c) "the
tick's reservation delta is refunded on replay (`lib.rs:1215-1220`)".
**That clause is withdrawn as false on the tick path** (C9,
verified at `8768218`): the refund condition `id != job_id` is
dead when the deterministic tick id equals the replayed row id
(PG `pg.rs:833-837`, SQLite `lib.rs:2699-2703` return the existing
row's id), so today a crash-after-enqueue-before-advance (or any
concurrent second tick) reserves the creator's budget **twice**
for one job, and the single execution's settle (`actual − est`,
`run_worker_once`, `nyx-jobs/src/lib.rs:625-642`) leaves counters
overcharged by exactly the estimate until day rollover. The
security sign-off's §3 repeats the refund claim (`(c) … refunding
the racing reservation`); that sentence is likewise corrected by
this amendment — the architecture review's §4 analysis is the
one the code supports (recorded at §15).

True protection **today**: deterministic job id + DB-UNIQUE
idempotency key (exactly one job row per `(schedule, instant)` —
that half holds) + schedule advance in the common single-ticker
case, with a **budget double-reserve gap** on every replay, and
no protection at all against a tick outliving the TTL (token
discarded) or a regressed `next_due` (unconditional advance).

Corrected proof, resting on the six obligations above: at most
one *effective* fire per `(schedule, instant)` because
(a) unique-owner acquire denies a rival tick until expiry, and
per-fire revalidation (item 2) stops a holder whose tick outlives
the TTL before its next fire; (b) the deterministic job id and
the DB-UNIQUE key `schedule:{id}:{instant}` collapse any residual
overlap to exactly one job row (PK/UNIQUE replay); (c) the
created/replayed flag (item 5) makes the loser's reservation
refund exact — net reserved budget per instant is exactly one
estimate, settled once by the single execution; (d) CAS advance
(item 3) lets exactly one ticker move `next_due` past the
instant and forbids regression (a stale ticker's computed
earlier instant gets 0 rows, never overwrites the winner's later
value). Named Batch 2 tests (§13, O9): two coordinators racing
one due schedule fire exactly one job with exactly one net
reservation; coordinator killed mid-tick (after enqueue, before
advance) refires on takeover and still yields one job and one
net reservation; a tick artificially stalled past TTL fires
nothing after losing the lease; concurrent CAS advances never
regress `next_due`; `schedule:{id}:{instant}` replay returns the
original job id with **counters-exact** budget (capped creator:
used == one estimate before settle, == actuals after) — the
tick-refund exactness test.

## 5. Worker identity

**Ratified: `PrincipalKind::Worker` + single scope `cluster:work`.**

- New `PrincipalKind::Worker` (today: Owner/Agent/Server only,
  `nyx-iface/src/lib.rs:1394-1402`; kind strings in
  `nyx-auth/src/lib.rs:220-232`). Created only by owner/`admin`
  (existing admin gate, `nyx-auth/src/lib.rs:326-327` pattern);
  one principal per worker-process identity (`--worker-id`).
  `kind: worker` cannot be created as owner.
  **Amendment (Batch 1 gate, 2 Jan 2027 — D2/security obligation 3;
  security review §1/§10):** Batch 2 verification duties, pinned
  here so they are not emergent: recheck verifies **kind ==
  Worker AND `cluster:work` present AND not revoked** (today's
  `claim_recheck` checks revoked + budget only,
  `nyx-jobs/src/lib.rs:773-804`); the `"worker"` arm lands in
  `kind_from_str` **before** any worker row can exist (unknown
  kinds default to Agent today, `nyx-auth/src/lib.rs:228-233`);
  worker creation refuses worker principals carrying base scopes
  (`crawl`/`dataset`/… — a Worker with base scopes is an agent
  with a misleading label); and no `dataset`-scope check is
  invented on the completion path — completion controls are
  recheck (stock binary) + fencing (correctness) + PG/S3
  credentials (boundary).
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
  same footing as `serve` **for PG/S3 writes** — **amended at the
  gate, 2 Jan 2027 (D2; security review §2/§10):** overall the
  coordinator is strictly more powerful (coordinator ⊃ worker
  blast radius, §5.1), and docs/runbook must say so plainly or
  operators will under-protect the coordinator. Rotation: create new principal → start
  replacements → revoke old (leases, not principals, own the work;
  no gap).
- **`audit:export` ratified** for Batch 5 (`architecture.md` §5.2):
  read/export audit without principal-admin power; executable scope
  list in `nyx-auth::scopes` is operative; Batch 5 updates it and
  the §10 matrix together.

### 5.1 Credential inventory and asymmetry (D2)

**Amendment (Batch 1 gate, 2 Jan 2027 — D2; security review
§2/§10):** stated here normatively; the Batch 2 composition root
must implement exactly this inventory, and the runbook repeats it.

| Material | Coordinator (`serve --mode cluster`) | Worker (`worker --mode worker`) |
|---|---|---|
| PG credentials (`NYX_DATABASE_URL`) | Yes | Yes |
| S3 credentials (standard AWS env resolution) | Yes | Yes (bucket PUT/GET/HEAD scope where the provider allows) |
| Worker API token (`NYX_WORKER_TOKEN`, `cluster:work` only) | No (never needs one) | Yes — its own principal only |
| Vault passphrase (`NYX_VAULT_PASSPHRASE`; unlock path `nyx-server/src/lib.rs:1358-1365`) | Yes | **No** — worker composition must not construct a vault service |
| LLM provider key/config (`NYX_LLM_API_KEY` / `[llm]`; configured at coordinator startup, `nyx-server/src/lib.rs:543`) | Yes | **No** (§5.2 decision) |
| Session/profile machinery + browser profiles | Yes (coordinator-local, §6/`architecture.md` §2.7) | **No** — composition must not construct a session factory |
| Schedule-firing power (scheduler lease, §4) | Yes | **No** — workers never tick |
| Principal admin (mint/revoke, `admin` scope) | Yes (owner/`admin` callers) | **No** |

Asymmetry, plainly: a compromised coordinator yields vault
unsealing, session hosting, schedule firing in creators' names
(with their budget reservations), the REST/Studio admin surface,
and LLM spend under the configured key; a compromised worker
yields PG/S3 writes as bounded by fencing/PKs in the stock
binary (and arbitrary writes only via raw credentials, §5 trust
boundary). Coordinator ⊃ worker — protect and place it
accordingly (separate host/network policy from worker hosts
where the deployment allows).

### 5.2 Where the `llm:` rung executes in cluster mode (D2 decision)

**Decision (Batch 1 gate, 2 Jan 2027 — D2): coordinator-only.**
Verified against today's code: the `llm:` rung executes only on
the sync REST/MCP extract paths on the `serve` personality
(`nyx-server/src/lib.rs:2263`, `nyx-mcp/src/lib.rs:1636`) via
`JobService::extract_record_llm`, gated on the **caller's**
`llm:egress` scope with caller budget reserve/settle
(`nyx-jobs/src/llm_extract.rs:34-60,169-196`); the frontier
driver's synchronous ladder returns `configuration_required`
for `llm:` (`nyx-extract/src/lib.rs:2810-2813`), so no
worker-side `llm:` execution exists today to preserve.
Normatively in cluster mode:

- Sync `llm:` extract and `answer` stay on the coordinator,
  unchanged: scope, reservation, settlement and ledger rows
  attributable to the requesting principal exactly as today.
- A frontier job (`extract.batch`) whose strategy is `llm:*` is
  **refused at submit** in cluster mode with
  `configuration_required` (503-class, naming this decision) —
  never silently per-page-failed thousands of times by workers,
  and never downgraded to a deterministic strategy (I12).
  Single-node behaviour is unchanged by this decision.
- Workers carry no provider key and never reserve/settle LLM
  budgets. **Budget-attribution consequence:** frontier page
  budgets remain submitter-reserved and supervisor-settled (§7);
  LLM token budgets are consumed only on the coordinator sync
  path by the caller. No split attribution (worker-executed /
  submitter-budgeted) is introduced — that shape would require
  workers to wield the submitter's `llm:egress` authority
  (identities never merge) or a second, worker-held
  `llm:egress`-scoped key per worker host, widening the §5.1
  inventory for every worker. Worker-executed `llm:` may be
  revisited only by a future recorded design with that scope
  split specified; it is not v1.

### 5.3 Audit matrix (D3)

**Amendment (Batch 1 gate, 2 Jan 2027 — D3; security review
§9/§10): normative.** Heartbeat/renewal traffic (job lease,
frontier batch, registry — every 45 s per worker) is **excluded**
from per-op audit rows: at 45 s cadence it would append
~1,920 rows/day/worker of noise burying signal (and hand an
audit-spam lever to any worker). Renewal outcomes are carried by
metrics/registry state (`heartbeat_at`, lease counters), and a
0-row renewal surfaces only through the included events below
(lease-lost transition, fence-denied completion, batch release).
Per-page completions and host-reserve calls are likewise
excluded (pages/dataset rows are the record; reserve clamps are
counted, §7). Included transitions — actor is the **worker
principal id** resolved from the presented token (never the
free-text owner string), except the scheduler row noted:

| Event | Row? | Actor | Action (Batch-2 naming) | Posture |
|---|---|---|---|---|
| Batch/job claim granted | **Included** (per batch/job claim, not per page) | Worker principal | `cluster.claim` | Best-effort + dropped-counter (fencing is the control; audit is attribution) |
| Batch release (graceful/revocation/exit) | **Included** | Worker principal | `cluster.batch_release` | Best-effort + counted |
| Supervisor takeover | **Included** | Worker principal | `cluster.supervisor_takeover` | Best-effort + counted |
| Fence-denied completion | **Included** | Worker principal (claimant of record) | `cluster.fence_denied` | Best-effort + counted (completion already rejected in-tx, §3.4/I3) |
| Revocation detected (worker or submitter recheck) | **Included** | Worker principal | `cluster.worker_revoked` (detail names whose revocation) | Best-effort, failure counted, never silent (existing §5 rule) |
| Scheduler lease-loss **transition** (held → lost, incl. per-fire revalidation failure, §4 item 6) | **Included** | Lease owner string (per-process unique, §4 — the coordinator holds no principal in v1; never the literal `"scheduler"`) | `scheduler.lease_lost` | Best-effort + `scheduler_lease_lost_total` metric; replaces today's swallowed `let _ =` |
| Heartbeat/renewal (any lease), registry upsert, metric-delta flush, per-page completion, host reserve | **Excluded** | — | — (metrics/registry only) | — |

Batch 2 tests: a worker run emits exactly the included rows for
its claim/release/takeover/revocation transitions under its
principal id, and a heartbeat-only soak emits zero audit rows
per renewal (§13).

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
    work at that instant ≤ `W_processes × cfg.workers × batch_max`
    fetched pages — **amended at the gate, 2 Jan 2027 (A3;
    architecture review §6/§11):** the unit is the **task-stream**,
    not the process. Each worker process runs `cfg.workers` page
    tasks (default 4, `nyx-jobs/src/lib.rs:61`; `driver.rs:89,742`),
    each able to hold a full batch, so at the defaults
    (W=3 processes × 4 tasks × batch_max 64) the bound is **≤768**,
    not the 192 originally stated here. The §10 harness pins
    `cfg.workers` and `batch_max` explicitly alongside this
    formula. Plus the documented sync-map remainder class
    (redirect/robots requests counted inside fetch). Asserted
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
  **Amendment (Batch 1 gate, 2 Jan 2027 — D1; security review
  §5/§10): every quantity above is capped.** As first written,
  nothing bounded `interval`, the stored floor, or the accumulated
  `next_start_at`: a buggy worker's huge `delay_secs` or a hostile
  target's robots `Crawl-delay:` (learned by any one worker,
  persisted domain-wide) pushed a host's next start unboundedly
  into the future — a persistent PG-resident fetch lockout
  (single-node's in-memory version at least dies with the
  process). Normative caps, enforced in the §2.1 schema CHECKs
  **and** in the reserve SQL (the claim tx never touches this
  table, §2.2/O2):

  ```
  MAX_INTERVAL_SECS            = 3600     (max effective interval)
  MAX_CRAWL_DELAY_FLOOR_SECS   = 3600     (max stored floor)
  MAX_NEXT_START_HORIZON_SECS  = 86400    (max next_start_at - db_now)
  floor_new   = LEAST(GREATEST(floor_old, observed_floor, 0), 3600)
  interval    = LEAST(GREATEST(delay_secs, floor_new, 0), 3600)
  next_new    = LEAST(GREATEST(db_now, next_start_at) + interval,
                      db_now + 86400)
  ```

  Constants are named in `nyx-store` (both backends use the same
  values in their CHECKs and SQL) and are not operator-raisable
  past these maxima in v1. Justification: shipped politeness
  defaults are 1 s (`driver.rs:87`, `nyx-jobs/src/lib.rs:62`) and
  realistic `Crawl-delay:` values are single-digit seconds; a
  3,600 s floor already means one fetch start per host per hour —
  beyond any useful crawl cadence (a 100-page single-host crawl
  would take >4 days), so larger values are hostile/buggy input,
  not politeness. The 86,400 s horizon bounds queue accumulation
  from many simultaneous reserves (at max interval, 24 queued
  slots) to one day worst-case, drained by time passing. A
  reserve whose unclamped value would exceed the horizon clamps
  (availability over strict spacing at pathological depth only)
  and increments a `nyx_host_reserve_clamped_total` counter —
  counted, not per-row audited (§5.3). Negative inputs clamp to
  0. Liveness note: a host stay parked at the horizon by repeated
  clamped reserves still drains in ≤24 h and never grows past it.
- **Robots cache per-worker (accepted v1 limit, stated honestly):**
  each worker fetches `robots.txt` once per host per TTL
  (6 h definitive / short negative, `ROBOTS_TTL`,
  `nyx-fetch/src/lib.rs:38`) and honours identical rules within
  TTL staleness. Domain-wide politeness in cluster v1 =
  **per-(job, host) in-flight cap (§2.4, as amended by A2) +
  host-global fetch-start reserve (above)** — the cap is
  per-job (concurrency to one host ≤ cap × concurrent jobs);
  only the interval is domain-wide. It is *not* rules sharing,
  and docs must not claim shared robots state. A PG robots cache was considered and rejected for v1
  (invalidation plumbing in the hot path to save a 6-hourly text
  fetch).

## 8. Failure semantics

| Failure | Behaviour (cluster v1) | Data safety |
|---|---|---|
| Worker death (`kill -9`) | Heartbeats stop; batch + supervisor leases expire ≤180 s; peers reclaim (token bump) / take over. Graceful exit releases unprocessed claims; kill-9 relies on expiry | No committed data lost; refetch of in-flight pages only (measured, §10) |
| Worker partition (PG reachable, coordinator unreachable) | Workers keep claiming/completing via PG (coordinator is not in the page path); API/scheduling unavailable, crawl progress continues | Full |
| **Coordinator death** | **Decision: workers continue** claiming/completing running jobs to completion (supervisor duties are worker-transferable, §2.5); no guard of "drain current batches only" applies. No new schedule fires until a coordinator restarts and takes the lease (§4). Submits fail fast at the API layer. *Argument:* PG is the control plane and fencing — not coordinator liveness — is the safety mechanism; drain-only would strand batches until expiry for zero safety gain and slow every coordinator restart | Full; schedules delayed, never doubled (§4 proof as amended by A1: unique owner + per-fire revalidation + CAS advance + created-flag dedupe) |
| Second coordinator | Scheduler lease denies its tick (§4 unique owner); submits safe via DB uniques; sessions split by process (runbook warns) | Full |
| PG unavailable/slow | **Fail closed:** claims/completions/reserves fail; workers back off under the pinned error policy (**amended — O7; architecture review §5/§12:** continue looping (never exit on transient PG loss — compose `restart:` policy is not the retry mechanism), backoff capped ~5 s with jitter (claim polls must not hammer a recovering PG; today's 100 ms serve retry at `nyx-server/src/lib.rs:4330` is single-node behaviour, not the cluster worker policy), renewal failures during the outage count as lease-lost per §3.2 and stop that batch's new page work; workers hold no locks that outlive their txs, so a PG outage strands nothing once PG returns (leases expire/reclaim normally). Blob bytes already landed for an uncommittable page become orphans (§8 GC). **Never** fall back to local SQLite in cluster mode — startup already refused it (§9), and a runtime backend switch would split the control plane | Full |
| Poison page / URL loop | Fetch deadline + size caps bound the network side; attempts cap (3, `pg.rs:2340`) terminally fails the row **including on the reclaim path (amended — A4, §2.8)**: a page that kills its worker process never reaches `complete_page`, so its expired lease increments `attempts` at reclaim and terminally fails (`failed` + `lease_expired` pages row) at the bound. A panicking page task kills its task loudly (batch released/expired; expiry then reclaim-counts per §2.8) instead of corrupting shared counters — panic isolation means no counter corruption and bounded retries, **not** in-task recovery. Link loops collapse on the frontier PK; depth/scope gating unchanged | Row terminally failed (`done`/`failed` terminal per I13); job continues and completes |
| Lease-expiry storm (many workers die together) | Reclaim is pull-based and token-guarded; storm cost is refetch duplication bounded by in-flight batches (§7 formula as amended by A3, with W = dead processes × `cfg.workers` × batch_max), measured by the kill leg (§10). No thundering-herd guard beyond claim jitter/backoff — PG row locks serialise claims per job | Full (I2/I10/I13) |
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
  **Amendment (Batch 1 gate, 2 Jan 2027 — A6; architecture review
  §8/§11): the atomicity sentence above is false for today's
  code and is corrected here, not silently.** `init_schema_inner`
  executes each version's statements in **autocommit on the pool**,
  then marks the version in a separate statement (PG
  `pg.rs:677-802`; SQLite `lib.rs:1576`ff) — only the v4 schedules
  rebuild is transactional (`pg.rs:705-735`, SQLite equivalent).
  A crash mid-version today leaves partial DDL, safe only because
  the statements are `IF NOT EXISTS`/pragma-guarded idempotent —
  resumable, never atomic. Normative Batch 2 semantics:
  **one transaction per version** (DDL + `schema_migrations` mark
  in the same tx) on both backends (PG DDL is transactional;
  SQLite runs the version on one pooled connection tx, the v4
  rebuild pattern), with exactly two documented exceptions:
  (i) the v12 `host` backfill (§2.1) runs in bounded PK-cursor
  chunk commits **between** the DDL tx and the mark tx —
  resumable-not-atomic by construction (predicate `host=''`,
  deterministic recomputation from `url`; crash leaves DDL applied
  but unmarked, re-run no-ops the DDL and resumes the backfill,
  mark only after backfill completes); (ii) a `CREATE INDEX
  CONCURRENTLY` step, if the runbook/probe ever chooses it, must
  run outside a tx and is then idempotent-resume
  (`CREATE INDEX IF NOT EXISTS`, mark after) — the default remains
  the in-tx build under the maintenance-window rule below.
  Crash-resume of the backfill and of a mid-version kill are
  Batch 2 contract tests (§13/O8).
  Coordinator/worker startup keeps auto-migrating (`init_schema()`
  at `build_state`, `nyx-server/src/lib.rs:539`; PG mirror
  `pg.rs:655`) **under the same advisory lock** — Batch 2 fixes
  today's unlocked concurrent-init race (correction noted in
  `architecture.md` §2.11) and adds a concurrent-init contract
  test. Large-table index builds (`CREATE INDEX` non-concurrent)
  pause frontier writes; runbook: migrate with workers stopped.
- **Downgrade guard (amended at the gate, 2 Jan 2027 — A6;
  architecture review §8/§11): the tolerated-list rule as first
  written is withdrawn as incoherent for shipped binaries.** A
  list inside a binary cannot make that binary tolerate a schema
  newer than it knows: the already-shipped v11 binary cannot list
  v12. Coherent rule, per version pair (DB max `M`, binary known
  max `K`):
  - `M > K`: **always refuse startup** — typed storage error
    naming both versions and the restore instruction below.
    No tolerated list, no warn-and-continue mode, in either
    direction of the pair (v11 binary vs v12 DB refuses; a future
    binary vs a still-newer DB refuses identically). `--check`
    reports "ahead" distinctly from "behind" (non-zero either
    way).
  - `M ≤ K`: binary runs and auto-migrates forward under the
    advisory lock (upgrade path, not a downgrade).
  - **Rollback across a schema bump = restore**, never "old
    binary on new DB": restore the pre-upgrade backup pair
    (backup rule below: `pg_dump` at T_db, blob snapshot at
    T_blob ≥ T_db) **and** the binary matching the restored
    schema. Recorded pre-guard residual: binaries shipped before
    this guard (today's v11 line) silently ignore a newer schema
    instead of refusing — operators must not roll a pre-guard
    binary back across the v12 bump; the runbook states this
    until pre-guard binaries age out. Batch 2's guard binds every
    binary built with it; the §13 downgrade test seeds
    `schema_migrations` at v12 against a known-max-11 store and
    asserts refusal naming both versions.
- **Zero-worker signal (amended — O7; architecture review §1/§12):**
  jobs submitted to a coordinator with no workers running sit
  `queued` indefinitely — correct fail-closed semantics, but it
  must be a first-class signal: human `doctor` warns "queued
  jobs, zero live workers" (registry freshness, §5.4 of
  `architecture.md`), while `doctor --health` must **not** fail
  on zero workers (compose would restart-loop a healthy
  coordinator). `/healthz` stays information-free (spec).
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
  **Amendments (Batch 1 gate, 2 Jan 2027 — A5; architecture review
  §7/§11):**
  - **External-validity bound (explicit).** The fixture runs at
    `politeness_delay_secs = 0` over ≥200 hosts: it measures
    PG/claim-path scaling only. The 0.75 linear-ish claim proves
    **nothing** about politeness-bound production crawls, where
    throughput is governed by hosts × interval and additional
    workers idle at the reserve; politeness-bound workloads
    scale with hosts, not workers. Batch 6 exit wording must
    carry this bound verbatim wherever the ratio is quoted.
    (Expectation, not a threshold: 1M pages at Batch-0-comparator
    rates is ~1–2 h; at 50 pps it is ~5.5 h and would segment.)
  - **Segmentation mechanism across ephemeral CI containers
    (specified; "resume-by-job-id" alone does not work across
    GitHub jobs — the PG service container and SeaweedFS data die
    with the job).** A scored 1M leg may segment only at
    **graceful segment boundaries**, with this carry:
    1. *Boundary protocol:* workers stop gracefully at a recorded
       page-count/wall threshold and release unprocessed batches
       (no kill-9 at a scored boundary — the kill leg stays
       intra-job, §10.6); coordinator stops after workers.
       In-flight rows, if any survive (worker death during
       shutdown), are recorded in the manifest with their
       `max(lease_until)`; the next segment must not claim that
       job until DB-clock now exceeds it (leases expire/reclaim
       normally, §3 — no force-expiry).
    2. *Carry format* (one artefact per segment,
       `cluster-segment-<n>.tar.zst`): `pg.dump` (`pg_dump -Fc`
       taken first, workers stopped — T_db), then the blob carry
       (T_blob ≥ T_db per §9: the SeaweedFS data directory from
       its mounted volume, tarred after the dump), the segment's
       fixture access-log slice, and `manifest.json`:
       `{job_id, segment, fixture_seed, code_sha, harness_sha,
       pages_done, pages_failed, frontier_counts_at_boundary,
       max_lease_until, phase_ms{claim,reserve,fetch,blob,tx,
       extract}, segment_wall_secs, access_log_slice_sha256}`.
    3. *Resume:* the next job restores `pg.dump` into a fresh
       PG 17, restores the SeaweedFS data dir **before** starting
       the blob service, regenerates the identical fixture (same
       seed), and resumes the **same `job_id`** — supervisor
       re-seeds idempotently (§2.5/O5), expired rows reclaim
       (§2.8), `queued` rows claim normally. No state is carried
       in harness memory; the dump + blob dir + manifest are the
       whole carry.
    4. *Cumulative recomputation:* page/dataset/frontier counts
       are read from the restored DB (authoritative, never summed
       from manifests); phase splits and wall time are summed
       across segment manifests with per-segment rows printed and
       restore overhead reported separately — a segmented run is
       never worded as one uninterrupted run, and invariants
       1–6 (§10) are asserted once, after the final segment,
       over the merged access log (distinct URLs over the
       concatenation of slices; `extra_fetches` recomputed on the
       merge).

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
    §2.8 — not §2.8 of this document: a worker claims only hosts
    it currently owns in-flight);
    same invariants, different mechanism — recorded as the gate
    decision, not silently swapped.
  - If PG serialises below the §10 ratio at W=3 with either shape
    (pps/worker(3) < 0.75× pps/worker(1) on the micro-bench): batch
    sizing bounds [4,64] are revisited **by recorded amendment
    before** the scored run — never tuned after it.
- Results recorded as design evidence (run ID + artefact) in the
  Batch 2 status entry; probe code lives in the bench harness only,
  labelled as such.
- **Amendments (Batch 1 gate, 2 Jan 2027 — O2/O6; architecture
  review §1/§2/§10/§12): probe completion, normative before
  dispatch.**
  - **Lock-wait instrumentation is named** (the >25% threshold
    above is unfalsifiable without it): lock-wait share is
    measured by **PG wait-event sampling** — the harness polls
    `pg_stat_activity` every 10 ms during each leg and reports
    `wait_event_type = 'Lock'` samples over active samples for
    claim backends (the threshold applies to this share);
    harness-side per-claim wall timing (queueing + execution) is
    reported separately and never conflated with lock-wait.
    `pg_stat_statements` is not assumed present in the service
    container (it is not enabled by default); if the harness
    enables it bench-only, its numbers are reported as a
    secondary series, not the gate.
  - **Same-job concurrent-complete leg added:** W ∈ {3, 12},
    claims stubbed/loopback fetch, full `complete_page` path
    under same-job concurrency — gating the `seq_counters`
    scope-row contention (`pg.rs:2407`) and per-link insert loop
    that the claim-only shape cannot see. If this leg binds at
    W=3, the §10 ratio failure cause is recorded from this leg,
    not discovered at scored-run time.
  - **Pool sizing pinned and recorded:** per-process PG pool
    defaults (8 connections, `PG_DEFAULT_MAX_CONNECTIONS`,
    `pg.rs:34`; coordinator likewise) via the Batch-2
    `NYX_PG_MAX_CONNECTIONS` env (`connect_with`, `pg.rs:56`),
    and the bench PG container's `max_connections` must exceed
    the summed pools at the largest leg (W=12 × 8 + coordinator
    8 = 104 > PG's default 100 — the harness sets ≥200
    bench-only). Actual values are recorded in the probe
    artefact; an unrecorded pool change invalidates comparison
    across legs.
  - **Deadlock trial (O2):** the W=12 leg runs long enough to
    give the PG deadlock detector a clean trial under the §2.2
    lock-order rule; any detected deadlock fails the probe leg
    and blocks the claim-shape decision until dispositioned.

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
| I5 Schedules fire at most once per instant | **Amended (mechanism, gate-amended A1)** | Exactly one job row per instant holds today via deterministic job id + idempotency UNIQUE; the budget half did **not** hold on tick replay (refund dead, C9) and `next_due` could regress (unconditional advance). Cluster mode: unique-owner acquire + per-fire revalidation + CAS advance + created-flag refund (§4). Proof tests §13. |
| I6 No dangling snapshots | **Ratified** | Blob bytes before referencing tx on every worker (`driver.rs:430-434` → `complete_page`); orphans GC'd (§8). |
| I7 After cancel commit: zero appends | **Amended (not yet true)** | **Not guaranteed today** (C5): `complete_page` lacks the job-state check in both backends. Adopted as a Batch 2 obligation (§3.4): job-state check inside claim tx (P1) **and** complete tx. Frontier-batch interaction, spelled out: pages committed *before* the cancel commit remain and are charged via `frontier_actuals` at cancel-settle; pages in `fetching` at cancel commit may finish fetching (blob may land → orphan) but their completion tx observes `state != 'running'` and appends nothing; unclaimed `queued` rows are never claimed (P1). Cancel-after-commit test §13. |
| I8 Politeness: interval domain-wide, cap per-(job, host) | **Amended (scope — A2 decision)** | Fetch-start **interval** is domain-wide (§7 reserve, host-global, capped per D1); the in-flight **cap** (§2.4) is per-(job, host) — concurrency to one host ≤ cap × concurrent jobs. Robots *rules* remain per-worker cached (§7) — I8 must not be read as shared rules state or a cross-job cap. |
| I9 Budgets: atomic holds, bounded overshoot | **Ratified with numbers (units amended — A3)** | Bound fixed in §7: 0 beyond `max_pages`; ≤ processes × `cfg.workers` × batch_max (≤768 at W=3 defaults: 3 × 4 × 64) charged beyond estimate at a cancel/revoke instant; settle-to-actuals once by the I4 winner. |
| I10 Worker death is liveness-only | **Ratified** | Expiry + reclaim (§3.6/§2.8); refetch duplication measured (§10.5), never denied. Liveness duals stated (§2.5): terminal predicate acted on ≤ one supervisor lease period (≤180 s) by some live worker; host-cap slots free at lease expiry (≤180 s). |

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
- **I13 (new, gate amendment A4) Reclaim terminates.** Every
  frontier row reaches a terminal state under arbitrary worker
  deaths: reclaim of an expired-`fetching` row increments
  `attempts` inside the claim tx (both backends), and at the
  bound (3) the row terminally `failed`s with its `lease_expired`
  pages row instead of being granted again (§2.8). A
  process-fatal poison page therefore kills at most the bound
  number of attempts, not the job.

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
- I5: §4 proof tests **as amended by A1** — two coordinators/one
  due schedule → one job and exactly one net reservation (capped
  creator, counters-exact); kill mid-tick → takeover refire →
  still one job, one net reservation
  (`schedule:{id}:{instant}` replay returns original id via the
  created/replayed flag, reservation refunded exactly); tick
  stalled past TTL fires nothing after lease loss (per-fire
  revalidation); concurrent CAS advances never regress
  `next_due`; expiry takeover fires next instant once.
- I6: blob-before-tx crash-window test (complete tx aborted ⇒
  blob orphan exists, no snapshot row references it).
- I7: cancel-during-batch test: cancel commits while a batch is
  `fetching`; zero dataset appends after the cancel commit;
  pre-cancel pages charged exactly once at cancel-settle:
  `cluster_cancel_after_commit_zero_appends`.
- I8: **per A2's choice, both halves** — single job, 3 workers,
  one host, cap 2 + interval Δ: max concurrent in-flight ≤2 for
  that job and fetch-starts ≥Δ apart domain-wide in the fixture
  access log; **cross-job leg:** two concurrent jobs, same host,
  cap 2 each → up to 4 concurrent in-flight (cap is per-(job,
  host)) while fetch-starts across **both** jobs remain ≥Δ apart
  (interval is host-global). Test name must assert the cross-job
  behaviour matching A2, not a domain-wide cap (O9).
- I9: overshoot assert at W=3 under the A3 formula
  (processes × `cfg.workers` × batch_max = 768 at pinned
  defaults) in the PG contract suite, harness numbers pinned.
- I10: §10 kill-9 leg (invariants 1–4 hold; time-to-reclaim reported).
- I13: poison-reclaim termination (A4/O9) — a row whose processing
  kills its worker process every attempt reaches `failed` with
  attempts == 3 and its `lease_expired` pages row, the job
  completes, and no fourth grant occurs; both backends.
- I11/I12: refusal tests below (incl. `llm:` frontier refusal, §5.2).

**Migration tooling tests (as amended — A6/O8; architecture
review §8/§12):** `nyx store migrate --check` exit codes (behind
and ahead distinguished); migrate idempotent re-run; concurrent-init
race (two processes initialise simultaneously — advisory lock
serialises); per-version tx atomicity (kill mid-version ⇒ version
unapplied and unmarked, re-run clean) **and** v12 backfill
crash-resume (kill mid-backfill ⇒ `host=''` remainder resumes,
mark only after completion); downgrade guard (**no tolerated
list**: binary known-max v11 vs DB at v12 → refusal naming both
versions, §9 as amended); **seeded-upgrade legs on BOTH backends**:
populated v10 DB → v11 and populated v11 DB → v12 (pre-existing
snapshots/jobs/frontier intact, origins writes/visibility work,
seeded frontier rows with `host=''` backfilled — closes security
residual (iv) and QA's dataless-fixture note on PG **and** SQLite);
SQLite exact-version asserts extended to **[1..12]** (today
[1..11] at Batch 0).

**Refusal-path tests:** SQLite + `--mode cluster` startup refusal
(exit 3, `configuration_required` text §9); local-FS blobs +
cluster refusal; render-`always` frontier submit refused 503 in
cluster mode, accepted (unchanged) single-node; revoked worker
cannot claim/renew/commit (current page may land, remainder
released — §5); unauthenticated worker cannot claim; worker with
only `cluster:work` cannot submit/schedule/admin (403s);
**`llm:` frontier submit refused 503 in cluster mode (§5.2),
sync `llm:` extract/`answer` unchanged on the coordinator with
caller-attributed budgets; worker personality with LLM/vault env
present constructs no provider/vault/session surface (§5.1);
host-reserve caps (D1): hostile `delay_secs`/robots floor cannot
push `next_start_at` past db_now + 86,400 or the floor past 3,600,
clamp counter increments; audit matrix (D3): claim/release/
takeover/revocation/fence-denied/scheduler-lease-loss rows emitted
under the worker principal id, heartbeat-only soak emits zero
per-renewal audit rows (§5.3).**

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
before the claim shape is committed to (§11 thresholds, as
completed by O2/O6).

**Batch-2 entry obligations — architecture O1–O9 (folded at the
gate, 2 Jan 2027; source: `reviews/architecture-batch1-signoff.md`
§12 — one line each, none diluted; normative text at the §-refs):**

- **O1** Renewal predicates pinned (§3.2: state+owner+token;
  fetching+owner+batch_id), `batch_id` restart-uniqueness via
  per-process ULID (§2.1), `created_at` app-clock residual named
  (§3.2/§3.5).
- **O2** Global lock-order rule recorded (§2.2: jobs → frontier;
  `host_reservations`/`seq_counters` never inside claim txs;
  complete frontier → jobs safe because claim never waits) and
  deadlock-trialled in the §11 probe at W=12.
- **O3** Shared `effective_limits(op, spec)` for `execute()` and
  cluster claims with parity test (§2.3); bound passed explicitly
  into `claim_frontier_batch`.
- **O4** Batch EWMA pinned (§2.7: α=0.2, fetch-start→commit scope
  excluding politeness sleep/reserve/claim time, per-task state).
- **O5** Normative worker loop adopted (§2.5: candidate rotation
  oldest-first, seed-before-claim, 250 ms ± jitter empty sleep,
  supervisor predicate cadence, depth-preserving re-seed,
  ≤100-event loss bound) and the `process_claim` seam's full
  parameter set named (§1 item 5).
- **O6** Probe completed (§11: wait-event-sampling lock-wait
  instrumentation named; same-job concurrent-complete leg at
  W ∈ {3,12}; pool sizing pinned/recorded — 8/process, PG ≥200
  bench-only at W=12).
- **O7** Worker error policy pinned (§8: continue + ~5 s capped
  jittered backoff, renewals-as-lease-lost during outage; §9:
  human `doctor` warns on zero workers, `doctor --health` does
  not fail on it).
- **O8** Migration tests on both backends (§13 above: seeded
  v10→v11 and v11→v12 legs, SQLite [1..12] exact asserts,
  concurrent-init, downgrade refusal, per-version tx + backfill
  crash-resume per A6).
- **O9** §13 proof tests as named **plus** tick replay-refund
  exactness with capped creator (A1, I5 above), reclaim-termination
  poison test (A4, I13 above), and the cross-job host-cap test
  matching A2's per-job choice (I8 above).

**Batch-2 entry obligations — security §10 (folded at the gate,
2 Jan 2027; source: `reviews/security-batch1-signoff.md` §10;
D1–D3 themselves are recorded at §7/§5.1–5.2/§5.3 above):**

- **S-O1** Per-process unique scheduler owner + lease-gated
  monitors/cleanup in cluster mode, landed **before**
  `--mode cluster` is claimable in any artefact; §4/§13
  double-fire + duplicate-webhook proof tests (with A1's
  revalidation/CAS/created-flag).
- **S-O2** I7 job-state check inside the `complete_page` tx, both
  backends; I3 fence-denied completion counted/audited (§5.3).
- **S-O3** Worker recheck (kind=Worker + `cluster:work` + not
  revoked) at claim, heartbeat/renewal and supervisor takeover;
  `"worker"` arm in `kind_from_str`; worker-creation validation
  (admin-only, no base scopes); `cluster:work` §10-matrix row
  landing with the scope (§5).
- **S-O4** `renew_job_lease`/`renew_frontier_batch` only behind
  that recheck; DB-clock lease maths on new PG paths (§3.2/§3.5).
- **S-O5** v12 `final_url` on both backends under the security
  review §8 conditions (principal-filtered either-column match
  only; no unscoped-fallback growth; A-redirects-to-B cross-match
  contract test; widened resolution shape) + PG v10→v11 seeded
  fixture and v11→v12 (§13/O8).
- **S-O6** Startup refusals (SQLite, local-FS), downgrade guard
  (A6 form), locked migrate + concurrent-init test; render-`always`
  frontier 503; worker-composition surface denials (no
  sessions/vault/LLM provider, §5.1–5.2), testable by construction
  and by the §13 scope-denial tests.
- **S-O7** §11 claim-path probe run and shape decision recorded
  before claim-path code is committed to; interim S3-orphan GC
  duty/cadence stated in the runbook until Batch 5 GC (§8).

## 14. Scope exclusions restated

No cluster code in Batch 1. No Redis required path. No official
Helm chart (F-2). No multi-coordinator active-active beyond the
tolerated-second (§1.4). No worker RPC (§1.1). No render dispatch
to workers (§2.6 — registry may advertise `render: false`). No
shared robots-rules cache (§7). Database-clock lease maths only on
new PG cluster paths (§3.5). Session hosting stays coordinator-
local. Single-node behaviour unchanged except the QA-D2 comment
fix (Step 0) — in particular `WorkerConfig` defaults (C7).
**Gate amendments (2 Jan 2027) add to the exclusions:** no
cross-job in-flight cap in v1 (per-(job, host) only, A2 — §2.4);
no `llm:` execution on workers and no worker-held LLM keys
(coordinator-only, D2 — §5.2, frontier `llm:` refused at submit);
no per-renewal audit rows (D3 matrix, §5.3); no tolerated-versions
downgrade list (A6 — §9).

---

## 15. Amendment log — Batch 1 gate (2 January 2027)

Dated amendment log for the gate amendments applied above.
Original text remains in place where quoted as withdrawn;
amendment blocks marked "Amendment (Batch 1 gate, 2 Jan 2027 …)"
are the normative reading. Sources committed at `213ffda`:
`reviews/architecture-batch1-signoff.md` (FINAL NO convertible YES
on A1–A6; O1–O9 at its §12) and
`reviews/security-batch1-signoff.md` (FINAL YES conditional on
D1–D3; seven Batch-2 obligations at its §10). Every code citation
in A1–A6/D1–D3 was re-verified against the tree at `8768218`
before amending (maintainer-machine rule: no local builds).

| # | Amendment | Where | Reviewer ref |
|---|---|---|---|
| A1 | §4 double-fire proof rewritten: proof (c) (tick replay refund) withdrawn as false on the tick path (deterministic id = replayed id; `lib.rs:1124,1215`, `pg.rs:833`, `lib.rs:2699` — new register row C9); true current protection stated (deterministic id + UNIQUE key + advance, budget double-reserve gap); Batch-2 obligations: per-fire token revalidation, CAS `next_due`, created/replayed flag with refund-or-dedupe, LeaseLost discrimination, stable per-process owner | §0.2 C9, §4 | Architecture §4/§11 |
| A2 | Per-job honesty chosen over a cross-job cap: cap per-(job, host), interval host-global; predicate + `idx_frontier_host_inflight (job_id, host, state, lease_until)` match the chosen scope exactly; choice + reason recorded (today's per-`run_crawl` semantics; host-row lock cost) | §2.4, §2.1, §7, I8 (§12) | Architecture §2/§11; security §5 |
| A3 | Overshoot bound corrected to task-stream units everywhere stated: processes × `cfg.workers` × batch_max = 768 at W=3 defaults (3 × 4 × 64), harness pins both numbers | §7, §8 storm row, I9 (§12), §13 | Architecture §6/§11 |
| A4 | Poison termination designed as invariant **I13**: reclaim counts as an attempt (incremented in the claim tx, both backends, at expired-`fetching` grant); `attempts ≥ 3` terminalises to `failed` + `lease_expired` pages row (dead-letter record, no separate DLQ); terminal-predicate interaction specified | §2.8 (new), §3.6, §8, I13 (§12), §13 | Architecture §5/§11 |
| A5 | §10 completed: politeness-0 external-validity bound stated (claim scoped to politeness-free fixtures; polite crawls scale with hosts, not workers); segmentation across ephemeral CI containers fully specified (graceful boundary protocol, `pg.dump` + SeaweedFS-dir + `manifest.json` carry, same-`job_id` resume, cumulative recomputation / merged-log invariants) | §10 | Architecture §7/§11 |
| A6 | §9 corrected: today's init is per-statement autocommit (only v4 rebuild transactional) — Batch 2 normative is one tx per version (DDL+mark) with the v12 backfill resumable-not-atomic and any `CONCURRENTLY` index idempotent-resume; downgrade guard made coherent (always refuse `M > K`, no tolerated list; cross-bump rollback = backup-pair restore + matching binary; pre-guard shipped-binary residual named) | §9, §13/O8 | Architecture §8/§11 |
| D1 | `host_reservations` caps chosen + justified: max interval 3,600 s, max `crawl_delay_floor_secs` 3,600 s, horizon clamp `next_start_at ≤ db_now + 86,400 s` — enforced in schema CHECKs and reserve SQL (`LEAST` formulae), named `nyx-store` constants, clamp counter | §2.1, §7, §13 | Security §5/§10 |
| D2 | Credential inventory + asymmetry (coordinator ⊃ worker table) stated; **`llm:` decision: coordinator-only** (verified: sync REST/MCP only today; frontier driver `llm:` is `configuration_required`); frontier `llm:` refused at submit in cluster mode; budget attribution consequences recorded (no worker-executed/submitter-budgeted split) | §5 (trust bullet, §5.1, §5.2), §13, §14 | Security §2/§10 |
| D3 | Audit matrix stated: heartbeat/renewal (and per-page/reserve traffic) **excluded** (~1,920 rows/day/worker otherwise); claim/batch-release/supervisor-takeover/fence-denied/revocation/scheduler-lease-loss-transition **included** under the worker principal id (scheduler row under the per-process lease owner — coordinator holds no principal in v1) | §5.3, §13 | Security §9/§10 |
| O1–O9 | Architecture §12 obligations folded undiluted (one line each, §13) **and** woven normatively into §1/§2.1/§2.2/§2.3/§2.5/§2.7/§3.2/§8/§9/§11 | §13 | Architecture §12 |
| S-O1–S-O7 | Security §10 Batch-2 obligations folded (one line each, §13), D1–D3 recorded at §7/§5.1–5.3 | §13 | Security §10 |

**Reviewer claim found wrong (recorded, code governs):** the
security sign-off §3 states the schedules protection includes
"(c) … replay returning the original id and refunding the racing
reservation (`pg.rs:817-833`; `lib.rs:1215-1220`)" and "(d)
`next_due` advance removes the instant" as holding today. The
refund half is false on the tick path (A1/C9 above: `id != job_id`
never fires when both are the deterministic id), and (d) holds
only absent overlapping tickers (unconditional advance can
regress). The architecture review's §4 analysis is correct on
both points; the security review's §3 judgement (design closes
F-7 as a Batch-2 obligation, correctly sequenced) is unaffected
once A1's mechanisms replace its proof (c)/(d). No other
reviewer claim was found contradicted by code on re-verification
(C1–C7, attempts arms, autocommit init, kind-default, events
window, `llm:` sync-only execution, heartbeat arithmetic all
confirmed at the cited locations).

**Gate state after these amendments:** architecture NO→YES on
A1–A6 **pending chief verification of this text** (conversion is
the chief's, not this document's); security YES (conditional)
recorded with D1–D3 now in the design. No Batch 2 code lands on
the basis of this log alone.

---

*End of Batch 1 cluster design (as gate-amended 2 January 2027).
Sign-offs: chief-briefed after this document lands; not
self-certified here.*
