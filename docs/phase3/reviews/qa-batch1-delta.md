# QA delta verification — Phase 3 Batch 1 close-out (HEAD `c1a3a8b`)

> Scope: Gate B test non-vacuity (gate_b.rs, session_contract.rs),
> run-ID integrity, wiring honesty (MCP/REST/CLI), store v7,
> script YAML + recording export, NYX_IN_NS token, docs integrity.
> Method: test code read in full, handlers read, `gh run view`
> read-only for run 52049815694 (log greps) and the cited
> iteration-run chain, git-history checks (diffs on mcp_surface,
> PHASE3 rows, push counts). No edits, no cargo, no commits.

## Verdicts by item

| Item | Verdict |
|---|---|
| A Gate B tests non-vacuous (evaluate/deny, injected, revoked, audit-fail, isolation, attribution) | **Verified** |
| A `ttl_and_caps_enforced` proves TTL/caps | **Partially** — asserts recorded budget/TTL fields only; no expiry or cap enforcement exercised (§A) |
| A `session_core_actions_contract` drives all 12 actions + dump/fingerprint/stale-ref/ActionLog | **Verified** (two conditional legs noted) |
| A Audit-failure injection is real (production path) | **Verified** |
| B Run integrity (≥6 spot-checks incl. 52049815694, cc85844 harvest) | **Verified** |
| B Push-count overrun reported honestly | **Verified** |
| C Wiring honesty (factory-less 503, assertion diff, answer/search 503, no watch) | **Verified** |
| D Store v7 both backends + ordering/length fixes; PG fresh-DB test coverage | **Partially** — code correct both backends; fresh-v7 creation covered only implicitly via SQLite harness inits (§D) |
| E Script runner per-action grants + recording gaps/redaction | **Verified** (no sentinel-fill export test exists; redaction proven by code path, §E) |
| F NYX_IN_NS token + zero production callers | **Verified** |
| G Docs integrity (Batch 1 record, Batch 0 rows untouched, R12 clause, QA micro-fix) | **Verified** |
| H Residuals completeness (CDP bypass, JS-assist, push overrun, TTY inspection-only) | **Verified** — all four present |

## A. Gate B test non-vacuity

Harness design is sound for the claims: the service under test is
the production `SessionService` over a real SQLite `AnyStore`,
real `PrincipalService` principals with scopes, and a fake driver
whose `evaluated` counter is the execution witness. Audit rows are
queried from the store (`list_audit`), never from logs.

| Test | Assertion audit |
|---|---|
| `gate_b_evaluate_without_grant_denied_and_audited` | Exact status string `authz_scope_missing` (gate_b.rs:366); driver `evaluated == 0` (:367–373); store audit contains `session.act.evaluate` (:375–378); ActionLog row exists for the denied action (:380–382). Proves deny+no-execution+audit+log. |
| `gate_b_page_injected_evaluate_…` | Page content (with an explicit injection instruction) is extracted as data (`status ok`, no error), then the injected evaluate is denied with the same exact kind + zero driver executions + audit row (:417–441). The "injected" flavour is presentational — the gate cannot distinguish the two requests, which is precisely the security property; honestly framed in the test comment. |
| `gate_b_revoked_grant_mid_session_…` | Granted evaluate executes (counter 1), grant revoked via the service's own `revoke_grant`, next evaluate denied `authz_scope_missing` with counter still 1, `session.grant.revoke` + deny audit rows present, ordinary `List` still ok (:468–522). Mid-session revocation effectiveness proven. |
| `gate_b_audit_failure_on_evaluate_fails_closed` | See below — real injection. |
| `multi_principal_isolation_…` | Cross-principal act **and** close both `SessionError::NotFound` (typed, no existence leak), owner unaffected (:587–611). |
| `snapshot_attribution_…` | Creator visibility true, foreign false (`snapshot_visible_to`), *and* the row itself carries `session_id` + `principal_id` (:641–661) — the R9 attribution the 1f196aa read fix exists for. |
| `ttl_and_caps_enforced` | **Weakest test in the suite.** It asserts only that the created row *records* pages=1/minutes=10 and TTL invariants (`idle_ttl_s > 0`, `hard >= idle`) (:694–696). The test's own comment concedes page-cap *enforcement*, TTL expiry and minute-cap behaviour are not exercised (gate_b.rs:669–673). The PHASE3 evidence record does not name this test (correctly — it names the five Gate B tests above), so no doc overclaim results; but the test name overpromises what it proves. |
| `session_core_actions_contract` | Genuinely drives all **twelve** actions (navigate/list/click/fill/select/hover/scroll/press_key/wait_for/extract/screenshot/evaluate + assert inside the click batch) over the production proxy-pointed Chromium launch on fixture pages (:221–426). Dump shape asserted (`dump_version==1`, epoch ≥1, refs non-empty, :253–265); CSS click mutates then Assert(TextPresent "1") passes; ref-click leg is conditional on a ref being found (guarded `if let Some`, :293) but the dump assert above guarantees elements exist, and ref-finding falls back to `ref_id == "n1"` — practically always taken; fill/select/hover/scroll/press_key/wait_for each `status ok`; extract value contains fixture title; screenshot id present; granted evaluate returns the exact JSON value. Stale-ref leg: post-navigation ref click fails with exact typed status `element_not_found` **and** carries a fresh dump (:475–482), guarded by `if let Some(stale)` — the preceding List objectively produced elements (same guarded shape as counters elsewhere), so the guard is not a vacuity hatch in practice, but it is a conditional assert worth noting. ActionLog completeness: all twelve kinds present and seqs exactly 1..=n consecutive (:487–511); R9 visibility re-asserted; close idempotent (double close same id). |

