# Nyx — Phase 4 Batch 1 architecture sign-off review (cluster design gate)

> **Reviewer role:** System Architect, gate review (adversarial).
> **Subject:** `docs/phase4/cluster-design.md` (884 lines, landed at
> `8768218`) as amended by the §0.2 corrections register, against
> `docs/phase4/architecture.md`, `docs/phase4/PHASE4.md` Batch 1 +
> Flags F-5/F-7, and the code at `8768218`.
> **Method:** read-only. No edits to code, no commits from this
> review, no local builds/tests (maintainer-machine rule). Read-only
> `gh` used once: run `53225702293` verified **success** at headSha
> `8768218d9d76ef2f4b2f41e966f4e25a28e24a7d` (push event) — the tree
> judged below is the green tree.
> **Gate effect:** per `PHASE4.md` Batch 1 acceptance, this record
> and the security record are the two halves of the gate; no Batch 2
> commit lands before both are committed.

## Verdict summary

| Section | Verdict |
|---|---|
| 1 Topology (PG control plane, one coordinator) | **PASS with findings** — sound at stated scale; one honesty condition |
| 2 Claim path (locking, predicates, batch sizing) | **CONDITIONAL** — mechanism sound, three predicates/parameters underspecified |
| 3 Fencing / leases / heartsbeeps | **CONDITIONAL** — core sound; renewal guards and batch-id uniqueness unstated |
| 4 Scheduler analogue (F-7) | **FAIL as written** — proof (c) is demonstrably false; mandates right, proof incomplete |
| 5 Failure semantics | **CONDITIONAL** — coordinator-death story coherent; poison-page reclaim loop is a liveness hole |
| 6 Invariants I1–I12 | **CONDITIONAL** — I8 scope false, I9 formula wrong unit, I13 missing |
| 7 Scaling pre-registration (F-5) | **CONDITIONAL** — numbers sound, segmentation mechanism and external-validity bound missing |
| 8 Migrations | **CONDITIONAL** — atomicity claim false for today's structure; downgrade-guard semantics incoherent for shipped binaries |
| 9 Corrections register C1–C7 | **VERIFIED** (C4 verified but incomplete — see §4) |
| 10 Refactor / probe residual risk | **CONDITIONAL** — seam underspecified; probe misses same-job completion contention |

**FINAL: NO — not yet.** Batch 2 entry is **refused on the design as
written**, convertible to YES on recorded text amendments A1–A6
(§11) plus the Batch-2 obligation list (§12). No amendment requires
re-opening a settled decision; all six are corrections of false or
missing statements the gate exists to catch. Findings A1–A4 are
correctness defects in the design's own proofs, not taste disagreements.

---

## 1. Topology — PASS with findings

**PG-as-control-plane, no RPC: viable at the stated scale, and the
right default.** The arithmetic the design never quite states, done
here: at the Batch 0 comparator (~160 pps single-node) and a
plausible PG cluster path of 200–600 pps, per-page PG work is
claim (1 tx / batch of 16–64) + host reserve (1 single-statement tx) +
blob PUT (S3, off-PG) + `complete_page` (1 tx, several statements —
touch `pg.rs:2261`, pages upsert `:2288`, frontier update `:2304`,
snapshot insert `:2389`, seq allocation `:2408`, dataset insert
`:2409`, per-link inserts `:2427`). That is ~400–1,200 short tx/s at
the top of the range — unremarkable for PG 17 on local sockets. A
coordinator-push model would not remove the complete/reserve txs; it
would only add an RPC hop and a coordinator bottleneck in front of
them. Pull-based claiming is also the backpressure-correct shape
(workers claim only when idle). Empty-claim polling at
250 ms ± jitter across, say, 12 tasks is ~48 empty claim tx/s when
idle — bounded and stated in `architecture.md` §2.8, though
`cluster-design.md` itself never pins the empty-poll interval
(§12 obligation). The one real serialisation points are the job-row
lock in the claim tx (short, per job) and the existing
`seq_counters` scope row inside `complete_page` (`pg.rs:2407-2408`, one
row per job, locked to tx end) — the latter predates the cluster
and is **not** in the §11 probe load shape (probe measures claims;
same-job completion contention at W=12 is a `complete_page` property).
Condition O6 (§12): add a same-job concurrent-complete leg to the probe.

