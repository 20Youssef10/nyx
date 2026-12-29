# QA delta verification — Phase 3 Batch 5 close-out (HEAD `b91d304`)

> Read-only verification against the tree at `b91d304` (docs head;
> last code head `48524ec`). Evidence: screencast contract and
> config tests, session ticket/lease code and the live_view +
> live_view_ws + HITL test files read in full, Studio live-view
> source and Playwright spec read, `gh run view` for ten cited
> runs, the full s3-spike job log for 52571544188 downloaded and
> grepped leg-by-leg, Studio run 52571534984 log grepped, git
> history/diffs for push arithmetic, doc integrity, R10-style
> untouched checks, and a live crates.io re-fetch for
> tokio-tungstenite. No edits, no cargo, no commits.

## Verdicts by item

| Item | Verdict |
|---|---|
| A Run integrity (10 spot-checked runs, SHA + conclusion) | **Verified** |
| A Push arithmetic (20 pushes / 21 commits) | **Verified exact** |
| B Screencast contract leg ran and passed in 52571544188 | **Verified** (`SCREENCAST_TEST_EXIT=0`, `SCREENCAST_CONTRACT_OK`) |
| B R12 re-run identical, ≥60 bar still `R12_VERDICT_FAIL` | **Verified in log** |
| B Withheld-ack bound + resume + stop/restart + JPEG shape | **Verified** (bounded-poll, not timed-sleep, proof) |
| B Base64 decode correction plausibility | **Verified** (6338–12198 decoded vs 8452+ wire; ~¾ ratio holds) |
| C Config-defaults literal pin + unsupported defaults | **Verified** |
| C `screencast: true` managed-only | **Verified by construction-site read** (attach stays false) |
| D Ticket tests (bind/single-use/expiry/revoke-hash-only/audit-absence) | **Verified** |
| D Issue gates pre-mint (foreign/credentialed/incapable) | **Verified** (typed + audited; no mint on refusal paths exercised) |
| D Audit-fail-closed on ticket issue | **Verified by code trace; no dedicated failing-sink test for issue** (§D) |
| E Input-owner tests (takeover/conflict/actor/redaction) | **Verified** |
| E Race test determinism (blocking fake, no sleep-arbitration) | **Verified** |
| E Idle expiry 120 s | **Verified** (injected-clock `*_at` APIs end-to-end in the live-view suite) |
| F WS roundtrip + rejections (4401 generic, bearer-alone, replay, malformed 1008) | **Verified** |
| F Holder binding (non-owner poll denied) | **Verified at service layer**; no second-socket transport test (§F) |
| G HITL reuse both directions | **Verified against the real MRTR gate** (no mock bypass) |
| H Studio e2e live branch actually ran live | **Verified** (1.9 s live-view spec pass is a live, not degraded, execution; see timing note §H) |
| H Frame-growth / takeover / release assertions | **Verified meaningful** (counter growth under stimulus, socket input_result, REST 200 after release) |
| H Honest-envelope UI text + poll state | **Verified present** |
| I Docs integrity (status vs git log, residuals (a)–(l), R12 disclosure, Batch 4 untouched, Batch 6 unstarted) | **Verified** (one line-reference drift, §I) |
| I tokio-tungstenite record | **Verified live on crates.io** (matches PHASE3 text) |
| J Absences (no CLI watch impl, no fake frames, search 503, extract untouched) | **Verified** |

## A. Run integrity and push arithmetic