**Audit-failure injection — real.** `FlakyAudit` wraps the real
`PrincipalService<AnyStore>` and fails the *next* append with
`StoreError::Busy` (:226–250); it is wired as the `AuditSink` into
the production `SessionService::new` (:287–293) — there is no test
back-dooring around `service.act`. The test arms one failure,
expects precisely `SessionError::AuditUnavailable` from `act`
(:549–552), driver counter 0, and `denied_count() >= 1` (:553–560).
The production path it exercises is the consequential-aware
`audit_row(fail_closed=true)` → `AuditUnavailable`
(nyx-session lib.rs:717–745, :1300–1409). This is the correct
shape of proof for fail-closed-on-audit-failure.

One honesty note in the suite's favour: `session_contract.rs`
skips *vacuously-honest* when no Chromium is discoverable
(:124–133), with `NYX_SESSION_CONTRACT_REQUIRE_BROWSER=1` turning
absence into a hard failure. In the cited CI run the browser was
present and the leg executed (§B), so the green is real, not a
skip-pass — but any future environment without Chromium would
green-light this file silently except for the SKIP log line.

## B. Run integrity

Spot-checked 8 of the ~27 cited iteration runs via gh
(52030343050@b09893a failure, 52031621937@9af30a0 failure,
52035485862@c2e185d failure, 52036096877@cc85844 failure,
52038378090@9bce3e1 failure, 52048772845@91e6c69 failure,
52049815694@90db4e0 **success**). Every conclusion/SHA matches
the PHASE3.md:66–78 chain (all intermediate runs failing is
consistent with the described 15-fix CI cascade; only the final
run is claimed success). Run 52049815694 jobs: lint/test/msrv/gen
all success. Its log confirms the suites actually executed in
both ubuntu and msrv jobs: all four `gate_b_*` tests ok,
`session_core_actions_contract … ok` (≈7 s in ubuntu — a real
Chromium execution, not the skip path), no SKIP line.

`cc85844` harvest claim: that run is indeed recorded failure
(the gen artefact harvest pattern from earlier phases — lockfile
and regenerated artefacts taken from a run whose test leg failed
on pre-fix code); PHASE3.md:861–862 describes it neutrally as
"regenerated artefacts + harvested Cargo.lock", and the
subsequent run at that commit being red is not concealed (it is
in the same enumerated chain). Acceptable as recorded.

**Push-count honesty — verified.** PHASE3.md:77–78 and :865–866
state Items 4–7 "exceeded the six-push reporting threshold" /
"exceeded the six-push reporting threshold (see run log)" rather
than claiming compliance, and the full per-commit run chain is
enumerated at :66–76. Counting the chain: 2 pushes for Items 1–3
(b09893a + the gen harvest era) then 25 further CI iterations —
the "~17 iterations" in the brief is the backend's own count;
the doc's qualitative "exceeded" plus the complete enumerable
chain is the honest record. No silent compliance claim.

## C. Wiring honesty

Handlers read as claimed:
- **MCP** (`nyx-mcp/src/lib.rs:1617–1700`): `session_create/act/
  close` require the `session` scope, return
  `ConfigurationRequired` via `err_result` when
  `services.sessions` is `None`, else delegate to the erased
  service. Evaluate-class batches and cdp/profile creates are
  additionally MRTR-elicitation-gated in the gate layer
  (:643–688, :745–790 summaries name targets without secrets).
- **REST** (`nyx-server/src/lib.rs:447, 581–660`):
  `sessions: Option<Arc<dyn ErasedSessionService>>` on app state;
  create/act/close routes return honest 503 configuration errors
  factory-less, delegate when attached.
