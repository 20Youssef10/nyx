# Phase 4 Batch 0 delta QA review — P4R-1, P4R-2, P4R-3 sweep, comparator

- **HEAD verified:** `bf001bd` (“docs(phase4): Batch 0 completion
  record”), `main...origin/main` clean apart from this report and
  the parallel security delta (below).
- **Date:** 1 January 2027. Read-only QA: no code edits, no cargo
  runs; `gh` read-only calls, artefact downloads, and code/test
  reading only. This file is the sole write.
- **Subject:** the Batch 0 completion record in
  [`../PHASE4.md`](../PHASE4.md) (`:916-1095`, normative rows
  `:131-152`, Flag F-9 `:841-858`) against commits
  `6997be6..bf001bd` (range base `7082daa`).
- **Method:** every named test located in source, read for
  non-vacuity, and cross-checked in CI logs; run IDs/SHAs/conclusions
  re-fetched; both artefacts re-downloaded and recomputed; diffs
  inspected for wiring honesty, scope absences, and annotation
  integrity. Security positions are the security delta’s; where
  this review touches visibility/settle semantics it verifies the
  test evidence independently.

## Verdict summary

| Item | Verdict |
|---|---|
| P4R-1 sync-scrape origin visibility (schema v11) | **Verified, with carried residuals** (F-9; PG seeded-upgrade fixture) |
| P4R-2 drained-sample soak alignment | **Verified** |
| P4R-3 item 1 redirect wire test | **Verified** |
| P4R-3 item 2 REST + MCP egress legs | **Verified** |
| P4R-3 item 3 refusal floor exact ⅓ | **Verified** |
| P4R-3 item 4 settle-upward exact assert | **Verified** (both backends) |
| P4R-3 item 5 ticket failing-sink | **Verified** |
| P4R-3 item 6 second-socket holder | **Verified in constructible form, with residual** (disclosed substitution) |
| P4R-3 item 7 Studio pixel-change | **Correctly deferred to Batch 5** (untouched) |
| P4R-3 item 8 halved confidence 0.475 | **Verified** |
| P4R-3 item 9 repair-failure settle fix | **Verified** (one Low docs-accuracy defect, QA-D1) |
| Single-node comparator (Batch 2 denominator) | **Verified arithmetically**, caveats as recorded |
| Run integrity / 9 pushes / docs integrity | **Verified** (one stale comment, QA-D2) |

**Overall QA verdict: PASS WITH RESIDUALS.** No critical or
blocking defect. The residuals are already carried openly in the
completion record (F-9, PG upgrade fixture, comparator caveats)
or recorded here (QA-D1/D2, item-6 form). **Batch 1 technical
entry (QA gate): CLEARED**, subject to the two administrative
conditions in §7 (both review files committed; F-9 dispositioned
at the Batch 1 design gate as planned).

## 1. P4R-1 — sync-scrape snapshots resolvable by creator only

**Wiring (production paths, not test-only).**

- `execute_scrape` persists via
  `put_snapshot_with_origin(bytes, ct, creator_principal_id,
  Some(requested_url), now)` (`crates/nyx-jobs/src/scrape.rs:286-295`);
  REST (`nyx-server/src/lib.rs:2038`) and MCP
  (`nyx-mcp/src/lib.rs:1255`) thread the authenticated principal’s
  id through `ScrapeExecutionOptions.creator_principal_id`
  (internal, defaults `None`). No `creator_principal_id` reaches
  the CLI (no-store path unchanged).
- Schema v11 both backends: `snapshot_origins(snapshot_id,
  principal_id, url, created_at)`, PK `(principal_id, snapshot_id,
  url)`, indexes on snapshot and principal
  (`nyx-store/src/lib.rs:1337-1345`, `pg.rs:474-482`). Dedup is
  honest: identical bytes share one snapshot row; each
  principal/URL keeps its own origin row (SQLite `INSERT OR
  IGNORE`, PG `ON CONFLICT DO NOTHING`).
- Both scoped queries gain the origins `EXISTS` clause beside the
  existing clauses, at parity on SQLite (`lib.rs:4684,4728`) and
  PG (`pg.rs:1887,1917`). `snapshot_url_scoped` order is identical
  on both backends: caller’s own origin first, then pages row;
  unscoped (owner) caller falls back to the latest origin by any
  principal; a scoped caller never receives another principal’s
  origin URL (`lib.rs:5187-5222`, `pg.rs:1827-1858`).