gh-verified (conclusion @ head SHA): 52572980568 Rust
success@b91d304; 52571534984 Studio success@48524ec (jobs:
`ui build + serve smoke` success, `ui e2e (U11 scripted smoke)`
success); 52571544188 S3 spike failure@48524ec (single job,
failure — leg analysis in §B); 52570072622 Rust success@6a8c6ce;
52564779931 Rust success@26ae9f0; failure chain
52554975585@384939e **cancelled** (the hang run — cancelled, as
the log records, by its successor push), 52563062715@b7a4596,
52566247978@51f53d8, 52567246779@d76d5b9, 52569769470@1a2ba0d
all failure. Every id in the PHASE3.md run log that I sampled
matches. **Push arithmetic exact:** `cf1cff7..48524ec` = 21
commits (counted); the 20-push enumeration maps onto them with
named root causes, Item 3's 5-push overrun declared in the open.
Commit-per-item attributions (e6df780+d76d5b9 etc.) match
`git log` subjects.

## B. Screencast contract leg (run 52571544188, leg-by-leg from the job log)

The workflow overall failed; the log's per-leg exit line is
`MAIN_TEST_EXIT=101 ISOLATED_TEST_EXIT=101 R1_TEST_EXIT=101
R12_TEST_EXIT=101 SCREENCAST_TEST_EXIT=0` — the Batch 5 claim is
exactly this, and leg-by-leg inspection confirms it rather than
the summary:

- **main leg FAILED** on the by-design WebRTC UDP assert
  (`WebRTC produced direct UDP packets`, lib.rs:5385) after
  `SW_LEG_UNPROBED` — legacy red-by-design, unchanged.
- **isolated + R1 legs FAILED** (environment-incapable netns
  launch, as recorded since Batch 0).
- **R12 leg FAILED with `R12_VERDICT_FAIL`** — reproduced
  *identically*: `frames=52 fps=0.80 elapsed_s=65.1
  size_min_est=8452 size_max_est=38396 size_mean_est=28825
  ack_mean_ms=0 ack_max_ms=2 late_frames=8 slow_paused=true`
  (vs Batch 0: late_frames=9, elapsed 65.2 — same envelope,
  ≥60 bar still failed in-log). The dispatch therefore
  re-proves both the envelope and the honest partial-pass
  mapping; PHASE3.md's claim is accurate.
- **screencast contract leg PASSED**: `test
  tests::screencast_contract_chromium ... ok` in 1.90 s,
  `SCREENCAST_CONTRACT_OK: ids 1 -> 2 (restart 1), sizes 6338
  7231 12198`, `SCREENCAST_TEST_EXIT=0`. Decoded sizes are
  plausibly ~¾ of the R12 wire lengths for comparable content
  (6338/8452 ≈ 0.75 at the minimum), consistent with base64
  overhead — the `6a8c6ce` decode correction is real and the
  earlier first-frame failure mode (wire text failing JPEG
  magic) is exactly what it fixes.

**Withheld-ack proof in test code** (lib.rs:5924–5966): after
the first frame, three DOM mutations are driven under a withheld
ack with 300 ms sleeps between mutations, then one poll asserts
`None` — bounded, no hang (the poll itself is the awaited op; a
hang would fail the leg by timeout, and the leg completed in
1.9 s total). Acking resumes with a strictly greater frame id.
Stop is asserted twice-idempotent plus post-stop `None`, then a
restart cycle delivers a fresh JPEG-magic frame. JPEG SOI magic
and 1280×800 envelope bounds are asserted on the *decoded*
bytes. One honest limit: the withheld window is ~0.9 s of
mutations, not a timed 3 s pause — ample for the flow-control
property (latest-only bounded slot), shorter than R12's
slow-consumer leg, which the same dispatch re-ran separately.

## C. Trait/config tests

- **Defaults literal pin — verified.** `ScreencastConfig::
  default()` asserted field-by-field: quality 80, 1280×800,
  every_nth_frame 1 (lib.rs:4010–4016). No fps/adaptive knob
  exists on the type.
- **Unsupported defaults — verified.** `NoopBrowserRuntime`
  (FirefoxBiDi posture) gets typed `UnsupportedCapability(
  "screencast")` on start/next/ack and Ok on double-stop;
  unlaunched Chromium likewise (lib.rs:4052–4089). Both also
  arrive with base64 decoder vectors pinning SOI/padding/
  whitespace handling.
