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

- [ ] Zero double-fired schedules across the race test.
- [ ] Zero duplicate dataset items after kill -9 + resume.
- [ ] `SQLITE_BUSY` retries bounded and surfaced as `storage_busy`; worst-case
      wait measured and recorded.
- [ ] Lease expiry + fencing behaviour documented with the chosen timeouts
      (heartbeat interval, lease TTL) as Phase 1 constants.

**Failure handling.** Any criterion missed → re-plan per roadmap Phase 0
precedent: amend data-model §6 / ADR-0005 execution text *before* engine
work proceeds; do not paper over with a file-lock model (explicitly banned).

**Status:** planned 13 Dec 2026; prototype not yet implemented.