- **CLI**: `session create`/`session run` embedded one-shot hosts
  (nyx-cli lib `run_script` call at :2388); `session watch`
  prints the v1.1 note (main.rs:1322) — absent as documented.
- **answer/search** remain advertised `configuration_required`
  stubs (:1138–1140, :2418ff) — untouched.

**`mcp_surface.rs` diff in the wiring commit range — verified no
weakening.** The complete diff (`b09893a..90db4e0`) is three
lines: a comment explaining the new semantics and
`("session_close", json!({}))` → `json!({"session_id": "ses_none"})`.
That last change is a *strengthening* in disguise of nothing —
the pre-Phase-3 payload `{}` reached the old stub's
configuration_required response before argument validation; the
real handler needs a session_id to reach the factory-less 503,
and the test still asserts the 503 outcome class alongside
answer/search in `config_required_tools_advertise_honestly`. No
assertion was deleted or loosened. (Attribution note: the brief
names `9af30a0`; the actual edit landed in the follow-up wiring
commit `dd2e9a7` — the diff content is identical either way.)

## D. Store v7

**Both backends apply v7 — verified in code.** SQLite:
guarded attribution ALTERs *before* `SCHEMA_V7` statements and
their dependent indexes, with a snapshots-table-existence guard
for partial fixtures (lib.rs:1429–1484 — the `9bce3e1` ordering
fix plus `1451a65` conditional-index fix are both visible in
final form). PG: `PG_V7_ALTERS` then `PG_SCHEMA_V7` then version
mark (pg.rs:672–682), all `IF NOT EXISTS`-style idempotent DDL.

**Fresh-DB coverage — SQLite yes (implicit), PG no explicit
test.** Every harness in these suites calls `init_schema()` on a
fresh DB (gate_b.rs:276, session_contract.rs:146), so fresh-DB
v7 creation (the exact `9bce3e1` failure mode: indexes
referencing not-yet-added columns) is exercised on every test
run on SQLite. On PG, coverage is the live store-contract leg
(50024313890-class runs) whose harness also inits fresh — but
there is no PG test asserting version 7 specifically or a
fresh-vs-upgrade distinction; the version-list assertion
(`vec![1..7]`, v0_frontier.rs:42) is SQLite-only. So: the
ordering bug class is covered where it manifested (SQLite
fresh DB) and exercised-but-unasserted on PG.

**Attribution reads (`1f196aa`) — covered by assertion.**
`gate_b.rs` snapshot test asserts `rec.session_id` and
`rec.principal_id` on the row returned by `get_snapshot`
(:654–661) — precisely the columns the fix added to the SELECT
lists in both backends. If either backend's read dropped the
columns again, that test fails (None ≠ Some).

## E. Script YAML + recording

**Runner grants are per-action, structurally.** `run_script`
(nyx-session lib.rs:1201–1233) creates the session then delegates
the whole batch to `act()` — the same per-action, per-navigation
grant re-checks (live principal re-read + grant-row check,
lib.rs:669–716) that the Gate B tests prove. There is no
run-start-only authorization path to bypass; a script cannot
smuggle an evaluate past the gate because enforcement lives in
`act`, which the script runner cannot avoid calling.

**Recording gaps + redaction — code-verified; sentinel test
absent.** Export maps fill/type/evaluate/fill_credential rows to
`RecordedGap`s and never emits them as steps (script.rs:298–340);
the on-write redactor replaces fill text/value and type text
with `<redacted>` and evaluate scripts with their sha256
(lib.rs:1987–2042), so no raw secret can reach the log the
export reads. The existing export test (script.rs:714–746)
proves round-trip + gap counting for an evaluate row and
re-parses its own YAML — but **no test constructs a fill with a
recognisable sentinel and asserts its absence from exported
YAML**. The protection is real in code (redaction happens at
ActionLog write, before export ever sees the row), yet the
specific regression a future refactor could introduce —
unredacting fill values — has no failing-test guard. Smallest
fix: one test row with `"text":"SENTINEL-SECRET-99"` → export →
assert YAML does not contain the sentinel and gaps include the
fill.

**Replay contract — matches implementation.** Exported YAML
header states exactly the implemented guarantee ("same script
over same starting page state yields same ActionLog shape; no
determinism against a live site; grants re-checked at replay",
script.rs:349–354), and PHASE3.md's Item 6 disposition words it
identically. Password-literal lint (`password_literal_fill_…`,
script.rs:708–712) additionally rejects literal fills into
password inputs at parse time.

## F. NYX_IN_NS token (Item 7)