- **Capability construction — verified managed-only.** `screencast:
  true` appears at exactly two construction sites (managed
  proxy-pointed launch lib.rs:2315 and isolated launch :2194),
  each annotated with the evidence basis. The CDP-attach
  constructor (:1780–1803) claims navigate/input/screenshot
  only, explicitly `screencast: None` with the comment "Attached
  runtimes never claim screencast"; `unlaunched()` claims
  nothing (test-pinned). No test asserts attach-false directly,
  but the construction read is unambiguous and `..Capabilities::
  default()` leaves it false.

## D. Ticket tests

`ViewTicketRecord` (lib.rs:121–126) is `{session_id,
principal_id, expires_at, used}` — literally no field that can
hold a raw ticket; the unit pin asserts the Debug rendering
cannot contain a minted ticket string. Mint is 32-byte
`rand::fill` hex (64 chars, asserted), TTL pinned 60.

- **Bind/single-use:** wrong-session consume → generic
  `ViewTicketInvalid` *without burning* (correct-session consume
  then succeeds, returns the issuing principal), replay →
  invalid, presenting sha256(ticket) as the ticket fails
  (hash-only behaviourally). Audit rows queried from the store:
  issue + connect rows exist and a string search over every
  row's detail asserts neither ticket appears.
- **Expiry boundary:** injected-clock `consume_*_at` — refuse at
  exactly `T0+60` (`now >= expires_at`), accept at `T0+59`, both
  asserted; no real 60 s wait anywhere.
- **Revocation on close:** ticket minted, session closed,
  consume → invalid.
- **Issue gates pre-mint:** foreign principal → `NotFound`
  (no existence leak); screencast-incapable driver →
  `ConfigurationRequired` code asserted with the deny audit row
  (`screencast_unsupported` detail) — the mint happens only
  after all gates pass in `issue_view_ticket_at` (lib.rs:2414ff:
  scope → `load_owned` → terminal-state → credentialed-profile
  deny-by-default incl. unclassifiable → capability check →
  fail-closed audit → mint+insert). Credentialed profile →
  typed `ConfigurationRequired` with `credentialed_profile`
  deny detail asserted.
- **Audit-fail-closed on issue — code-verified, test-gap.**
  The allow audit uses `fail_closed=true` *before* mint+insert
  (lib.rs:2476–2501), so an append failure aborts issuance with
  `AuditUnavailable` and no ticket can exist. No test in
  live_view.rs arms a failing sink for the issue path (the
  failing-sink harness exists in gate_b.rs for evaluate). The
  mechanism is the same `audit_row(fail_closed)` primitive
  proven there, but the issue-specific fail-closed behaviour
  is untested — recorded as the smallest fix.

## E. Input-owner tests

- **Takeover/conflict:** no-lease human input → typed
  `InputNotOwner`, driver click counter 0; acquire returns
  human/<id> projection; agent act → `InputOwnerConflict` with
  code `conflict`, status 422, owner id named in the message,
  navigate counter frozen at 0; human click then reaches the
  driver (counter 1).
- **Actor marking + redaction:** ActionLog rows asserted by
  exact equality — human click/key rows carry
  `human/<principal_id>`; the key row's payload contains
  `<redacted>` and *not* the typed char `"x"`; subsequent agent
  navigate rows keep the plain principal id (additive scheme).
- **Race:** a blocking fake navigate (counter-then-block on a
  Notify) holds the gate; the test waits deterministically for
  the driver to be *inside* navigate (counter poll with 10 s
  deadline-as-failure, not a sleep-assert), then takeover and
  human input both deny `InputOwnerConflict` with click counter
  0; releasing the driver completes the batch ok, after which
  takeover+input proceed. No wall-clock arbitration — the only
  sleeps are the fake's 10 ms notify poll inside the driver.