**Split-brain / tolerated second coordinator: tolerated is the right
word, but the hazard window is understated.** See §4 for the full
analysis; in short, with today's constant owner both coordinators
tick alternately, and even after the mandated unique-owner fix a
tick that outlives the 60 s TTL admits a concurrent second ticker.
The design's safety then rests entirely on idempotency — which its
own proof misstates (A1).

**Internal pool OFF by default: honest, with one missing surface.**
Jobs submitted to a coordinator with no workers running sit `queued`
indefinitely. That is the correct fail-closed semantics (nothing
executes without a claimant; fencing makes a later start safe), and
it matches single-node-with-serve-stopped behaviour. The gap is
operational honesty: nothing in the design surfaces "queued jobs,
zero live workers" as a first-class signal. `/healthz` is
information-free by spect (`nyx-server/src/lib.rs:244-250`) and must
stay so; the signal belongs in `doctor` (warning line) and the
`nyx_cluster_workers_active` gauge (already designed, Batch 5).
Condition O7: pin that `doctor --health` does **not** fail on zero
workers (compose would restart-loop a healthy coordinator), while
human `doctor` warns. Design text currently silent — amendment-level
only because Batch 6's healthcheck depends on the answer.

## 2. Claim path — CONDITIONAL

**Lock ordering: safe as specified, but the design never states the
rule it relies on.** Claim tx order is jobs row → frontier rows
(`cluster-design.md` §2.2). The §3.4 obligation adds a jobs-row check
*inside* `complete_page`, whose tx currently touches the frontier row
first (`pg.rs:2261-2279`, SQLite `lib.rs:2340-2359`) — i.e. complete
order becomes frontier → jobs. A cycle would need the claim tx to
*wait* on a frontier row held by a completing tx; it cannot, because
selection is `SKIP LOCKED` (`pg.rs:886` today, §2.2). Cancel locks
only the jobs row. `host_reservations` must stay a standalone
single-statement tx (reserve-before-fetch, §7) and must never be
touched inside claim/complete txs — the design implies this
("one atomic PG update per page fetch") but does not state the
global lock-order rule. Condition O2: Batch 2 records the rule
(jobs → frontier; host_reservations and seq_counters never locked
inside claim txs; complete tx order frontier → jobs is safe *because*
claim never waits) and the deadlock detector gets a clean trial in
the §11 probe at W=12.

**Single-statement vs loop: deferring to the probe is sound —
with a measurement caveat.** Schema choices (host/priority/batch_id
columns, both indexes) are identical under either shape, so the
deferral cannot invalidate schema made now (subject to A2's index
consequence if the cap goes cross-job). The fallback is honestly
cost-free: C2 verified — PG already loops LIMIT-1 in one tx
(`pg.rs:2049-2083`). But the §11 thresholds name "lock-wait >25% of
claim-tx time" without stating how lock-wait is measured (no
`pg_stat_statements` in the service container by default; harness-side
statement timing conflates queueing with execution). Condition O6
covers it: probe must name its lock-wait instrumentation before
dispatch, or the threshold is unfalsifiable — the exact failure
F-5 exists to prevent, one level down.

**`max_pages` predicate: exact, modulo where the bound lives.**
§2.3's `effective_n = min(requested, max(0, bound − done − fetching))`
under the job-row lock is correct and strictly stronger than the
driver's in-process `done_total` gate (`driver.rs:609,630`). But
"the effective bound the supervisor derived at claim time, stored
on the claim" (§2.3) names no storage: `JobClaim` today is
`{job_id, fencing_token}`. The bound's derivation lives in
`execute()`'s op mapping (`nyx-jobs/src/lib.rs:906-921`: absent →
100, 0 → `usize::MAX/4`; batch → `urls.len()`, `:930`). If the
cluster claim path re-derives it differently, single-node and
cluster semantics diverge silently. Condition O3: one shared
`effective_limits(op, spec)` helper used by both `execute()` and
the cluster claim path, bound passed explicitly into
`claim_frontier_batch`, parity-tested.

