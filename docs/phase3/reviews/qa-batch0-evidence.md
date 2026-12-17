# QA evidence verification — Phase 3 Batch 0 close-out (HEAD `a64fc4a`)

> Scope: run-ID integrity, R2 budget tests, R4 audit tests, R1/R12
> spike records and pre-registration integrity, PHASE3.md /
> architecture.md doc integrity, residuals carried. Method: code
> read as written, `gh run view` read-only (conclusions, head SHAs,
> job lists, log marker greps), artefact download for run
> 49781660810, git-history checks (criteria-commit ordering,
> diff numstats, row-prefix identity). No edits, no cargo, no commits.

## Verdicts by item

| Item | Verdict |
|---|---|
| A Run-ID integrity (7 cited runs: conclusions + SHAs) | **Verified** |
| A Median-of-3 arithmetic 192.82 | **Verified** |
| A Per-leg verdicts read from a red workflow run | **Verified honest** as documented (see caveat on R12 label, §D) |
| B R2 budget_estimate table + declared-low/high + failed-actuals + concurrent-cap tests | **Verified non-vacuous** |
| B No Phase 2 budget-test assertions changed in `b53bc7d` | **Verified** (+148/−0 in jobs_service tests) |
| C R4 audit-visibility + stdio-audit tests; no `let _ =` audit swallows on DB paths | **Verified** |
| D Pre-registration order (criteria before first spike run) | **Verified** |
| D Verdict records vs run logs (R1 leaked=6; R12 envelope numbers) | **Verified** numerically; R12 "PARTIAL PASS" label is a disclosed mapping that discards the probe's own ≥60 bar (§D) |
| E Doc integrity (annotated-not-rewritten rows, arbitration appendix, §7 outcomes, non-claims, flags false, no exit language, Batches 1–6 not started, NFR-10 1.94) | **Verified** |
| F Residuals carried (sync-map remainder, rotation race, R7, R12 fps, weekly red-by-design) | **Verified complete** — nothing dropped silently |

## A. Run-ID integrity

Every cited run exists with the claimed conclusion and head SHA:

| Run | gh conclusion / SHA | Claimed in PHASE3.md |
|---|---|---|
| 50026732758 (Rust) | success @ `a64fc4a` (lint/test/msrv/gen all success) | HEAD green evidence ✓ |
| 50024313890 (Store contract) | success @ `a8f6e5b` | PG leg green at a8f6e5b ✓ |
| 49781647768 (s3-spike) | failure @ `42da35a` | R1/R12 attempt 1 ✓ |
| 50024302727 (s3-spike) | failure @ `a8f6e5b` | R1/R12 attempt 2 ✓ |
| 49781660810 / 49781686379 / 49818739603 (NyxBench) | success @ `42da35a` (all three) | R7 trio at 42da35a ✓ |

**Median arithmetic:** median(183.97, 192.82, 206.33) = **192.82** ✓.
Artefact spot-check (49781660810, `nyxbench-throughput`):
`median_pps` 183.965 over 11,080 pages; phase_ms fetch 33,970 /
store 356,224 / extract 0 / other 0 gives store share
356224/390194 = **91.3%** exactly as tabulated, and subcounters
tx 352,122/11,080 = 31.78 ms/page, claim 6.63, blob 0.03 — the
table's per-page figures recompute. The footnote correctly
supersedes the "~38% post-R3" figure rather than quoting it as
current.

**Red workflow, per-leg verdicts — honest as documented.** The
s3-spike workflow runs each leg with explicit exit capture
(`MAIN_TEST_EXIT=… R1_TEST_EXIT=… R12_TEST_EXIT=…`, exit 1 if any
non-zero — visible in the run logs), and PHASE3.md:762–764 states
plainly that the runs "are red by design on the legacy legs …
verdicts above are read from the R1/R12 markers, not the job
colour." Recording per-leg verdicts from a red run is therefore
the documented mechanism, not a colour-laundering one — with
the single labelling caveat on R12 (§D).

## B. R2 tests (`b53bc7d`) — non-vacuity

- **`budget_estimate` table (new file, 8 tests)** — every case is
  an exact-tuple assertion on `estimate_from_spec`: seed floor
  beats declared-low (3,3); nested `{spec}` unwrap (2,2);
  depth-0 ceiling clips declared-high 500→(1,1); engine defaults
  (absent caps → (100,100); declared cap honoured (7,7));
  declared-0 unbounded = `i64::MAX/4` yet depth-0 still ceilings;
  duplicate/empty seeds deduped in floor; batch ops price the URL
  list (3,3) incl. empty→(1,1) minimum; other ops (1,1). These
  pin the derivation arithmetic exactly — merely-not-crashing
  would pass none of them if the estimator regressed.