- **Idle expiry:** `*_at` injected-clock APIs throughout —
  acquire at `t0`, human input at `t0+121` (> pinned 120)
  refuses not-owner with driver untouched, agent act open
  again, `session.hitl.release` audit row with `idle_timeout`
  detail asserted. The `893bfd5` real-clock fix is visible in
  the HITL test's use of `now_unix()` at acquire (live_view_hitl.rs:387)
  — in the live_view suite the clock is fully injected, so no
  flake surface; the HITL test's one real-clock lease is
  acquired-and-used within milliseconds, far inside 120 s.
- **Release paths:** explicit release restores agent act
  (asserted), socket-close release is in the server handler
  (read: `takeover_release` on socket end, server lib.rs:1229),
  session close drops the entry (service code). Foreign
  acquire/release both read `NotFound`.

## F. WS/server tests

Real ephemeral listener (`127.0.0.1:0`), real router, real
ticket issue over HTTP. Roundtrip test proves the full flow:
subprotocol connect → JSON frame header → binary JPEG (SOI
asserted) → ack → later frame id → REST takeover → agent act
422 `conflict` while held → socket click input → `input_result
ok` + driver counter 1 → socket release → REST act 200.
Rejections test: bogus ticket → close containing 4401 with the
session id absent from the reason; **long-lived bearer alone →
4401** (the handler never resolves a long-lived principal —
code-read confirms the ticket is the only socket authority);
replayed ticket → 4401; malformed control → typed
`invalid_request` reply then close containing 1008/Policy, no
panic. Malformed handling is fail-closed at parse
(`malformed()` → error reply + close, server lib.rs:998–1134),
with resize honestly refused `configuration_required` rather
than malformed-closed — matches the docs.

**Holder binding — verified at service layer, transport gap
noted.** `view_stream_ack_flow_control_and_holder_binding`
proves a non-holder's `next_view_frame` errors, the holder
flows ack-gated, and post-stop the former holder errors. No
test opens a *second socket* with a second principal's ticket
simultaneously; single-holder enforcement at the socket layer
rests on `start_view`'s principal binding (service code).
The WS tests use one socket throughout.

## G. HITL test

`elicitation_gate_reused_and_takeover_never_satisfies_it`
(live_view_hitl.rs:273–450) drives the **real** MRTR gate over a
real rmcp duplex: approve executes evaluate exactly once
(driver counter 1); deny → `elicitation_declined`, counter
still 1; incapable client → `elicitation_unavailable`, counter
still 1; takeover acquired, incapable still →
`elicitation_unavailable` (takeover ≠ elicitation, both
directions proven); approving client under takeover →
`conflict`, counter still 1 (approval does not override the
lease); after release, approve executes exactly once more
(counter 2). No mock bypass — the gate is the production
Phase 2 implementation and the driver counter is the execution
witness throughout. Non-vacuous in both directions.

## H. Studio e2e