**Verified.** The guard is per-launch token equality
(`in_ns_guard_satisfied`, lib.rs:1447–1451) with the wrapper
comparing against the generated token, not presence (:1885);
`sudo env NYX_IN_NS={token}` passes the launch-specific value
through sudo's env reset (:1880). The unit test
`isolated_token_guard_rejects_preset_env` (lib.rs:3385–3399)
proves: token non-empty and ≠ `"1"`, pre-set `"1"`/unset/empty
all rejected, exact token accepted, successive tokens differ.
Repo-wide grep: `launch_isolated_linux` has **zero callers
outside nyx-render's own tests** — test-only as documented,
PHASE3.md:768ff residual (d) accurate.

## G. Docs integrity

- **Batch 1 status complete** (PHASE3.md:790–943): FR-22
  disposition table (all 12 actions, none deferred), recording
  disposition, FR-21 attach disposition, outcome paragraph with
  commit range + green run, wiring map, QA micro-fix record,
  Gate B evidence record naming the five hermetic tests and
  the pinned-Chromium contract legs, security pointer slot, and
  residuals (a)–(e).
- **Batch 0 rows untouched — verified by diff.** `a64fc4a..HEAD`
  deletions in PHASE3.md are exactly: the R12 paragraph's closing
  lines replaced by the same text plus the disclosure clause,
  the `### Batch 1 status / _Not started._` header replaced by
  the entered status, and the Batch 1 entry-conditions block.
  No Batch 0 outcome text, run id or verdict was altered;
  decision rows remain append-annotated.
- **R12 disclosure clause present** (`4c983f3`, PHASE3.md:739–742):
  names the ≥60-frame bar, the in-log `R12_VERDICT_FAIL`, the 52
  frames, and the §7.2 mapping — precisely the fix my Batch 0
  review requested.
- **QA micro-fix 2 disposition — verified recorded and honest.**
  New test `stdio_principal_revoked_and_owner_via_agent_are_audited`
  (mcp_stdio_audit.rs:101–147) asserts store rows for both new
  branches (`reason:"revoked"` detail, `owner_via_agent_forbidden`
  detail). The TTY branch: the test comment (:94–99) argues it
  is *actually exercised* in CI (stdin not a TTY there) but
  deliberately not asserted because a developer-terminal run
  would take the success path instead — and PHASE3.md's record
  says "covered by code inspection against the `tty_required`
  detail". That is an honest inspection-only disposition, not a
  silent trim: the Batch 0 claim it supports ("rows audited on
  every branch") is the one place where wording slightly
  outruns the tests (TTY branch unproven by assertion), and the
  record now says so.
- **Batches 2–6** still `_Not started._`; no exit language
  (grep-clean; the exit section remains "not declared").

## H. Residuals completeness

All four brief-listed items are present in PHASE3.md's Batch 1
residuals block (:925–935): (a) CDP-attached traffic bypasses
the filtering proxy (FR-21 residual, stated with the still-live
Nyx-side checks), (b) JS-assist resolution surface note,
(c) recording gaps by design, (d) NYX_IN_NS/isolated-launch
test-only status, (e) ordinary-action audit-failure proceed
semantics. The push overrun is in two places (:77–78, :865–866)
and the TTY inspection-only disposition in the QA micro-fix
record. Nothing from the backend report appears dropped.

## QA position

**Batch 1 evidence is accurate.** The Gate B tests prove what
their names claim — with the sole exception of
`ttl_and_caps_enforced`, which proves recorded fields, not
enforcement (and is not cited in the evidence record, so the
record itself does not overclaim). Wiring is honest 503-where-
unconfigured with no weakened assertions; the four-way and
contract legs genuinely ran in CI; store v7 is correct in code
on both backends with the ordering failure class covered on
SQLite fresh-DB paths.

**Gate B evidence (as test evidence) is sufficient to support
security's judgement call**: the four named conditions each
have a non-vacuous, store-asserted test against the production
service composition, the audit-failure injection traverses the
real fail-closed path, and the pinned-Chromium contract leg
exercised all twelve actions through the proxy with typed
denial evidence. The judgement itself (whether these conditions
are *the right* conditions for interactive power) remains
security's to make in the delta review PHASE3.md slots at
`security-batch1-gateb.md`.

Smallest remaining fixes, none blocking:
1. Sentinel-fill recording-export test (§E) — one test.
2. Rename or extend `ttl_and_caps_enforced` so the name matches
   its assertions (recorded-fields), or add one acted-upon
   cap-expiry assert.
3. PG fresh-v7 version assertion in the contract suite
   (one list-membership assert on the live leg).