- **`declared_low_max_pages_cannot_under_reserve`** — behavioural:
  3-seed/declared-1 crawl holds exactly 3 (`pages_used == 3`),
  and a follow-up 3-page submit against cap 5 is rejected. Proves
  the floor in the reservation path, not just the pure function.
- **`declared_high_…_clipped`** — depth-0/500 declared holds
  exactly 1; two such holds total 2. Proves the ceiling in the
  reservation path.
- **`failed_job_records_actual_usage_incurred`** — fabricates 2
  completed frontier pages, revokes, drives claim-rejection;
  asserts `error_kind == "authz_revoked"` exactly and
  `pages_used == 2` (actuals kept, only unspent hold released).
- **`concurrent_sync_extracts_admit_exactly_cap_many`**
  (nyx-server budget_sync) — 6 concurrent sync extracts against
  cap 2: exactly 2×200 + 4×429 counted, any other status panics,
  post-hoc usage == 2. Exact-count concurrency proof of atomic
  reservation on the sync path.

**Phase 2 assertions untouched — verified:** `git show b53bc7d`
numstat for `crates/nyx-jobs/tests/jobs_service.rs` is **+148/−0**
(additions only; the Phase 3 tests append after the Phase 2
suite), and no nyx-auth test files were touched by the commit.
PHASE3.md's "existing Phase 2 budget tests unchanged in
assertion" is accurate.

## C. R4 tests + grep claim

- **`audit_append_failures_are_counted_never_silent`**
  (nyx-jobs audit_visibility): the injected `FailingAuditStore`
  wraps a real SQLite store and genuinely fails `append_audit`
  with `StoreError::Busy` while armed (:51–66) — not a mock that
  always succeeds. Asserts: propagating `audit()` returns Err
  **and** counter == 1; `audit_best_effort()` proceeds with
  counter == 2; healthy sink then records (id > 0) with counter
  unmoved. Counter increments are asserted exactly, on both
  surfaces named in the claim.
- **`stdio_principal_resolution_success_and_failure_are_audited`**
  (nyx-cli mcp_stdio_audit): calls the real
  `nyx_cli::mcp_principal` and asserts against **store rows**
  (`list_audit`), not log text: success row
  (`authn.success`/`mcp.stdio`/principal id), unknown-agent
  failure row (`authn.failure`, principal `unresolved`, detail
  contains the agent name), missing-agent failure row
  (`missing_agent` detail). Covers 3 of the 5 failure branches
  PHASE3.md enumerates (unknown/missing tested; revoked/TTY
  paths exist in code but are not exercised here — coverage
  note, not a claim defect).
- **Grep claim — verified.** `let _ = …audit` across
  nyx-server/nyx-mcp/nyx-jobs/nyx-cli/nyx-auth sources returns
  exactly one hit: the doc comment at nyx-auth/src/lib.rs:583
  that names the removed pattern. `audit_best_effort` call sites
  plus the counter (`audit_failure_count`, nyx-auth :605) and
  the `/metrics` exporter (`nyx_audit_dropped_total`,
  nyx-server :1489–1491) are all present as documented.

## D. Spike records: pre-registration and verdict mapping

**Order — verified.** Criteria commit `9351742` is timestamped
2026-12-16 12:38 +0200 (10:38Z); the first spike dispatch
(49781647768) was created 11:04Z the same day. Criteria precede
runs. architecture.md §7.1/§7.2 texts at HEAD match the spike
records' quoted criteria (pass/fail/partial definitions,
environment-incapable carve-out), with outcome paragraphs
*appended* after the criteria text (architecture:1246, :1281) —
spot-checked textually, no criteria rewrite visible.

**R1 numbers — verified in logs.** `R1_POSITIVE_CONTROL:
leaked=6` on both attempts (49781647768 and 50024302727 logs);
attempt 2 shows Chrome starting in-netns (wrapper stderr tee
captured `DevTools listening on ws://127.0.0.1:39123/…` per the
record — log tail shows the 127.0.0.1 DevTools line) followed by
host-side `Connection refused (os error 111)` — ENVIRONMENT-
INCAPABLE mapping is faithful: positive control proves counting,
0 of 3 trials measurable, no pass claimed anywhere.

