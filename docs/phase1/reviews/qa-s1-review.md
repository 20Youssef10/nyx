# QA review — Spike S1 test-design adequacy (read-only)

**Scope reviewed:** `docs/phase1/spike-s1-plan.md` (exit criteria at lines 49–56),
`crates/nyx-store/src/lib.rs`, `crates/nyx-store/src/bin/nyx-s1-harness.rs`,
`crates/nyx-store/tests/spike_s1.rs`, CI matrix in `.github/workflows/rust.yml`.
Commit context: `d0f3d85`. No code was run (`cargo` prohibited by local rules);
CI run 49162354027 is therefore **not** used as evidence here — a green run would
prove these tests pass as written, not that they are adequate to the criteria.

**Overall verdict: HOLD — do not declare the S1 exit gate on this test suite
alone.** The sequential/outcome assertions are sound, but the plan's race,
fencing-completion and recorded-numbers requirements are only partially
exercised, and the plan file itself still records nothing (all boxes unchecked,
"prototype not yet implemented", `spike-s1-plan.md:51-62`).

## 1. Criterion → test mapping: would the test fail if violated?

### 1a. Zero double-fired schedules — `scheduler_fires_exactly_once_under_race` (`spike_s1.rs:73-132`)

What it genuinely catches: second live owner denied the lease (`:89-93`),
exactly 3 jobs for instants T0/T0+10/T0+20 (`:96-100`), non-owner fire →
`LeaseLost` (`:103-106`), takeover after manual lease expiry with a higher
token (`:110-119`), final row count 3 (`:126-130`).

Weak / self-fulfilling points:

- **It is not a race.** Both `Store`s (`:76,81`) are awaited strictly
  sequentially in one task — no spawn, no barrier. Nothing interleaves between
  the multi-statement sequence in `fire_due_schedules` (lease `SELECT` at
  `lib.rs:523`, schedule `SELECT` at `:541`, per-instant `INSERT` at `:559`,
  `next_due` `UPDATE` at `:574`), which is **not** wrapped in a transaction.
  The plan requires "two ticker processes race … for 60 simulated minutes"
  (`spike-s1-plan.md:38-39`); the test covers 3 instants, sequentially.
- **`refired == 0` (`:124`) is near-tautological.** The first fire advances
  `next_due` to T0+30 (`lib.rs:571-578`), so the second fire's
  `next_due <= now` filter (`:543`) excludes the window entirely. Even with
  the idempotency keys removed, `refired` would still be 0. The test never
  asserts `next_due`, and never resets it to re-present the same instants, so
  it does not isolate the `schedule:{id}:{instant}` key mechanism (`:557`)
  that the design actually relies on under a true race or a crash between
  insert and watermark update. The deterministic `job_{sid}_{due}` id
  (`lib.rs:558`) is a second, redundant guard that also masks key failures.
- **Stale-ticker fencing is untested:** after B takes over, A never attempts
  to fire with its old token. The lease check happens once per call
  (`lib.rs:523-540`); a ticker paused mid-call can keep inserting after losing
  the lease. Outcome is saved by `INSERT OR IGNORE`, but fencing is not proven.

### 1b. Atomic claim (plan `spike-s1-plan.md:40-41`) — `claim_race_is_exactly_once` (`spike_s1.rs:34-71`)

Would catch a deterministic logic bug (same row returned twice → duplicate
insert into the `HashSet` fails at `:67`; total ≠ 50 fails at `:70`). But all
8 tasks share **one** `Arc<Store>` (`:37,54`), hence one pool and — critically —
one `write_lock` mutex (`lib.rs:93,174`) acquired by every claim (`:287`).
Claims are serialised in-process before SQL runs, so a hypothetical
read-then-write claim would also pass. The test therefore does not exercise the
multi-process property it names. Mitigating factor: by inspection the claim is
a single guarded `UPDATE … RETURNING` (`lib.rs:291-307`), which SQLite executes
atomically per statement — the mechanism is sound, but the *test* adds little
evidence beyond sequential correctness. The expired-running reclaim branch
(`lib.rs:298`) is not exercised here (fixed `T0`, TTL 60, so reclaim is
impossible); it is only exercised live by the kill test.

### 1c. Zero duplicate dataset items after kill-9 — `kill9_resume_has_zero_duplicates` (`spike_s1.rs:172-252`)