**Per-host cap predicate: exact per job, false as "domain-wide".**
§2.4 counts `host_inflight(job_id, host)` — per (job, host), under
that job's row lock. Two jobs to one host each admit 2 → 4 concurrent
in flight to the host, while §7 and I8 claim domain-wide politeness.
The fetch-start *interval* (`host_reservations`, host-global) **is**
domain-wide; the in-flight *cap* is not. This is amendment A2 (§11):
either scope I8 honestly to "cap per job + interval global" (my
recommendation for v1; also matches FR-4's interval-first reading),
or specify a cross-job mechanism (which needs a host-row lock in
the claim tx and a different index). The design must pick before
Batch 2 writes the predicate; today it claims both.

**Batch sizing: formula given, algorithm not quite.** §2.7 pins
start/grow/halve/clamps but not: EWMA α or window; whether `m`
includes politeness sleep + reserve wait (including it shrinks
batches precisely on polite hosts — arguably right, but it is a
semantic choice an implementer should not invent); per-task vs
per-process adaptation state (with `cfg.workers=4` tasks per process,
`driver.rs:742` precedent). Condition O4: pin α (0.2 is fine),
measurement scope (fetch-start → complete-commit wall, excluding
politeness sleep), per-task state. Small, but "implement without
inventing" is the gate's standard and three constants is three too many.

## 3. Fencing / leases — CONDITIONAL

**Renewal guards are implied, not stated — pin them.** The new
signatures (§3.2) drop the `now` parameter (correct under DB-clock
maths, §3.5), but the predicates are nowhere written normatively.
Required, and condition O1: `renew_job_lease` matches
`state='running' AND lease_owner=$owner AND fencing_token=$token`
(0 rows = lease-lost signal, §3.3's intent); `renew_frontier_batch`
matches `state='fetching' AND lease_owner=$owner AND batch_id=$batch`
— and **batch_id must be unique across process restarts** (today's
sketch `<worker_id>:<n>`, §2.1, collides after restart when `n`
resets; add a per-process ULID/epoch component). The zombie-renewal
race itself is sound: renewal after reclaim matches zero rows
because reclaim bumped the token and changed owner/batch; renewal
after expiry but *before* reclaim legitimately extends (token still
current) — fencing keeps this safe either way. Expiry semantics
unchanged: strict `lease_until < now` (`lib.rs` claim SQL,
`pg.rs:977`), equality still valid — S1 boundary preserved. The
300 → 180 change is correctly cluster-config-only (C7 verified
against `nyx-jobs/src/lib.rs:59`; driver default 30 s at
`driver.rs:88` untouched).

**DB-clock scope: stated, with one residual the design should name.**
New PG paths (claim/renew/registry) on `clock_timestamp()`; caller
`now` retained for `next_attempt_at`/backoff and `created_at`. The
residual: `created_at` ordering (`claim_next_job` ORDER BY
`created_at`, `pg.rs:978`; frontier claim order) is app-clock across
workers — skew reorders FIFO fairness by the skew amount. Liveness
noise only, as §3.5 says, but Batch 2 should not discover it: O1
includes the sentence.

**Terminal predicate vs live batch leases: sound.** Supervisor
completion requires `queued==0 && fetching==0` on a fresh count
(§2.5, driver's rule at `driver.rs:650-652`). A row under a live
batch lease is `state='fetching'`, so the predicate cannot fire
while any worker holds work that could enqueue links (link enqueue
folds into `complete_page`, `pg.rs:2426-2441`). Expired-but-unreclaimed
`fetching` rows also block — correct, they are reclaimable work.
The `max_pages` arm (`done >= bound`) firing with `queued>0` leaves
rows under a completed job; claim predicate P1 (`state='running'`)
makes them unclaimable — parity with today's driver stop
(`driver.rs:609`). One cadence gap: §2.5 says the supervisor
"watches" the predicate but never says *when* a pure page-worker
process checks it (after each batch, per `architecture.md` §2.3's
loop sketch — which `cluster-design.md` nowhere normatively
adopts). Folded into O5 (normative worker-loop sketch).

**`complete_page` job-state check (I7/C5): sound if placed right.**
C5 verified absent in both backends (§9). §3.4's placement (inside
the completion tx, serialised against cancel's jobs-row UPDATE)
narrows the cancel-append window to tx serialisation order, which
is exactly right: appends before the cancel commit stand and are
charged by cancel's `frontier_actuals` settle (`nyx-jobs/src/lib.rs:467-486`
reads actuals after `cancel_job`; a page whose complete tx locks the
jobs row first commits before cancel proceeds, and is then counted).
Condition O2's lock-order note applies.

## 4. Scheduler analogue — FAIL as written (A1)

The mandated fixes are the right ones. The *proof* is wrong, and a
gate that blesses a wrong proof about double-fire has failed at its
only job. Evidence, all at `8768218`:

1. **Proof (c) is false for tick.** §4 claims the loser ticker's
   reservation "is refunded on replay (`lib.rs:1215-1220`)". The
   refund condition is `id != job_id` (`nyx-jobs/src/lib.rs:1215`).
   On the submit path that works because `job_id` is random there
   (`:380`, replay returns the original different id, `:412`).
   On the tick path `job_id` is deterministic —
   `format!("job_{}_{instant}", sched.id)` (`:1124`) — and
   `enqueue_job_for_principal` returns the *existing row's id* on
   idempotency replay (PG `pg.rs:833-837`: `SELECT id … WHERE
   idempotency_key=$1`; SQLite `lib.rs:2699-2703` same). Existing id
   **equals** the deterministic id, so the refund never fires.
   Consequence, today and under the design's own takeover test:
   crash-after-enqueue-before-advance (or any concurrent second
   tick) reserves the creator's budget **twice** for one job; the
   single execution settles once (`lib.rs:625-642`, delta
   `actual − est`), leaving counters overcharged by exactly the
   estimate until day rollover. §4's named test "`schedule:{id}:{instant}`
   replay returns the original job id with no duplicate budget
   reservation" would **fail against today's code** — the design
   asserts as its proof a behaviour the code does not have.
2. **Token discarded + unbounded tick duration.** C4 verified:
   `let _token` (`nyx-jobs/src/lib.rs:1115-1119`), constant owner
   `"serve-scheduler"` (`nyx-server/src/lib.rs:4287`), acquire
   UPDATE admits same-owner (`pg.rs:1117`). The §4 mandate (unique
   per-process owner) correctly makes acquire deny a rival — note
   it must be *per-process stable*: a per-tick ULID would deny even
   the holder against its own previous tick. But even then, tick
   re-acquires once at entry and never revalidates: a tick listing
   many due schedules, or stalled on slow PG, runs past the 60 s
   TTL, a rival acquires, and two tickers fire concurrently. The
   design's proof (a) — "only the lease holder ticks" — is false
   for ticks longer than the TTL. (The store layer already knows
   the right shape: `fire_due_schedules` revalidates
   owner+token+expiry before firing, `pg.rs:1135-1150` — the
   jobs-layer `tick` path simply doesn't use it.)
3. **`advance_schedule` is an unconditional UPDATE.** `update_schedule_next_due`
   is `UPDATE schedules SET next_due=$1 WHERE id=$2` (`pg.rs:1245-1252`,
   no expected-value guard). Two overlapping tickers (case 2) can
   regress `next_due`: ticker B, snapshot taken earlier, computes
   an earlier next instant (cron: `next_due_after` keys off `now`,
   `nyx-jobs/src/lib.rs:1319-1334`; interval: keyed off the stale
   `sched.next_due`) and writes it after ticker A's later value —
   manufacturing an extra fire the cron never asked for. Idempotency
   caps the damage at one extra job per regression, but "at most one
   effective fire per (schedule, instant)" plus "fires follow the
   cron" both break. CAS advance (`WHERE next_due = $observed`) is a
   one-line obligation the design never states.
4. **Monitors corroborate C4** and the design's fix is correctly
   scoped: `check_all_due` and cleanup run unconditionally after
   the tick attempt (`nyx-server/src/lib.rs:4291-4294`), errors
   swallowed. Lease-gating them in cluster mode (§4 item 2) is
   necessary and sufficient for the tolerated-second topology —
   provided the loop discriminates `LeaseLost` from other tick
   errors (today `let _ =` discards both, `:4287`; §4 item 3's
   metric obligation covers the visibility half).

**Required amendment A1:** rewrite §4's proof to rest on (i)
unique-owner acquire denial, (ii) **per-fire token revalidation or a
stated tick-duration bound < TTL**, (iii) deterministic id/key
uniqueness, (iv) **CAS `next_due` advance**; and add Batch 2
obligations: enqueue returns a created/replayed flag (refund on
replay made real for tick), token revalidation in the tick loop,
CAS advance, LeaseLost discrimination for monitor gating. The §13
proof tests then become honest gates instead of assertions of
behaviour that does not exist.

## 5. Failure semantics — CONDITIONAL (poison-reclaim hole)

**Coordinator death → workers continue: coherent, no contradiction.**
§8's decision is consistently grounded: in §2.5 supervisor duties
belong to *any* worker task holding the job lease (`claim_next_job`
semantics, `pg.rs:964-991`), takeover on expiry needs no coordinator,
and settlement rides the completion winner (§7). The
coordinator-resident-supervisor reading some `architecture.md`
passages invite is superseded by `cluster-design.md` §2.5 — I
verified no residual claim that the coordinator completes jobs.
What stalls without a coordinator is exactly what should: schedule
firing, monitors, webhook cleanup/delivery. Sound.

**PG loss: fail-closed is right; the retry policy is unwritten.**
§8 says back off, never fall back to SQLite (I11). But "workers
exit or retry forever?" is an operational decision (compose
`restart:` policy interacts with it) the design leaves implicit.
Today's serve loops retry forever at 100 ms (`nyx-server/src/lib.rs:4330-4335`);
cluster workers at poll cadence would hammer a recovering PG with
claim txs. Condition O7: pin worker-loop error policy (continue,
backoff capped ~5 s with jitter, renewals counted as lease-lost),
and state PG-down workers hold no locks that outlive their txs.

**Poison page: the design's row is wrong for process-fatal poisons.**
Attempts cap (3) exists — verified both backends (`pg.rs:2340`,
`lib.rs:2236,2420`) — but attempts increment **only in
`complete_page`'s failure arm**. A page that kills the worker
process (panic in extraction, OOM on a hostile body) never reaches
`complete_page`; its row returns via lease expiry/reclaim with
`attempts` unchanged, forever. Terminal predicate never fires; the
job never completes; every worker in the pool eventually dies on
the same row. §8's "Row terminally failed or reclaimed; job
continues" is true only for poisons that fail *inside* processing.
Single-node this hole is masked: a panicking `process_claim`
propagates to `run_crawl`'s first-error join (`driver.rs:750-777`)
and `run_worker_once` fails the job terminally. The cluster split
removes that terminality. **Amendment A4:** reclaim of an
expired-fetching row counts as an attempt (increment at reclaim;
`attempts ≥ 3` → `failed` transition in the claim tx), plus new
invariant I13 (every frontier row reaches a terminal state under
arbitrary worker deaths). This is a claim-SQL decision — it must be
in the design, not invented in Batch 2.

## 6. Invariants I1–I12 — CONDITIONAL

Per-invariant checkability against §13's named tests:

| # | Checkable? | Finding |
|---|---|---|
| I1 | Yes (§13 two-process disjoint-claims test) | Ratified correctly; PK+token today (`pg.rs:879-888`) |
| I2 | Yes, with scope note | Order-independent SHA over `(canonical_url, snapshot_sha, status, simhash)` **from `pages`** is sound for the deterministic fixture. It excludes payload/`final_url`/failed-row error kinds — adequate for the fixture proof, but §10 should say the hash is a *fixture* equality proof, not a general dataset-equivalence claim |
| I3 | Yes | Ratified; mechanism verified (`pg.rs:2261-2279`) |
| I4 | Yes | CAS verified (`pg.rs:864-876`); settle-only-on-winner is today's rule (`nyx-jobs/src/lib.rs:614-644`) and cancel-as-competing-winner is correctly noted (§12) |
| I5 | Yes **once A1 lands** | As written, proof (c) false (§4). Mechanism amendment in §12 is honest; the design's §4 proof text is not |
| I6 | Yes | Blob-before-tx verified (`driver.rs:430-434` precede `complete_page`) |
| I7 | Yes, as obligation | Correctly marked not-yet-true (C5). §12's window analysis (pre-cancel pages charged, post-cancel zero) matches `cancel()` settle order (`lib.rs:462-486`) |
| I8 | **No, as worded** | Cap is per-(job,host); only the interval is domain-wide. Amendment A2 |
| I9 | Formula wrong unit | §7 bound `W_processes × batch_max` omits tasks per process: with `cfg.workers=4` tasks each holding a batch, in-flight ≤ processes × tasks × 64 (W=3 → 768, not 192). Amendment A3: restate per task-stream and pin harness numbers |
| I10 | Yes | Kill leg §10.6 |
| I11 | Yes | Refusal tests §13; startup-only enforcement is the right shape (runtime PG loss handled fail-closed, §5 above) |
| I12 | Yes | Render refusal test §13 |

**Missing invariants (amendment A4 + O5 additions):** I13 reclaim
termination (§5). Supervisor liveness needs no separate invariant —
lease expiry bounds takeover at ≤180 s — but it should be *stated*:
"a terminal predicate that becomes true is acted on within one
supervisor lease period by some live worker" is the liveness dual
of I4 and is currently implicit. Host-cap liveness is bounded by
lease expiry (≤180 s) — state it in the same breath. Dataset-version
publication needs no invariant: reprocess is an exclusive op
(single claimant, §2.5).

## 7. Scaling pre-registration — CONDITIONAL

**Numbers:** `pps/worker(3) ≥ 0.75 × pps/worker(1)`, median-of-3,
100k subset for the ratio, 1M at W=3 for correctness, extra fetches
≤1% no-kill, ≥200 hosts, 2–4 KiB, politeness 0 — all fixed in §10
before dispatch, per F-5. The 0.75 factor is arbitrary in the way
all pre-registered bounds are arbitrary; its virtue is being fixed
now and falsifiable. Median-of-3 on a shared runner is the house
precedent. The subset/full-run separation is sound.

**External validity: unstated bound (part of A5).** A politeness-0,
200-host fixture measures PG/claim scaling. It says nothing about
politeness-bound production crawls, where throughput is host-bound
and extra workers idle. §10 notes production defaults keep FR-4
floors but never states the claim's boundary. One sentence fixes
it: the linear-ish claim is scoped to politeness-free fixtures;
politeness-bound workloads scale with hosts, not workers. Batch 6
exit wording must carry it.

**Segmentation: mechanism missing (A5).** §10 permits segmented
dispatch legs if 360 min binds, citing "resume-by-job-id". Across
GitHub *jobs* that does not work as stated: the PG service
container and SeaweedFS data die with the job; there is no frontier
to resume from unless PG dump + blob carry is specified (amortised
cost and artefact size unaddressed). Phase 3's soak segmentation
carried counters into *fresh* DBs — a different thing. Either bind
segmentation to intra-job process restarts (same PG container,
kill/resume legs) or specify the dump/restore carry. The likely
truth — 1M pages at even 50 pps is 5.5 h, at Batch-0-comparator
rates ~1–2 h — should be stated as the expectation with the
intra-job fallback named.

## 8. Migrations — CONDITIONAL (A6)

**Atomicity claim false for today's structure.** §9 asserts a
crashed migrate "leaves either the old version fully applied or the
new one fully applied (tx atomicity on PG)". Today's
`init_schema_inner` executes each version's statements in autocommit
on the pool, then marks the version separately (`pg.rs:677-802`;
only the v4 schedules rebuild is transactional, `:705-735`). A crash
mid-version leaves partial DDL — safe only because the statements
are `IF NOT EXISTS`-idempotent, which is a different (and sufficient,
if stated) property. Worse, §2.1's host backfill is explicitly
chunked commits: it is *resumable*, never atomic. Amendment A6:
per-version tx wrapping (DDL + mark in one tx where the backend
allows) **or** an honest idempotent-resume statement; backfill
called resumable-not-atomic. The advisory-lock requirement (§9) is
correct and necessary — today's PG init has no lock (verified
`pg.rs:660-676`), and concurrent coordinator+worker auto-migrate
at first boot is a real race Batch 2 must close with the §13
concurrent-init test.

**Downgrade guard semantics incoherent for shipped binaries.**
"Tolerated versions list" cannot help the already-shipped v11
binary tolerate a v12 database — the list lives in the binary that
doesn't know v12 yet. As written, rollback across the v12 bump
*always* refuses on the old binary, making backup-restore the only
rollback — which may be the right policy, but §9/§6.3 of
`architecture.md` imply a softer story. A6: state it plainly
(unknown-newer always refused; tolerated list is forward-looking
within a single binary's development; cross-bump rollback =
restore). Test plan otherwise adequate **provided** both seeded
upgrades run on both backends (v10→v11 and v11→v12, §13 names the
PG legs; SQLite exact-version asserts must extend to [1..12]) —
condition O8.

**Backup rule: implementable.** Stop-first (coordinator+workers
halted, §6.3) makes GC pause trivially true and T_blob ≥ T_db
achievable by pg_dump then volume/bucket copy on the stopped stack.
With workers running it also holds (blob-before-row ordering), but
stop-first is the runbookable form. No amendment needed beyond
Batch 6 exercising it — which the plan already requires.

## 9. Corrections register C1–C7 — VERIFIED (C4 incomplete)

| # | Verdict | Evidence at `8768218` |
|---|---|---|
| C1 (v11 shipped, cluster = v12) | **Correct** | `SCHEMA_V11`/`PG_SCHEMA_V11` `snapshot_origins` (`lib.rs:1336`, `pg.rs:473,798`) |
| C2 (PG batch already one-tx loop) | **Correct** | `pg.rs:2049-2083` (`pool.begin()` :2058, loop on `&mut *tx`, commit :2079); SQLite `lib.rs:2054`ff same shape |
| C3 (serve frontier TTL 300 s, driver 30 s) | **Correct** | `nyx-jobs/src/lib.rs:59` default 300, threaded at `:913,933`; `driver.rs:88` default 30 |
| C4 (discarded token, constant owner, lease-free monitors) | **Correct and incomplete** | All three verified (§4). The register misses: refund-condition dead on tick replay, unconditional `next_due` advance, tick-duration > TTL window. C4's disposition is necessary, not sufficient |
| C5 (`complete_page` lacks jobs-state check) | **Correct** | PG touch-only (`pg.rs:2261-2279`); SQLite touch-only (`lib.rs:2340-2359`) |
| C6 (shipped `snapshot_origins` requested-only) | **Correct** | Insert `(snapshot_id, principal_id, url, created_at)` (`pg.rs:1983`, `lib.rs:4836`); no `final_url` |
| C7 (TTL default stays 300) | **Correct** | `lib.rs:59`; amendment properly recorded |

No correction is itself wrong. C8's fold into C4 is fair. The
register's method — re-deriving `architecture.md` claims from code —
is exactly what a gate artefact should do, and it caught more
(`architecture.md` §2.2's original token-revalidation claim) than
this review did.

## 10. Residual refactor risk

**`process_claim` extraction seam is bigger than §1.5's signature.**
The function (`driver.rs:364-568`) closes over `Shared` for: store,
cfg, robots cache, politeness reserve + crawl-delay floor raising
(`:283-306,373,385`), five phase atomics, events buffer with its
documented ≤100-event loss window (`:269-273`), dataset name, and
`done_total` gating in its caller. The design's callable
`(store, robots_cache, host_reserver, cfg, claim, owner)` omits the
event sink, phase-metric sink, dataset binding, and crawl-delay
feedback path (`raise_delay_floor`, PG-backed in cluster via
`host_reservations.crawl_delay_floor_secs`). None is hard; all are
Batch-2 invention space today. Condition O5: the amendment naming
the seam's full parameter set (a small context struct is fine) is
cheap now and expensive to retrofit.

**Resume semantics: preserved if seeding order is pinned.** Today's
contract: `run_crawl` seeds (OR IGNORE), seeds `done_total` from
frontier counts, releases unprocessed local queue on exit
(`driver.rs:571-586`), quiescence on fresh counts. Cluster parity
requires: supervisor seeds **before** any frontier worker claims
for that job (guaranteed structurally — no due rows exist before
seeding — but only if candidate selection keys on due rows, see O5);
takeover re-seeding idempotent (PK collapse ✓); graceful batch
release (§2.5 ✓). One silent change to forbid explicitly: today's
driver re-enqueue of seeds at depth 0 on every resume interacts
with discovered deeper rows via OR IGNORE keeping first depth —
cluster must keep exactly that (no depth overwrite), or resume
semantics drift. O5 records it.

**Store tx load ceiling: probe thresholds adequate for claims,
blind on completions.** §11's thresholds (p95 ratio, lock-wait
share, reserve share, ratio floor) gate the claim shape well
(subject to the lock-wait instrumentation condition). They do not
gate the `complete_page` path under same-job concurrency, where
`seq_counters` scope-row contention (`pg.rs:2407`) and per-link
insert loops serialise. If that binds at W=3, the §10 ratio fails
for a reason the probe never measured and Batch 2 discovers at
scored-run time. O6: add W ∈ {3,12} same-job complete-path leg
(claims stubbed/loopback fetch) to the probe spec.

---

## 11. Required design amendments (before any Batch 2 code)

Text amendments to `cluster-design.md` (and matching
`architecture.md` annotations where it repeats the claim). Chief
verifies the amended text; unchanged sections need no re-review.

- **A1 — §4 scheduler proof rewritten** (§4 above): remove false
  proof (c); proof rests on unique-owner denial + per-fire token
  revalidation (or stated tick bound) + deterministic id/key +
  CAS advance. Batch 2 obligations added: created-flag refund,
  token revalidation, CAS `next_due`, LeaseLost discrimination.
- **A2 — I8/cap scope decided:** per-(job,host) cap + host-global
  interval (recommended) with §2.4/§7/I8 reworded honestly, **or**
  a specified cross-job cap mechanism with its index/lock design.
- **A3 — I9 formula corrected** to task-streams
  (processes × workers-per-process × batch_max), harness-pinned
  numbers plugged in.
- **A4 — Reclaim-termination designed:** attempts increment on
  expired-fetching reclaim, terminal `failed` at cap, new invariant
  I13; §8 poison row corrected.
- **A5 — §10 bounds completed:** politeness-0 external-validity
  sentence; segmentation mechanism specified (intra-job restart
  segmentation, or PG/blob carry — pick one).
- **A6 — §9 migration semantics corrected:** per-version atomicity
  honestly stated (tx-wrapped or idempotent-resume; backfill
  resumable), downgrade-guard/rollback story made coherent for
  shipped binaries.

## 12. Batch 2 implementation obligations (recorded at entry)

- **O1** Renewal predicates pinned (state+owner+token;
  batch+owner+state), batch_id restart-uniqueness (ULID component),
  `created_at` app-clock residual named.
- **O2** Global lock-order rule recorded and deadlock-trialled in
  the §11 probe at W=12.
- **O3** Shared `effective_limits(op, spec)` for execute() and
  cluster claims; parity test.
- **O4** Batch EWMA pinned (α, measurement scope excl. politeness
  sleep, per-task state).
- **O5** Normative worker-loop sketch: candidate-job selection &
  rotation, seed-before-claim guarantee, empty-batch sleep,
  supervisor predicate check cadence, depth-preservation on
  re-seed, per-process events-loss bound.
- **O6** Probe completed: lock-wait instrumentation named;
  same-job concurrent-complete leg; pool-sizing env pinned
  (coordinator/worker defaults, `verify`/record at entry).
- **O7** Worker error policy pinned (continue + capped backoff;
  `doctor` zero-workers warning vs `--health` success).
- **O8** Migration tests both backends: seeded v10→v11 and
  v11→v12 legs, SQLite [1..12] exact asserts, concurrent-init,
  downgrade refusal.
- **O9** §13 proof tests as named, **plus**: tick replay-refund
  exactness with capped creator (A1), reclaim-termination poison
  test (A4), cross-job host-cap behaviour test matching A2's choice.

## Final verdict

**Architecture sign-off: NO for Batch 2 entry on the design as
written; YES upon recorded amendments A1–A6 (§11) with obligations
O1–O9 (§12) entered in the Batch 2 entry checklist.**

The design's architecture — PG control plane, pull claiming,
supervisor/page split, fencing discipline, pre-registered scaling —
is sound and I would defend it. What fails the gate is that three of
its load-bearing proofs are wrong in ways the code refutes today
(§4c refund, I8 scope, I9 units), one liveness hole is undesigned
(poison reclaim), and two operational stories (§10 segmentation,
§9 atomicity/rollback) assert mechanisms that do not exist as
described. A gate that waves those through would be certifying the
next phase's incident reports. Amend the six texts — none of which
changes a decision, all of which change a proof — and this sign-off
converts without further review of the unchanged sections. The
security sign-off remains a separate, also-required half of the gate.

— System Architect (gate review, 2 January 2027), at `8768218`,
Rust CI `53225702293` success verified read-only via `gh`.