**R12 numbers — verified; label is the one judgement call.**
Log envelope line reproduces every documented figure exactly:
`frames=52 fps=0.80 elapsed_s=65.2 size_min_est=8452
size_max_est=38396 size_mean_est=28825 ack_mean_ms=0
ack_max_ms=2 late_frames=9 slow_paused=true`. The probe's own
operational bar (probe doc Method: "Pass bar … ≥60 frames"),
implemented as the test assert (lib.rs:4133), evaluates to
**`R12_VERDICT_FAIL` in the log** — and the docs record PARTIAL
PASS by mapping to architecture §7.2's criteria text instead
(probe doc:81–86 discloses this explicitly: the ≥60 assert is
"stricter than the pre-registered criteria… criteria were not
weakened post-hoc"). QA's judgement: the *disclosure* is
honest and the numbers are exact, and under §7.2's text
(sustained ack-flow frames observed, resumed after pause,
envelope below the 2–5 fps spec defaults) "partial pass" is a
defensible mapping — but PHASE3.md's summary omits both the
≥60 miss and the 9 late frames, so a reader of the tracker alone
would not learn that the probe's own sustained-flow bar failed.
Smallest fix: one clause in PHASE3.md's R12 paragraph ("the
probe's ≥60-frame sustained bar was not met (52); partial-pass
mapping per §7.2 disclosed in the probe record"). No capability
overclaim results either way: `screencast` stays false in code.

## E. Doc integrity

- **Decision rows annotated, not rewritten — verified
  mechanically:** for each of R1/R2/R4/R7/R12, the first 300
  characters of the original (`cce75bc`) table row are present
  verbatim in HEAD, with outcomes appended as trailing clauses
  ("**Batch 0 outcome:** …"). The append-only convention the
  plan states for itself is honoured.
- **Chief arbitration appendix — present** (PHASE3.md:802ff)
  with substantive rulings F-1 (FR-20 gated on §8 amendment),
  F-3 (FR-22 disposition for all 11 actions at Batch 1 entry),
  F-4 (external-CDP ruled in, behind session-wiring Gate B),
  F-5 (chunking defaults to Batch 4 entry), F-6 (qualified
  Gate B naming). F-2 (MSRV text) is the corresponding body flag.
- **§7.1/§7.2 outcomes present** in architecture.md (above).
- **TCP-only non-claim present:** SECURITY.md:23–29 ("WebRTC/
  QUIC UDP egress is not contained… `network_isolated` remains
  false") and README.md:49–50 (TCP-only render containment).
- **Capability flags:** production launch claims neither flag —
  `Capabilities` construction sets navigate/input/screenshot only
  (lib.rs:1294–1299); `screencast: true` appears nowhere;
  `network_isolated = true` is set solely after a successful
  isolated launch (lib.rs:1717), i.e. the claim mechanism, not a
  default claim.
- **No exit language:** "Phase 3 exit is not declared" entries
  stand (PHASE3.md:797–799 and throughout); Batches 1–6 each
  still read `_Not started._` (six occurrences, :775–795).
- **NFR-10 MSRV fix — present, single hit:** exactly one `1.94`
  in product-spec.md, at NFR-10 (line 275), date-stamped and
  tied to Cargo.toml as the executable source; the original row
  structure is retained with the fix inline.

## F. Residuals — nothing dropped silently

Cross-checked the backend residual list against PHASE3.md:
sync-map counting remainder (PHASE3.md:662–663 + code comment),
R4 rotation race (PHASE3.md:689–694 + FileAuditSink text),
R7 carried measured residual with full numbers (:730–754),
R12 fps-unmeasured caveat (:722–723, probe:91–92), weekly
s3-spike red-by-design note (:762–764 and the R1 row itself).
All five are present in the tracker with numbers or explicit
remainers. The only residual-adjacent item phased outside
Batch 0's list is the R12 ≥60-bar disclosure gap in the
*summary* (§D) — recorded in the probe doc, missing in the
tracker paragraph.

## QA position

**Batch 0 evidence package is accurate enough to clear Batch 1
entry on the technical gate** — subject to the security delta
(the separate half, not assessed here) and the session-wiring
Gate B conditions PHASE3.md itself names. Every run id, SHA,
conclusion, median, hash-adjacent figure and envelope number I
spot-checked reproduces from gh or the artefacts; the R2/R4
tests assert exact counts, kinds and store rows rather than
absence-of-crash; pre-registration demonstrably precedes the
runs; and the doc edits are append-only annotations over intact
originals.

Smallest remaining fixes (none blocking Batch 1 entry):
1. Add the R12 ≥60-bar disclosure clause to PHASE3.md's R12
   paragraph (52 frames, bar not met, partial-pass mapping).
2. Extend the stdio-audit test to the revoked/TTY failure
   branches it claims in prose, or trim the claim to the three
   branches tested.
3. Correct the S4-style counting text if/when Phase 3 docs get
   their next pass (no Phase 3 analogue found blocking here).
