# Spike S1 — Storage & execution ownership (Phase 1 entry gate)

**Question.** On one SQLite database, can `nyx serve` (scheduler), a stdio
`nyx mcp`, and short-lived CLI personalities coexist such that: schedules
fire exactly once, jobs are claimed exactly once by whoever is alive,
writes serialise per process with bounded `SQLITE_BUSY` retry, and a
`kill -9` mid-crawl loses nothing and duplicates nothing
(roadmap Phase 1; data-model §6)?

**Why it gates Phase 1.** ADR-0005 is Accepted on the *direction* (no
file-lock; WAL arbitrates; atomic claims; scheduler lease) — this spike
proves or falsifies the mechanism before `nyx-jobs`/`nyx-store` build on it.

## Prototype scope (smallest valuable slice)

In `nyx-store` (sqlx, SQLite backend only) + a spike harness binary:

1. Tables: `jobs(id, op, state, spec, idempotency_key UNIQUE, lease_owner,
   lease_until, heartbeat_at, fencing_token, created_at, updated_at)`,
   `job_events(job_id, seq, kind, payload, created_at)`,
   `scheduler_lease(id=1, owner, lease_until, fencing_token)`,
   `dataset_items(dataset, seq, url_key UNIQUE-in-job, snapshot_id)`
   (minimal shapes from data-model §6 — full schema is Phase 1 proper).
2. `claim_next_job(conn, owner)`: single guarded
   `UPDATE … WHERE state='queued' AND (lease_until IS NULL OR lease_until < now)
   RETURNING …` — no read-then-write race.
3. `fire_due_schedules(conn, owner)`: acquire/renew scheduler lease
   (fencing token increments per takeover), insert due jobs with
   idempotency keys derived from (schedule_id, scheduled_instant).
4. Writer discipline: per-process `Mutex` around writes + `busy_timeout`
   + bounded retry (e.g. 5 × exponential backoff) → retryable
   `storage_busy` error (api-spec §8), never partial writes.
5. Harness: two processes (serve-like ticker + worker-like claimer)
   against one temp DB file; worker appends dataset items as it goes.

## Test plan (CI, Linux first; macOS/Windows cells per NFR-10 rule)

- **Double-fire:** two ticker processes race `fire_due_schedules` for
  60 simulated minutes → each scheduled instant inserted exactly once.
- **Double-claim:** N claimers, M jobs → each job claimed by exactly one
  owner; fencing token rejects a stale owner's completion write.
- **Kill -9:** harness worker SIGKILLed mid-batch (in CI: spawn child,
  kill via libc signal, restart) → resumed run has zero duplicate
  `dataset_items` (unique url_key per job) and leases expire/renew cleanly.
- **Busy bounds:** writer held with `BEGIN EXCLUSIVE` by a third process →
  contenders fail retryable within the bound, then succeed after release;
  no panics, no corrupted DB (`PRAGMA integrity_check` ok).

## Exit criteria (all must hold; record exact numbers in this file)

- [x] Zero double-fired schedules across the race test.
- [x] Zero duplicate dataset items after kill -9 + resume.
- [x] `SQLITE_BUSY` retries bounded and surfaced as `storage_busy`; worst-case
      wait measured and recorded.
- [x] Lease expiry + fencing behaviour documented with the chosen timeouts
      (heartbeat interval, lease TTL) as Phase 1 constants. *(Environment
      constants recorded below are partial: busy constants are fixed;
      heartbeat-interval/TTL Phase 1 constants remain TBD — see semantics
      note. Exit declaration withheld pending integration review.)*

**Failure handling.** Any criterion missed → re-plan per roadmap Phase 0
precedent: amend data-model §6 / ADR-0005 execution text *before* engine
work proceeds; do not paper over with a file-lock model (explicitly banned).

## Evidence recorded (14 Dec 2026)