Strongest evidence in the suite: a real child process (`:182-197`), parent
observes ≥10 committed items before killing (`:201-211`), `Child::kill`
(`:212`), a differently-owned restart (`worker-2`, `:216`) that must wait out
the 1s lease, then exactly 100 rows / 100 distinct keys and
`integrity_check == "ok"` (`:246-251`).

Weak points:

- **Duplicates are structurally impossible regardless of resume logic:**
  `PRIMARY KEY (job_id, url_key)` (`lib.rs:143`) plus `INSERT OR IGNORE`
  (`:392-394`) mean even a worker restarting from item-0 produces 100/100.
  The test proves *no loss, no hang, lease reclaim in real time* — valuable —
  but "zero duplicates" is guaranteed by schema, not demonstrated by the
  resume behaviour.
- **Kill point is almost never mid-write.** The harness sleeps 10 ms between
  single-statement appends (`nyx-s1-harness.rs:64`); writes occupy a tiny
  fraction of wall time, so the kill lands between items. Crash-atomicity of
  an in-flight write transaction (WAL rollback of a torn append) is therefore
  rarely, if ever, exercised.
- **Completion semantics are unasserted.** The harness discards both the
  `append_dataset_item` bool (`nyx-s1-harness.rs:61-63`) and the
  `complete_job` bool (`:67`); the test checks process exit success (`:233`)
  but never the job row (`state = 'completed'`, owner, token). A stale-token
  completion returning `false` would still pass.
- **Read-then-append window untested concurrently:** the worker derives
  `url_key` from a `dataset_count` read (`:55-59`) then appends. Two live
  workers on one job (possible only after lease-expiry takeover) would both
  derive the same key; the PK makes this wasteful-but-safe here, and the next
  count read self-corrects. The kill test never runs concurrent appenders, so
  this reasoning is by-inspection only. Note `append_dataset_item` takes **no
  fencing token at all** (`lib.rs:373-380`) — a zombie worker whose lease was
  stolen can still append. Whether that is acceptable is a design decision the
  spike should record; no test pins current behaviour.

### 1d. Bounded `SQLITE_BUSY` — `busy_is_bounded_then_recovers` (`spike_s1.rs:134-170`)

Catches: `StoreError::Busy` (not panic/other) on one write path (`:158`), and
eventual success after the lock is released via a fresh call (`:166-169`).

Weak points:

- **Non-production configuration:** 50 ms busy timeout / 2 retries (`:152`)
  vs production defaults 5 s / 5 retries (`lib.rs:151`). Theoretical
  production worst case ≈ 6 attempts × 5 s + backoffs (25+50+100+200+400 ms,
  `lib.rs:211`) ≈ **30.8 s per operation** — never measured, and the plan
  requires "worst-case wait measured and recorded" (`spike-s1-plan.md:53-54`).
  Nothing is recorded anywhere.
- **`< 5 s` elapsed (`:160`) is ~20× slack** over the expected ~225 ms
  (3×50 ms + 75 ms backoff). It catches infinite retry (eventually) but proves
  nothing about the intended bound, and would pass even if retries never
  happened (immediate `Busy` also satisfies it). There is no
  retry-then-succeed-within-one-call case, no retry-count evidence, no
  assertion that the failed attempt left **no partial row**, and no
  `integrity_check` in this test (plan requires it, `:47`).
- **Only `enqueue_job` (keyless) is exercised.** Other writes retry
  (`claim`, `append`, `fire`, `acquire`, `complete`), but `create_schedule`
  bypasses `retry_busy` entirely (`lib.rs:454-466`) — an inconsistency no test
  pins. The header claim at `spike_s1.rs:7-10` ("guarantees … carry over to
  the multi-process shape") overstates: single-statement atomicity carries
  over, multi-statement sequences (fire, enqueue-with-key `lib.rs:241-259`)
  do not automatically.

### 1e. Lease expiry + fencing documented — **not met as written**

Plan requires documented behaviour "with the chosen timeouts (heartbeat
interval, lease TTL) as Phase 1 constants" (`spike-s1-plan.md:55-56`). No such
constants exist: TTLs are caller-supplied parameters (`lib.rs:284,475`) with
divergent test values (job 60 s at fixed `T0`, scheduler 1000 s, harness job
1 s / scheduler 30 s). There is **no job-lease renewal/heartbeat function** —
`heartbeat_at` is written once at claim (`lib.rs:293`) and never updated, so a
live worker running longer than its TTL can be stolen from; `complete_job`
after expiry still succeeds if nobody claimed (only takeover increments the
token, `:294`). Scheduler renewal via re-acquire increments the fencing token
on *every* renewal (`:488`), not only per takeover as the plan describes
(`spike-s1-plan.md:28`) — behaviour is exercised by the ticker harness
(`nyx-s1-harness.rs:77-83`) but nowhere documented or pinned by a test.
Boundary semantics are inconsistent-looking and undocumented: reclaim needs
`lease_until < now` (`:298,490`) while fire accepts `lease_until >= now`
(`:533`). Doc comments in `lib.rs` describe fencing intent (`:316-317`,
`:469-471`, `:503-508`) — partial credit — but the exit criterion requires
chosen, recorded constants, and the plan checkboxes remain unticked.