- Answer URL branch walks only caller-scoped recents and compares
  `snapshot_url_scoped` (`answer.rs:477-498`); by-id path checks
  `snapshot_visible_to` before body fetch (`answer.rs:505-512`);
  recall uses the scoped resolver (`recall.rs:161`). Foreign
  failures are the same constructions as genuinely-absent inputs:
  `no snapshot for url '{url}' in the caller's corpus` and
  `snapshot '{id}' not found` (the id token is caller-supplied) —
  indistinguishable apart from the caller’s own input.

**Tests (read; non-vacuity confirmed; green in logs, §6).**

- `sync_scrape_visible_to_creator_by_url_and_id_foreign_not_found`
  (`crates/nyx-jobs/tests/answer.rs:756`): real loopback sync
  scrape with creator threading; creator answers by URL and by
  id (citations carry the snapshot id and URL; provider calls
  exactly 2); recall hit carries the origin URL; foreign principal
  gets `NotFound` by URL **and** by id with provider counter
  frozen at 2 and empty recall; owner-by-URL regression included.
- `sync_scrape_without_creator_stays_owner_only` (`answer.rs:926`):
  unattributed write stays owner-visible only, zero provider spend
  for the agent attempt.
- Store contract `snapshot_origins_scoped_visibility_and_url`
  (`crates/nyx-store/tests/contract.rs:993`): creator visible/
  listed/URL-resolved; foreign not visible, not listed, URL
  `None`; owner sees latest; second principal with same bytes at
  a different URL shares the snapshot id with per-principal URL
  resolution both ways; unattributed write owner-only.

**Schema evidence.** Fresh: `fresh_schema_version_is_current`
asserts SQLite versions exactly `1..=11` with `snapshot_origins`
present, and max-version/table on PG. Upgrade:
`v10_database_upgrades_to_v11_snapshot_origins`
(`v4_platform.rs:491`) deletes migration row 11 and drops the
table on a v11-initialised DB, re-inits twice (idempotent), then
proves origin writes/visibility. **Residual:** that fixture is
structural — no pre-v11 rows are seeded, so it proves clean
re-application and idempotence, not data preservation across a
populated upgrade; and there is no dedicated PG v10→v11 fixture
(the PG leg is fresh-apply in store-contract). The completion
record’s residual (4) discloses the PG half; the SQLite half is
equally dataless. Risk is low (v11 is additive
`CREATE TABLE/INDEX IF NOT EXISTS`, no altered tables), so this
is met-with-residual, not a blocker.

**F-9 confirmed as recorded.** Against
[`../architecture.md`](../architecture.md) §1.2 (`:167-216`): the
shipped table is `snapshot_origins(..., url, ...)` with no
`snapshots.principal_id` first-writer stamp and no `final_url`,
and URL matching is requested-URL only, whereas §1.2 specified
`snapshot_urls(requested_url, final_url)`, a first-writer stamp,
and `requested OR final` matching. QA additionally notes the
shipped write is two-step (snapshot put, then origin insert)
rather than §1.2(6)’s single failure domain: a crash/error
between steps leaves an owner-visible unattributed snapshot —
fail-closed direction, retry-safe via the conflict clause, and
`execute_scrape` surfaces the store error. None of this widens
visibility. F-9’s two divergences are real, honestly recorded,
and correctly routed to chief disposition at the Batch 1 gate
rather than silently normalised in Batch 0.

## 2. P4R-2 — descendant RSS judged on drained samples only

Code (`bench/harness/src/session_soak.rs`): workload rows are
hard-coded `drained: false` (`:948`); the drain poll (5 s cadence,
60 s deadline) flags rows drained only at/below baseline+2 and
stops after **five consecutive** drained rows (`:964-1000`); the
verdict statistic is the mean over `drained`-flagged rows only,
with `descendant_rss_n`/`drained_samples` recorded honestly on
timeout and an unverifiable-RSS reason at zero drained
(`:304-380`). Unit pins
`descendant_rss_judged_on_drained_mean_only` and
`descendant_rss_timeout_records_fewer_drained_and_growth_unverifiable`
green in the Rust logs (§6).

Artefact recomputation (smoke run `52889274653@4850b01`, segment-5
artefact re-downloaded): last workload row shows descendant count
13 / 1,372.15 MiB with `drained=false`, followed by exactly five
drained rows at 20.5 MiB; verdict fields `descendant_rss_n=5`,
`descendant_rss_drained_mean_mib=20.5`, growth `0.01953125` MiB
(+0.02 as recorded). Segment verdict `pass=false` with reasons
**only** the smoke-scale minima (80 sessions < 500; 0 recoveries
< 4) — correctly labelled non-evidence plumbing, as the record
states. Scored campaign `52652834231` (30 Dec 2026, attempt 1,
`fa0449adb`) was not re-run; the only later harness change is
`4850b01` itself. **Verified.**