Run 52571534984 log: `live-view.spec.ts` ✓ (1.9 s) and
`u11-smoke.spec.ts` ✓ (1.2 m) in the same ui-e2e job — U11
smoke still green, as claimed. The live-view spec's live branch
is not presence-only: it (1) races live-frame visibility
against the honest-degraded state, (2) under the live branch
drives DOM mutations through the session API (the acknowledged
R12 stimulus shape — screencast emits on change) and polls the
**frame counter** to >1, (3) clicks takeover, asserts owner
text, clicks the frame at a position, and asserts the
`input ok` result marker — which is set only from the server's
`input_result` message (App.tsx:1117–1118), i.e. a real socket
round-trip, not a local echo — then (4) releases and asserts
agent act 200 via API. Rendering is latest-only Blob URLs
(revoked on replace/unmount, App.tsx:1058–1063), ack per frame;
counter growth therefore proves frames actually arrived and
were acked, though pixel-content change is asserted by
counter+visibility rather than image diffing — adequate for a
flow leg whose pixel-level evidence is the Rust contract test.
Honest-envelope text is present verbatim in the screen
("R12 partial pass… Maximum fps was stimulus-bound and is
unmeasured; no adaptive…", App.tsx:1332–1334), and the
`configuration_required` → screenshot-poll state is a distinct
labelled path ("Screenshot poll (not live)", :1230–1231), never
fake frames. The 1.9 s duration vs U11's 1.2 m is consistent
with the live branch having been taken (degraded branch would
add the 45 s race timeout before resolving).

## I. Docs integrity

- **Per-item outcomes match git log** (e6df780/4d126ce/5e8a835/
  6a8c6ce Item 1; f87d061+fixes Item 2; 983a2e9+dda4263+fixes
  Item 3; 51f53d8+cc0f186+893bfd5 Item 4; d76d5b9+1a2ba0d+
  48524ec Item 5) — subjects and the failure-chain roots in the
  run log correspond to the commits named.
- **Residuals (a)–(l) all present** in PHASE3.md's Batch 5
  block, each verified against code where checkable:
  screenshot-poll authz is stated in code (`authorize(SESSION)`
  + attributed-bytes handler, server lib.rs:925–949) though
  the residual list words (j) for the Host-derived `ws_url`
  (lib.rs:825–839 — confirmed Host-header construction, a
  same-origin-assumption residual accurately labelled).
- **R12 disclosure intact:** entry claim boundary + residual
  (a) both state the ≥60 bar failed in-log and the partial-pass
  mapping; the decode correction (wire vs decoded sizes) is
  stated in Item 1 and residual (a). *Line-reference drift:* the
  brief cites "line 1751" — the disclosure now sits in the
  entry-boundary block (~1748 in current numbering) and
  residual (a); substance intact.
- **tokio-tungstenite record — re-verified live:** crates.io
  API returns tokio-tungstenite 0.29.0 MIT rust 1.63 and
  tungstenite 0.29.0 MIT OR Apache-2.0 rust 1.71, matching
  PHASE3.md's dependency record exactly.
- **Batch 4 QA fixes carried, not silently fixed:** residual
  (i) names all four (redirect wire test, transport egress
  denial, refusal boundary, settle-upward) as still-open; the
  `cf1cff7..HEAD` diff shows no nyx-llm/jobs/store changes
  that would contradict "untouched by this batch".
- **Batch 4 rows untouched:** diff deletions are only Batch 5's
  own `_Not started._` lines. **Batch 6** `_Not started._`;
  exit `_Not declared._`; no exit language.

## J. Absences

- **No CLI session watch implementation:** the `Watch` arm still
  exits via `config_required_exit` with the v1.1 note
  (main.rs:1501–1506); `ls`-style listing exists but no view
  streaming in CLI.
- **No fake frames:** screenshot-poll is labelled "not live"
  in status and result text; binary frames render only from
  socket JPEG payloads.
- **search still 503:** untouched handler + unchanged
  `mcp_surface.rs` (zero diff in range), green in the Rust run.
- **Extract untouched:** `git diff cf1cff7..HEAD --
  crates/nyx-extract` is empty, as claimed.

## QA position

**Batch 5 evidence is accurate enough to clear Batch 6 entry
(technical gate).** The screencast claim is earned exactly
where it is made — managed launches, decoded-JPEG contract leg
green concurrently with honest re-runs of the failing R12 bar —
and every surrounding mechanism (tickets, lease, WS, HITL
separation, Studio) is proven by tests that assert on counters,
store rows and socket behaviour rather than presence.

Smallest remaining fixes, none blocking:
1. Failing-sink test for ticket *issue* fail-closed (mechanism
   proven via evaluate; issue path is code-identical but
   unpinned).
2. Second-socket single-holder transport test.
3. Pixel-change assertion in the Studio spec (counter+visibility
   is adequate today; a canvas/image diff would harden it).