## 2. Race realism summary

| Aspect | Claim test | Scheduler test | Kill test |
|---|---|---|---|
| Processes | 1 (8 tasks, 1 `Store`, 1 mutex) | 1 (2 `Store`s, sequential awaits) | 2 real child processes (worker only) |
| DB-level contention | Masked by in-process mutex | None (no overlap in time) | Real (parent reads, child writes) |
| Ticker process (`nyx-s1-harness.rs:72-85`) | — | **Never spawned by any test** | — |

True multi-process behaviour is proven only for: process death, lease-expiry
reclaim at 1 s TTL (coarse — poll loop + 120 s deadline prove "eventually",
not the expiry boundary), and per-item commit visibility across processes.

## 3. Flake risks

- **Kill test deadlines are generous** (60 s / 120 s, `spike_s1.rs:201,217`)
  — low flake risk on content, but failures are slow and opaque: first-worker
  stderr is nulled (`:193-194` hides the harness's own `eprintln!` diagnostics
  at `nyx-s1-harness.rs:52,68`), and the first poll loop (`:202-211`) never
  checks the child is still alive, so an early worker panic surfaces only as a
  60 s timeout. The final `second.wait()` (`:232`) has no deadline at all.
  No per-test or per-job timeout exists in CI (`rust.yml:54-72` has no
  `timeout-minutes`), so a hang burns the whole job.
- **`Child::kill` is not SIGKILL on Windows** — it is `TerminateProcess`.
  Abrupt enough for WAL purposes, but the macOS/Windows legs (matrix at
  `rust.yml:60`) do not prove identical signal semantics; the test comment
  claiming SIGKILL (`spike_s1.rs:200,212`) is Unix-only.
- **Busy holder URL:** `format!("sqlite://{}?mode=rwc", db.display())`
  (`:141`) embeds a raw OS path — backslashes/colons on Windows and any spaces
  in `TMP` will break sqlx URL parsing. `Store` itself correctly uses
  `SqliteConnectOptions::filename` (`lib.rs:162-167`); the holder should too.
- **`BEGIN EXCLUSIVE` holder is same-process** (`:142-150`), whereas the plan
  specifies a third process (`spike-s1-plan.md:45`). SQLite locking behaviour
  is process-associated to a degree on Unix VFS and differs on Windows, so
  same-process contention is an imperfect model of cross-process contention.
  The zero-row `UPDATE schedules SET enabled = enabled` (`:147`) relies on
  statement-level lock acquisition — works, but brittle as a lock-holding
  idiom; holding the lock via an inserted row would be sturdier.
- **Temp DBs are never cleaned up** (`temp_db`, `:20-30`, only pre-cleans).
  Uniqueness (pid + nanosecond nanos + per-test tag) makes collisions
  unlikely, so this is litter on developer machines and leaked `-wal/-shm`
  files rather than a correctness flake; ephemeral CI runners hide it.
- **Strengths to keep:** claim/scheduler tests use fixed simulated `T0` via
  explicit `now` parameters — fully deterministic, no sleeps. No ports are
  used anywhere. The 5 s busy bound has enough slack not to flake; its problem
  is weakness, not flakiness.

## 4. Missing cases the plan implies (smallest additions, described not implemented)

**P0 — gate-closing:**

1. **Stale job fencing completion:** claim by A at `T0`; claim same job by B
   after expiry (simulated `now` — no sleeping needed); A `complete_job` with
   old claim → `false`, row still `running`/B-owned; B completes → `true`.
   Same for `fail_job`. Pins `lib.rs:355-356`.