## 3. P4R-3 sweep pins

- **Item 1 — verified.** `llm_http_cross_host_redirect_denied_on_wire`
  (`crates/nyx-llm/tests/http_contract.rs:166`): stub A
  (127.0.0.1) 302s to stub B (127.0.0.2); typed `Transport` error;
  target stub receives zero requests (`try_recv` must be `Empty`
  after a 200 ms settle; a followed redirect would first surface
  as `Ok`, failing `expect_err`). Green on ubuntu + MSRV (§6).
- **Item 2 — verified.** REST
  (`crates/nyx-server/tests/batch7_rest.rs:298`) and MCP
  (`crates/nyx-mcp/tests/mcp_surface.rs:542`): egress-denied
  `answer` returns typed `authz_scope_missing` (HTTP 403 on REST),
  `CountingProvider` stays 0, and a deny audit row attributed to
  the agent (`llm.answer` / `authz.scope_deny`, detail containing
  `llm:egress`) is asserted on both transports.
- **Item 3 — verified.** `refusal_floor_exactly_one_third_answers`
  (`answer.rs:977`): query tokens `{alpha, bravo, charlie}` with
  exactly one match answers at the floor (provider called once);
  `{…, delta}` (1/4) refuses with `REFUSAL_TEXT`, `llm_used=false`,
  zero further calls.
- **Item 4 — verified on both backends.**
  `llm_settle_upward_exact_counters_and_ledger`
  (`contract.rs:905`): reserve 100 → settle reported 170 leaves
  counters exactly 1 call / 170 tokens, ledger row reported=170
  against estimated=100, and exact cap behaviour (further 100
  denied at cap 250; 80 fits exactly). Green in SQLite legs of
  Rust runs and in the PG log of store-contract `53080656446`
  (`llm_settle_upward… ok` on Postgres); store-contract
  `53079307278@453d2dd` also concluded success.
- **Item 5 — verified.**
  `ticket_issue_failing_audit_sink_fails_closed_no_ticket`
  (`crates/nyx-session/tests/live_view.rs:1049`): flaky sink armed
  on the issue path ⇒ typed `AuditUnavailable`, no ticket-issue
  audit row of any decision lands, no ticket is returned;
  recovered sink then issues and consumes normally. (The test
  comment’s “proving the failed attempt minted nothing” slightly
  overstates what the recovery leg shows — the load-bearing
  evidence is the typed error, the absent row, and the unreturned
  ticket on an audit-before-mint path.)
- **Item 6 — verified in its constructible form; residual stands.**
  `ws_second_principal_ticket_cannot_take_holder_while_first_holds`
  (`crates/nyx-server/tests/live_view_ws.rs:574`): real listener;
  A holds a socket with A’s ticket on A’s session; B presents B’s
  own valid ticket against A’s session simultaneously ⇒ generic
  close 4401 with no session id in the reason; A’s stream
  continues (next frame id advances after ack); B’s ticket is not
  burned by the mismatch and opens B’s own session. The plan’s
  literal acceptance (“second principal’s ticket” contending for
  the same session) is not constructible through the public issue
  path — issue is ownership-gated, so a second principal cannot
  be minted a ticket for another’s session — and the completion
  record discloses exactly this substitution rather than claiming
  the literal form. What is proven is the security-relevant
  property (no cross-principal socket hijack/contend). Same-
  principal concurrent sockets remain idempotent by design with
  no exclusivity assert — recorded as residual (3), unchanged.
- **Item 7 — correctly deferred.** No `ui/` diff exists in
  `7082daa..bf001bd`; the item stays Batch 5-owned in the
  per-item table. Nothing was silently dropped or half-claimed.
- **Item 8 — verified.**
  `mixed_template_learner_halves_confidence_and_picks_most_common`
  (`crates/nyx-extract/src/lib.rs:3916`): single-template
  confidence asserted 0.95; mixed table/dl set asserts
  most-common selector wins at `(confidence − 0.475) < 1e-9` and
  exactly half the validated value, support `3/3`.

## 4. P4R-3 item 9 — repair-failure settle fix

Fix shape (`453d2dd`, `crates/nyx-jobs/src/llm_extract.rs`): on
repair-call provider error with call-1 usage preserved
(`done.usage` present), settle/record call 1 — reported totals
settle against the reservation, unreported keeps the reservation
as floor, one `llm-extract` ledger row written; the errored
repair call contributes nothing; only call-1 failure
(`usage: None`) releases. The diff is confined to that settle
path plus the harvested lockfile (see §5); no other product
surface moved.