CI (Rust workflow, all five jobs green on each run):
[49168632478](https://github.com/20Youssef10/nyx/actions/runs/49168632478)
(first fully green Phase 1 run),
[49169470575](https://github.com/20Youssef10/nyx/actions/runs/49169470575)
(first `--locked` run with committed `Cargo.lock`),
[49172488184](https://github.com/20Youssef10/nyx/actions/runs/49172488184)
(QA P0 gap-closer tests green on ubuntu/macos/windows).

Per criterion (`crates/nyx-store/tests/spike_s1.rs`):

1. **Zero double-fired schedules.** Sequential exactly-3 + non-owner
   `LeaseLost` + takeover (`scheduler_fires_exactly_once_under_race`);
   stale-token fire rejected, zero jobs, `next_due` unchanged
   (`stale_scheduler_token_fire_rejected`); two-Store barrier race over
   60 instants at one `now` — one winner inserts 60, loser `LeaseLost`,
   60 jobs / 60 distinct idempotency keys
   (`scheduler_race_multi_store_fires_exactly_once`); watermark reset by
   hand then re-fire inserts 0 — the idempotency key, not the watermark,
   blocks duplicates (`idempotency_isolation_after_watermark_reset`).
2. **Zero duplicate dataset items after kill -9.** Real child-process
   kill/resume: exactly 100 rows / 100 distinct keys, integrity ok
   (`kill9_resume_has_zero_duplicates`). Mechanism note (QA): the
   `(job_id, url_key)` primary key makes duplicates structurally
   impossible; the test proves no loss, lease reclaim and cross-process
   commit visibility.
3. **Bounded `SQLITE_BUSY`.** Production constants now named in code:
   `DEFAULT_BUSY_TIMEOUT_MS = 5_000`, `DEFAULT_MAX_RETRIES = 5`
   (`nyx-store` `connect()`). Theoretical worst case per write under
   permanent contention: (5+1) × 5s + backoffs (25+50+100+200+400ms)
   = **30,775ms** (`worst_case_busy_wait_ms`, pinned by
   `production_busy_budget_is_recorded`). Behaviour tests:
   `busy_is_bounded_then_recovers` (50ms/2 config, theoretical 225ms,
   asserts `Busy`, no partial row, `create_schedule` equally retried)
   and `busy_recovers_within_single_call` (100ms/5 config, exclusive lock
   released ~300ms into the ~1.4s budget, the same enqueue then succeeds
   with exactly one row).
4. **Lease expiry + fencing semantics.** See below. Stale-owner
   completion/failure rejected after takeover, current owner succeeds
   (`stale_job_fencing_completion_rejected`); multi-Store barrier claim
   race is exactly-once without the in-process mutex
   (`claim_race_multi_store_is_exactly_once`).

### Lease boundary semantics (as implemented and tested)

- Expiry is **strict**: a lease is reclaimable/takeoverable iff
  `lease_until < now`. At `now == lease_until` the lease is still valid
  (`fire_due_schedules` accepts `lease_until >= now`; claim reclaim and
  scheduler takeover require `< now`).
- Fencing: every takeover increments `fencing_token`; completion,
  failure and firing require the current owner + token. Stale holders
  get `Ok(false)` / `Err(LeaseLost)` and change nothing.
- **Heartbeat/renewal is explicitly out of spike scope**: there is no
  renewal API; `heartbeat_at` is stamped at claim only. A job must
  finish within its TTL or be reclaimable (fencing then rejects its
  stale completion). Phase 1 constants are **TBD from these S1
  numbers**: job lease TTL (spike tests: 60s simulated; harness worker:
  1s), scheduler lease TTL (spike tests: 1000s simulated; harness
  ticker: 30s with re-acquire/renewal-by-reacquire, which increments
  the token), and a heartbeat interval if renewal is added in Phase 1
  proper.

**Status:** prototype implemented and evidenced as above (14 Dec 2026).
S1/Phase 1 **exit is not declared here** — that waits for integration
review of QA + security closure.

## Addendum (15 Dec 2026, Batch 1.5 R3d): blob fsync dropped

S1's kill-9 guarantees are *process-crash* guarantees. Per-blob
`fsync` before rename bought power-loss durability only, at
~15 worker-ms/page measured on the throughput path (blob phase
59% of store time in the R3 probe). `put_blob` is now rename-only
(temp file + atomic rename; the DB transaction still commits only
after the rename, and a crash before commit orphans the blob for
GC rather than dangling a row). The accepted power-loss window —
a committed snapshot row whose blob was lost in an OS crash before
page-cache writeback — is made observable by `Store::health()`
(missing-blob count, swept at crawl startup in `crawl_seeds`).
Reinstating fsync is a one-line reversal if a deployment ever
requires power-loss durability over throughput.