2. **Stale scheduler token:** A acquires, lease expires, B acquires; A fires
   with token 1 → `LeaseLost`, zero jobs inserted, `next_due` unchanged.
   Also pin renewal semantics: same-owner re-acquire (token increments today)
   — either document as intended or change, but test whichever is decided.
3. **True concurrent scheduler race:** two separate `Store`s (or the unused
   ticker harness processes) released from a barrier over ≥60 simulated
   instants; assert total jobs == instants and distinct idempotency keys.
   Include a watermark-reset variant (reset `next_due` to window start after
   first fire, simulating crash before watermark update) to prove the
   idempotency key — not the watermark — prevents duplicates.
4. **Busy recovery within one call + recorded bound:** release the holder
   mid-retry and assert the *same* `enqueue_job` eventually succeeds with
   exactly one row; assert no row after the failed call and
   `integrity_check == "ok"`; record the production-config worst case
   (≈30.8 s theoretical, `lib.rs:151,211`) in the plan and either accept it
   explicitly or reduce defaults. Also pin `create_schedule` behaviour under
   lock (currently unretried).
5. **Record the exit evidence:** tick the boxes at `spike-s1-plan.md:51-56`
   with measured numbers and chosen constants (job TTL, scheduler TTL,
   heartbeat interval — which first requires a renewal API or an explicit
   "no heartbeat in spike; TTL must exceed max job duration" decision).

**P1 — cheap, high-value:**

6. **Multi-`Store` claim race:** 8 separate `Store` instances (own pools/
   mutexes) with a barrier, mirroring §1b; plus reclaim boundary cases
   (`lease_until == now` vs `< now`) to pin `lib.rs:298`.
7. **Kill-test assertions:** final job `state/owner/fencing_token`; exact key
   set `item-0..item-99` and contiguous `seq`; harness exits non-zero if
   `complete_job` returns `false`; forward child stderr on failure; poll
   `try_wait` in the first loop too. Optionally a no-sleep variant or repeated
   kill cycles to raise mid-write-kill probability.
8. **`max_per_schedule` cap:** fire with cap 2 over 6 due instants → 2 fired,
   `next_due` advanced by exactly 2 intervals; cap 0 → 0 fired, unchanged.
9. **Job lease renewal** (requires the missing API): renew extends
   `lease_until`/`heartbeat_at`, blocks stealers until new expiry, stale-token
   renewal rejected.
10. **Zombie appender decision test:** after takeover, stale owner's
    `append_dataset_item` — pin current (accepted) or fenced (rejected)
    behaviour per the design decision in §1c.

## 5. Verdict per exit criterion (`spike-s1-plan.md:51-56`)

| # | Criterion | Verdict | Basis |
|---|---|---|---|
| 1 | Zero double-fired schedules | **Partially proven** | Sequential exactly-3 proven (`spike_s1.rs:96-130`); concurrent/process race, stale-token and watermark-reset cases absent; `refired==0` masked by watermark + deterministic job id (§1a) |
| 2 | Zero duplicate dataset items after kill-9 | **Partially proven** | Real kill/resume reaches exactly 100 distinct + integrity ok (`:246-251`); duplicates structurally impossible via PK (`lib.rs:143`), mid-write kill rarely exercised, completion state unasserted (§1c) |
| 3 | Bounded `SQLITE_BUSY` → `storage_busy`, worst-case measured/recorded | **Partially proven** | One op, non-prod config returns `Busy` <5 s then recovers (`:152-169`); production worst case (~30.8 s) unmeasured/unrecorded; several ops untested, `create_schedule` unretried (§1d) |
| 4 | Lease expiry + fencing documented with chosen timeouts as constants | **Not proven** | No constants, no heartbeat/renewal for jobs, boundary semantics undocumented, plan boxes unticked and status stale (`spike-s1-plan.md:51-62`); doc comments only partial (§1e) |
| — | (Supporting, plan `:40`) Double-claim exactly-once + stale completion rejected | **Partially / Not proven** | Claim partition proven only under in-process mutex (`spike_s1.rs:34-71`); stale completion rejection has **no test at all** (§1b, §4.1) |

**Readiness recommendation:** HOLD the S1 exit declaration. Land P0 items
4.1–4.5 (deterministic `now`-parameterised tests — no new infrastructure
needed), record measured numbers and chosen constants in
`spike-s1-plan.md`, then re-review. The underlying mechanisms (single-statement
atomic claim, PK/idempotency guards, WAL) look sound by inspection; the gap is
evidential, not necessarily design.