Pins: extract layer
`llm_rung_repair_provider_error_preserves_call1_usage`
(call 1 reported 15 preserved, typed 503, `calls=2`, no records);
jobs layer `llm_extract_repair_failure_settles_call1_reported_usage`
(sequence fake: counters exactly 1 call / 50 tokens, one ledger
row 40+10=50 reported, settled call exhausts a 1-call cap, next
attempt `BudgetExceeded` with provider calls frozen at 2) and
`…_unreported_keeps_reservation_floor` (ledger row unreported,
tokens used equals the estimate, never zero). All green (§6).

**QA-D1 (Low, documentation accuracy).** The completion record’s
transparency note (`PHASE4.md:1048-1052`) is right that no
semantic red run was observed, but its parenthetical causes do
not match the run logs, and “the fix landed with the corrected
compile and is green” compresses the sequence:

- Pins commit `4ec87b0`’s run `53077947584` failed at compile with
  `E0308` mismatched types at `crates/nyx-llm/tests/http_contract.rs:174`
  (tuple-pattern over `TcpStream`, from `4635a4f` whose own run
  `53077906428` had been cancelled) — not “unused test binding” as
  the headline cause.
- Fix commit `453d2dd`’s own run `53079246125` failed with
  `E0599` (`list_audit` without `AuthStore` in scope,
  `batch7_rest.rs:349`, from `de3a246`); green arrived at
  `1677668` (run `53079792549`).

Batch-level outcome (pins + fix + import correction, all green at
head) is unaffected; the correction owed is an annotation with
the accurate causes, per the annotated-never-rewritten rule.
Owner: next docs touch / Batch 1 entry record. Non-blocking.

## 5. Comparator, run integrity, docs integrity

**Comparator arithmetic — recomputed from the artefact**
(`nyxbench-throughput-exit-53079261257`, run `53079261257@453d2dd`,
job `throughput-exit` success; other exit jobs correctly
skipped):

- Reps 160.45 / 159.62 / 158.38 pps → median **159.615… = 159.62**
  (artefact `median_pps` field matches the recomputed median).
- Windows 551.5 / 553.5 / 557.4 s (nominal 600), 0 failed pages,
  `corpus_exhausted=true` every rep; `pages_done + warmup_pages_done
  = 100,000` exactly in each rep — exhaustion inside the window
  is real and disclosed, not a short-count artefact.
- Phase totals (ms): store 7,464,162 (tx 7,353,294; claim
  4,972,031; blob 17,433) vs fetch 293,184 vs extract 10. Store
  share is **96.2%** of fetch+store+extract+other and **96.0%**
  of fetch+store+blob — “≈96%” is robust to the denominator
  choice (tx/claim are overlapping sub-phases, not additive).
  `1677668` after the comparator changes only a test import and
  README, so the binaries-at-`453d2dd` denominator claim holds.
  Residual (5) caveats (median-of-3, shared runner, exhaustion)
  are recorded in the batch record; the figure must be quoted
  with them, as the record itself does.

**Push/run integrity.** `7082daa..bf001bd` contains 10 commits
but **9 push events**: the Rust push-run heads in range are
`6997be6` (cancelled), `63329dc` (cancelled), `4850b01` (success),
`4635a4f` (cancelled), `4ec87b0` (failure, §4), `de3a246`
(failure, unused variable), `453d2dd` (failure, §4), `1677668`
(success), `bf001bd` (success) — `8d39c4c` was never a push head
(it rode in the `63329dc` push). “9 pushes total” is accurate as
pushes; the enumeration omits `8d39c4c` from the list while
noting the architecture landing separately. Head evidence:
Rust `53083211002@bf001bd` success (lint/test/MSRV/gen jobs all
success; WSL/platform skipped as dispatch-only), superseding and
agreeing with `53079792549@1677668`; store-contract
`53080656446@1677668` success (PG named tests verified in log).
Product code at `bf001bd` equals `1677668` (docs-only head), so
the `1677668`-anchored store-contract/throughput runs remain the
correct denominators.

**Named-test presence in head logs.** In Rust `53083211002` logs
(both ubuntu test job and MSRV job): `sync_scrape_visible…`,
`sync_scrape_without…`, `refusal_floor…`, both item-9 jobs tests,
`llm_http_cross_host…`, `answer_rest_egress…`,
`answer_mcp_egress…`, `ticket_issue_failing…`,
`ws_second_principal…`, `mixed_template…`,
`llm_settle_upward…`, `snapshot_origins…`,
`fresh_schema…`, `v10_database_upgrades…`, and both soak unit
pins — all `… ok`. In store-contract `53080656446` PG log:
`fresh_schema_version_is_current`, `llm_settle_upward…`,
`snapshot_origins…` — all `… ok` on Postgres.

