# Phase 4 Batch 1 security sign-off — cluster design gate (Batch 2 entry)

- **HEAD reviewed:** `8768218d9d76ef2f4b2f41e966f4e25a28e24a7d`
  (Rust success `53225702293@8768218` verified via `gh`).
- **Date:** 2 January 2027. Read-only gate review; this report is
  the only file written. No code assessed as implementation — there
  is none in this batch, by design (`cluster-design.md:7-11`) — so
  every judgement is *design-vs-code-reality*: does the design
  state today's behaviour truthfully, and does it obligate Batch 2
  to close each gap before cluster mode can be claimed?
- **Normative:** `cluster-design.md` (gate artefact, §0–§14);
  `architecture.md` §1.2 amendment + §5.2 + corrections C1–C8 as
  annotated in `8768218`; `security-and-compliance.md` §10 matrix
  (`docs/planning/05-engineering/`, `:120-138`);
  `security-batch0-delta.md` F-9 disposition + residuals (i)/(ii).

## Verdicts per area

| Area | Verdict |
|---|---|
| 1. Worker identity | **Partially closed** — design sound, 2 Batch-2 obligations + §10 row owed |
| 2. Trust boundary statement | **Partially closed** — honest core, asymmetry/cred inventory unstated |
| 3. Scheduler analogue (F-7/C4) | **Closed as design** — Batch 2 sequencing obligation named |
| 4. Fencing/lease attacks | **Closed as design** — I3/I7 obligations correctly assigned |
| 5. Frontier poisoning/politeness | **Partially closed** — unbounded reserve/floor must be capped in design |
| 6. Data plane | **Closed** (interim GC residual) |
| 7. Cluster-mode refusals | **Closed as design** |
| 8. F-9 `final_url` split | **Concurrence, with conditions** (§8) |
| 9. Audit | **Partially closed** — audit matrix must be stated in design |

**FINAL: YES — security sign-off for Batch 2 entry**, conditional
on the three design amendments in §10 being recorded at Batch 2
entry (they are paragraph-level fixes to `cluster-design.md`, not
reworks), and on the Batch 2 implementation obligations in §10
binding before any cluster-mode claim exists. The design does not
defer a live hole into a claimable state: every present-day defect
it depends on (C4 scheduler, C5 cancel check, no renewal, no
downgrade guard) is assigned to Batch 2 with named tests, and
cluster mode is not claimable until they land (§10 sequencing).

---

## 1. Worker identity — Partially closed

**Scope granularity: single `cluster:work` sound.** §10 precedent
(`security-and-compliance.md:124-138`) splits grants by *power
exercised over a network surface* (dataset:export vs dataset).
Cluster claim/renew/complete is not a network surface in v1 (no
worker RPC, `cluster-design.md:85-88`): a stolen worker token
without PG credentials buys nothing remotely, and with PG
credentials the holder is already inside the trust boundary (§2).
Distinct claim/complete scopes would multiply provisioning/
rotation for no stock-binary gain. One scope for
claim+heartbeat+complete+registry+blob writes
(`cluster-design.md:462-466`) is accepted.

**Auth/revocation mechanics verified in code:** API-key auth is
argon2id verify + lookup hash with revoked check
(`nyx-auth/src/lib.rs:379-435`); minting is owner/`admin`-gated
(`:326-327,438-449` pattern); `claim_recheck` genuinely re-reads
the live principal row and fails closed on revoked/not-found/
store-error (`nyx-jobs/src/lib.rs:773-804`), applied to the
*submitter* at job claim (`:541-547`). Applied to the *worker* it
does not exist today — the executing personality's owner is an
unauthenticated string (`"serve-worker-{i}"`,
`nyx-server/src/lib.rs:4309`). The design's "generalised"
recheck at claim + heartbeat + takeover (`cluster-design.md:471-476`)
is therefore **new Batch 2 work, correctly obligated**, with two
precisions the design must record:

- Recheck must verify **kind == Worker AND `cluster:work` present
  AND not revoked** — today's `claim_recheck` checks revoked +
  budget only. Scope-alone is insufficient: `kind_from_str`
  defaults unknown kinds to Agent (`nyx-auth/src/lib.rs:228-233`),
  so Batch 2 must add the `"worker"` arm before any worker row
  can exist, and creation must refuse worker principals carrying
  base scopes (a Worker with `crawl`/`dataset` is an agent with a
  misleading label).