**Docs/scope integrity.**

- P4R-1…P4R-8 rows: first-300-character prefixes identical to
  `6997be6` for all eight rows; Batch 0 verdicts are appended
  annotations, not rewrites.
- Absences verified: no `ui/` diff, no `research-docs/` diff in
  range; pins intact (`rmcp =3.13.0`, `chromiumoxide =0.9.1`,
  `object_store =0.14.2`); workspace `Cargo.toml` unchanged.
  Manifest diffs are dev-dependency edges only (`nyx-mcp`:
  `nyx-llm`, `nyx-jobs`, `async-trait`; `nyx-server`: `nyx-llm`),
  and the `453d2dd` lockfile diff adds exactly those edges plus
  a `tokio-tungstenite` label dedup — the “CI-harvested edges”
  claim is accurate. `gen` job success backs “no API diff”.
- README corpus-semantics paragraph (`1677668`) matches the
  shipped behaviour (own corpus by URL/id; foreign pages
  indistinguishable from nonexistent).
- **QA-D2 (Low, stale comment).** The doc comment on SQLite
  `snapshot_url_scoped` (`lib.rs:5181-5186`) says “pages-row URL
  first … else the caller’s own origin”, reversed against the
  code (origins first), the PG twin, and `PHASE4.md`’s record.
  One-line fix at next store touch.

## 6. Evidence inventory

| Claim | Evidence relied on |
|---|---|
| Head CI green | Rust `53083211002@bf001bd` success (lint/test/MSRV/gen); `53079792549@1677668` success |
| PG backends | Store-contract `53080656446@1677668` + `53079307278@453d2dd` success; PG log lines `… ok` |
| Comparator | Run `53079261257@453d2dd`; artefact `nyxbench-throughput-exit-53079261257` re-downloaded + recomputed |
| Soak smoke | Run `52889274653@4850b01`; segment-5 artefact re-downloaded + recomputed |
| Campaign untouched | Run `52652834231` attempt 1, success, 2026-12-30; only later soak-source commit is `4850b01` |
| Failure-chain honesty | Runs `53077947584` (E0308), `53078793868` (unused var), `53079246125` (E0599) log-failed inspected |
| Code/tests | `63329dc`, `4850b01`, `4635a4f`, `4ec87b0`, `de3a246`, `453d2dd`, `1677668` diffs; test bodies cited per item |
| Annotations/absences | Prefix comparison vs `6997be6`; `git diff 7082daa..bf001bd -- ui/ research-docs/` empty; pin grep |

## 7. Defects, residuals, and Batch 1 gate position

**Defects (new, QA-owned list).**

| ID | Severity | Item | Status |
|---|---|---|---|
| QA-D1 | Low | `PHASE4.md:1048-1052` transparency parenthetical misidentifies compile causes; fix-green sequence compressed (§4) | Open — annotate at Batch 1 entry; non-blocking |
| QA-D2 | Low | `snapshot_url_scoped` doc-comment order reversed vs code (`lib.rs:5181-5186`) | Open — one-line fix at next store touch; non-blocking |

No critical, high, or medium defects. No flaky-suite evidence was
found in the inspected runs (intermediate failures are all
explained compile/cancel events, each closed by a later commit
before head).

**Carried residuals (plan-owned, unchanged by QA).**
(1) F-9 chief disposition at the Batch 1 design gate (stamp +
final_url + naming, plus QA’s two-step-write note). (2) PG
seeded v10→v11 upgrade fixture (SQLite fixture likewise
dataless). (3) Item 6 same-principal socket exclusivity
(idempotent by design; hijack form pinned). (4) Item 7 pixel
assertion owed by Batch 5. (5) Comparator caveats travel with
the 159.62 denominator into Batch 2.

**Gate position.** QA clears Batch 1 entry on technical grounds:
P4R-1’s foreign-not-found behaviour and item-9’s settle semantics
are genuinely pinned, the sweep items are green at head on both
toolchains and both store backends where required, and the
comparator denominator is arithmetically sound. Two
administrative conditions before the entry is *recorded*:
(a) commit the Batch 0 review pair — the security delta
([`security-batch0-delta.md`](security-batch0-delta.md), present
in the worktree at verification with a YES sign-off) and this
file are not yet in the repository at `bf001bd`; (b) record the
F-9 disposition and the QA-D1 annotation in the Batch 1 status
entry. Neither condition requires code change or re-runs.