- **Revoked worker, in-flight batch:** heartbeat recheck ≤45 s
  bounds it honestly as designed (`:477-487`): current page may
  land iff fencing-valid at its completion tx; remainder released.
  What gates completion today is **not** any scope — it is the
  store-tx fencing guard (owner string + token +
  `state='fetching'`, §4 below) with dataset target taken from
  the job record. `dataset` scope gates *submitter-side* dataset
  operations, never completion writes. The design states this
  correctly enough via the trust paragraph; Batch 2 must not
  invent a dataset-scope check on the completion path and call it
  the control — the controls are recheck (stock binary) + fencing
  (correctness) + PG/S3 creds (boundary).

**Rotation** (create → start replacements → revoke old, leases
own the work, `:494-496`) is sound against the existing
revoke-without-key-deletion mechanics. §10 matrix row for
`cluster:work` is owed **in Batch 2 with the scope** (the
`audit:export` row is Batch 5's, §9) — the planning-suite §10 is
updated alongside the executable list, per `architecture.md:1312-1314`
precedent. Recorded as obligation, not objection.

## 2. Trust boundary — Partially closed

The core statement is honest and I concur:
*"a worker holding PG + S3 credentials can, with a modified
binary, write any table … defence-in-depth, not a security
boundary … same footing as `serve`"* (`cluster-design.md:488-496`).
Trace-through confirms the bounds that *do* exist for a stock
binary and for frontier poisoning:

- Completion cannot reattribute: dataset, `submitted_by`, and
  fetch grants all derive from the DB job row
  (`enqueue_job_for_principal` journals `submitted_by` at submit;
  `grant_fetch` derives `net:private` from the *submitter's* live
  record, never the worker's — `nyx-jobs/src/lib.rs:839-849`,
  revoked submitters get no grants, `:856-860`). A stock worker
  completing another job's page requires claiming that row first
  (owner+token CAS); completion txs recheck fencing inside the tx
  (§4). It cannot complete pages for jobs it didn't claim with
  the stock binary; with raw PG creds it needs no binary at all —
  which is exactly the stated boundary.
- Budget reservation is the submitter's, settled once by the
  completion winner (`:550-559`); workers never reserve.

**Two gaps in the statement (design amendment D2, §10):**

1. **Asymmetry is understated.** "Same footing as serve" is true
   for PG/S3 writes but false overall: the coordinator
   additionally holds the vault passphrase path, session/profile
   machinery, scheduler firing, and the REST/Studio admin surface.
   Coordinator compromise ⊃ worker compromise. Docs/runbook must
   say so plainly, or operators will under-protect the coordinator.
2. **Worker credential inventory unstated.** The design never
   says what a worker host holds beyond PG/S3/worker-token — in
   particular where the `llm:` rung executes in cluster mode and
   whether workers carry LLM provider keys or vault material.
   Batch 2 must state the inventory (default: workers carry **no**
   vault passphrase and no LLM keys; if `llm:` pages execute on
   workers, that decision, its key scope, and its `llm:egress`
   attribution (submitter-budgeted, worker-executed) must be
   designed, not emergent).

## 3. Scheduler analogue F-7/C4 — Closed as design

Design's C4 is code-true, verified: `tick` discards the token
(`nyx-jobs/src/lib.rs:1115-1119`), serve passes constant
`"serve-scheduler"` (`nyx-server/src/lib.rs:4287`), acquire
succeeds on `lease_until < now OR owner = $1` (`pg.rs:1115-1117`),
and monitors + cleanup run unconditionally every loop iteration
(`nyx-server/src/lib.rs:4291-4294`) regardless of lease outcome.

**What already holds today (schedules end-to-end):** exactly-one
*job* per `(schedule, instant)` even with two same-owner
coordinators racing, because **(b)** the job id is deterministic
(`job_{id}_{instant}`, `lib.rs:1124`), **(c)** the idempotency
key is DB-UNIQUE with replay returning the original id and
refunding the racing reservation (`pg.rs:152,817-833`;
`lib.rs:1215-1220`), and **(d)** `next_due` advance removes the
instant. **What does not hold:** the lease as a single-firer
(dual tick execution, duplicated fire audits), and **monitors
entirely** — `check_all_due` is due-gated only by
`last_checked_at` (`nyx-monitors/src/lib.rs:300-315`), so two
coordinators duplicate fetches and can duplicate change
webhooks/dataset writes (pages PK bounds rows, not notifications).

**Judgement:** the design closes this correctly *as a Batch 2
obligation* (§4 items 1–3: per-process unique owner, lease-gated
monitors/cleanup, surfaced lease-loss metric) with proof tests
(§4/§13). This does not defer a live hole into a claimable
state, because no cluster code exists yet and the supported
topology is exactly one coordinator (`:101-107`); the
tolerated-second is documented-not-supported and becomes safe
only when Batch 2 lands §4. **Sequencing obligation (binding):**
unique-owner + monitor gating must land in Batch 2 *before*
`--mode cluster` is claimable in any artefact or docs claim —
not as a later polish item. Single-node `--mode server`
constant-owner behaviour is pre-existing and out of cluster
scope; multi-serve monitor duplication there is a carried
pre-existing exposure, noted, not this gate's to close.

Singleton-lease soundness: TTL 60 s / tick 1 s, unique owner ⇒
second coordinator denied until ≤60 s after holder death; a
partitioned ex-holder with PG reachability fails acquire, without
reachability cannot enqueue (PG is the enqueue path). Skipped
instants during leaderlessness are the documented policy
(`lib.rs:1104-1106`). Sound.

## 4. Fencing/lease attacks — Closed as design

- **Zombie worker:** completion guards are **inside** the tx,
  first statement, both backends — fencing touch
  `WHERE state='fetching' AND lease_owner=$ AND fencing_token=$`
  gates every subsequent write in the same tx (`pg.rs:2261-2279`;
  SQLite `lib.rs:2340-2359` region). No TOCTOU between check and
  append. Precisely: expiry alone does not fence — a resumed
  zombie whose row was not yet reclaimed still lands its page
  (token unchanged, PK-exactly-once bounds harm); after reclaim
  bumps the token its completions affect 0 rows. Design I3 states
  this correctly (`:780`); Batch 2 adds the **job-state check
  inside the same tx** (I7/C5, `:352-369`) — correctly identified
  as absent today, correctly obligated, same-batch.
- **Heartbeat forgery:** renewal APIs do not exist today (design
  §3.1 verified). New `renew_job_lease`/`renew_frontier_batch`
  (`:320-325`) are keyed on owner strings at the store layer —
  safe only if the personality layer rechecks the live worker
  principal (kind+scope+revoked, §1) **before** calling renew.
  Design §5 mandates heartbeat recheck; §3 must be read with it.
  Recorded as a Batch 2 obligation with teeth: a revoked stock
  worker that can renew without recheck never loses its batch,
  voiding the ≤45 s claim.
- **Stormburst:** pull-based reclaim under per-job row locks
  serialises claimants; design §8 honestly bounds cost as
  refetch duplication and adds claim jitter/backoff language.
  Acceptable at gate; Batch 2 kill-leg measures it (§10.6).
- **DB-clock manipulation:** lease maths from `clock_timestamp()`
  (§3.5) protects honest-but-skewed workers; a principal with PG
  write creds who sets clocks back is inside the §2 trust
  boundary (they can UPDATE leases directly). Honest as stated.

## 5. Frontier poisoning/politeness — Partially closed

- **Host reservations (must-fix-in-design D1):** as specified
  (`:572-589`), `reserve_host_start` computes
  `max(db_now, next_start_at) + interval` with
  `interval = max(delay_secs, crawl_delay_floor_secs)`, and the
  floor only ever rises via `GREATEST`. **Nothing caps either:**
  a buggy/misconfigured worker passing a huge `delay_secs`, or a
  hostile target's robots `Crawl-delay:` learned by any worker,
  pushes a host's `next_start_at` unboundedly into the future —
  a persistent domain-wide fetch lockout in PG (single-node's
  in-memory version, `driver.rs:283-312`, at least dies with the
  process). Crash-without-fetch is fine (slot consumed by time
  passing, as designed); the hole is the unbounded horizon.
  Design amendment required: cap `interval` and the floor at a
  stated maximum, and clamp `next_start_at ≤ db_now + cap`.
- **Per-host cap:** in-tx under the job-row lock, concurrency-safe
  as designed (§2.4). It is **per-job**, however: *N* concurrent
  jobs against one host admit up to `2N` in-flight. Batch-splitting
  by a submitter multiplies concurrency linearly — bounded in
  total by submitter page budgets, and fetch-*start* politeness
  remains host-global via the reserve (§7). I8's "domain-wide"
  wording (`:785`) must be read as reserve-global/cap-per-job;
  docs honesty nit, Low.
- **Robots staleness:** per-worker cache, 6 h definitive TTL
  (`nyx-fetch/src/lib.rs:38`, verified), honestly labelled
  "not rules sharing" (`:590-599`). Worst case (rules revoked
  late, honoured up to 6 h late per worker) is stated and
  accepted; runbook/docs must carry it — they are obligated to
  by §7's own wording.

## 6. Data plane — Closed

Blob-before-tx ordering verified (`driver.rs:430-434` → store tx);
content-addressed key means a stock worker cannot mismatch bytes
under a hash, and identical-content races are benign as designed
(`:510-518`). A worker with raw S3 creds writing foreign bytes
under a victim hash is inside the §2 boundary (it could write
anything). The real residual is **orphan accumulation**: every
crash-abort after blob-put orphans up to a page of bytes; a
crash-looping worker grows the bucket until GC. Owner is named
— S3 GC in Batch 5 (`:613,1341` architecture retention), Batch 2
must-extend-local-leg — but there is an interim honesty gap:
between Batch 2 and Batch 5, cluster mode is operable with **no
S3 orphan GC**. Batch 2 runbook obligation: state the interim
operator GC duty/cadence. Cross-worker attribution verified safe
(§2): jobs row is the attribution source, workers supply none.

## 7. Cluster-mode refusals — Closed as design

All four refusals are normative in the design with Batch 2 tests
owed (§9, §13): SQLite **and** local-FS startup refusal (exit 3,
`configuration_required`, before writes — the shape is normative
even though the exact string is Batch 2's); PG-unavailable
fail-closed with no local fallback path (I11 — and none exists
to fall back to: the worker personality today is a stub exiting
`configuration_required`, `nyx-cli/src/main.rs:2776-2778`, and
Batch 2's composition must keep eval/session surfaces unlinked);
render-`always` frontier refusal at submit (I12, §2.6 — cannot be
bypassed by spec flag because the check reads the spec's render
mode mirror-wise at submit in cluster mode; sync-scrape render
stays a coordinator path, correctly out of the frontier rule);
sessions/vault/live-view coordinator-local (worker composition
must not construct a session factory — Batch 2 composition-root
obligation, testable by construction and by the §13
scope-denial tests: worker-only principal gets 403 on
submit/schedule/admin/session surfaces).

## 8. F-9 `final_url` split — concurrence, with conditions

**I concur** with recording `final_url` for sync origins (v12)
and none for frontier completions (`:526-546`), on the traced
semantics:

- The match stays **inside the caller's own origins clause**
  (`principal_id = caller AND (url = ? OR final_url = ?)`),
  and visibility continues to ride `(snapshot_id, principal_id)`
  only — `final_url` never participates in any visibility
  decision. Cross-match attack traced: A scrapes
  `evil/redir` → final `victim/page`, recording
  `(A, evil/redir, final=victim/page, snap_A)`. B owns
  `(B, victim/page, snap_B)`. A's query filters
  `principal_id = A`, so it can only ever return `snap_A` — bytes
  A itself fetched through the SSRF-guarded fetch path (A could
  have requested `victim/page` directly, subject to A's own
  grants). If `snap_A == snap_B` (identical bytes), the snapshot
  row is content-shared by construction, as in Batch 0's
  dedup-clarity test — no disclosure beyond fetched bytes.
  `final_url` being page-influenced (redirect target) therefore
  widens **nothing** cross-principal, provided the principal
  filter is never dropped.
- **Conditions (Batch 2 obligations):** (1) the Batch 0 footgun
  (`security-batch0-delta.md` residual (ii) — unscoped pages
  fallback in `snapshot_url_scoped`) must **not** be extended to
  `final_url`: owner/unscoped fallback returns a display string
  only, and either-column matching for scoped callers happens
  only in the principal-filtered query; a contract test must
  cover the A-redirects-to-B's-URL cross-match above on both
  backends. (2) `snapshot_url_scoped` returning a single string
  cannot express either-column matching in `answer`'s URL walk —
  Batch 2 must widen the resolution shape (return both or match
  in SQL) deliberately, with creator-by-requested,
  creator-by-final, and owner cases pinned. (3) `architecture.md`
  §1.2 amendment already records this split (`:166-184` region);
  the v12 contract is a Batch 2 deliverable as designed.

## 9. Audit — Partially closed

Today's audit discipline is fail-closed appends at consequential
actions with `audit_best_effort` on deny paths (e.g.
`claim_reject` `lib.rs:548-560`, scheduler fire/deny `:1177-1184,1224-1233`).
Design coverage: revocation-detected action audited best-effort
as the worker (`:483`), fence-denials "counted/audited" (§13 I3),
settlement exactly-once auditable via counters/ledger (§7).
**Gaps (design amendment D3):** no audit matrix is stated —
heartbeat/renewal cadence (45 s/worker) must be explicitly
**excluded** from per-op audit rows (else ~1,920 rows/day/worker
of noise burying signal, and an audit-spam DoS lever); claim,
batch-release, supervisor-takeover, fence-denied completion, and
scheduler lease-loss transitions must be explicitly **included**
with the worker principal id (not the owner string, not
`"scheduler"`). Scheduler lease events: today lease-loss is
swallowed (`let _ =` `nyx-server:4287`); design §4.3 surfaces a
metric — add the transition audit row to the matrix.

**`audit:export` concurrence:** separate grant from `admin`,
owner-implicit, self-auditing export (`architecture.md:1309-1327`)
— correct least-privilege split vs §10 precedent (export ≠ manage,
mirroring `dataset` vs `dataset:export`). Export content is
ids-only by construction with detail-field hosts/reasons
acknowledged; gating by the new scope (not `dataset`) is right.
Batch 5 owes the §10 row + export route together.

## 10. Conditions split

**Must-fix-in-design (recorded at Batch 2 entry; paragraph-level):**

- **D1 — Cap host reservations (§7):** maximum `interval`,
  maximum `crawl_delay_floor_secs`, and clamp
  `next_start_at ≤ db_now + cap`. Unbounded PG-persisted
  politeness state is an availability hazard (§5).
- **D2 — Credential inventory + asymmetry (§5):** state
  coordinator ⊃ worker blast radius (vault/sessions/scheduler/
  admin vs data plane), and the worker credential inventory,
  deciding where the `llm:` rung executes in cluster mode.
- **D3 — Audit matrix (§5/§8):** heartbeat/renewal excluded;
  claim/release/takeover/fence-denial/revocation/lease-loss
  included, attributed to the worker principal.

**Batch 2 implementation obligations (bind before any cluster
claim is made):**

1. Per-process unique scheduler owner + lease-gated monitors/
   cleanup in cluster mode, landed before `--mode cluster` is
   claimable; §4/§13 double-fire + duplicate-webhook proof tests.
2. I7 job-state check inside `complete_page` tx, both backends;
   I3 fence-denied completion counted/audited.
3. Worker recheck (kind=Worker + `cluster:work` + not revoked) at
   claim, heartbeat/renewal, and supervisor takeover; `"worker"`
   arm in `kind_from_str`; worker creation validation (admin-only,
   no base scopes); `cluster:work` §10 row with the scope.
4. `renew_job_lease`/`renew_frontier_batch` behind that recheck;
   DB-clock lease maths on new PG paths.
5. v12 `final_url` both backends under §8 conditions incl. the
   cross-principal redirect contract test; PG v10→v11 seeded
   upgrade fixture (closes Batch 0 residual (iv)) + v11→v12.
6. Startup refusals (SQLite, local-FS), downgrade guard, locked
   migrate + concurrent-init test; render-`always` frontier 503;
   worker-composition surface denials (no sessions/vault).
7. §11 claim-path probe run and shape decision recorded before
   claim-path code is committed to; interim S3-orphan GC duty in
   the runbook until Batch 5 GC.

## Accepted residuals (tight list)

Carried: R1/R4/R5/R8/R11 per plan Flags; Batch 0 residuals
(i) requested-only provenance is **closed by design** subject to
§8 conditions, (ii) unscoped pages fallback — must not grow to
`final_url` (§8); multi-serve single-node monitor duplication
(pre-existing, §3). New: **(a)** unbounded host-reservation
horizon until D1 lands (§5); **(b)** S3 orphan growth between
Batch 2 and Batch 5 GC (§6); **(c)** per-job (not global) in-flight
host cap — concurrency = cap × concurrent jobs (§5); **(d)**
robots-rule staleness ≤6 h per worker, accepted (§5).

**FINAL: YES — Batch 2 entry clears**, with D1–D3 recorded at
Batch 2 entry and the §10 obligations binding Batch 2 before any
cluster-mode claim. F-9 `final_url` split: **security concurs**
under the §8 conditions. The design's trust model is honest
about its boundary, truthful about today's code (C1–C8 all
verified), and assigns every load-bearing gap to Batch 2 with
named proof tests — which is what a gate artefact owes.
