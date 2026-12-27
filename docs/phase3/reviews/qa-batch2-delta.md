# QA delta verification — Phase 3 Batch 2 close-out (HEAD `a70c3f6`)

> Scope: run integrity, E1/E2 enforcement tests, vault contract
> tests, credential/profile legs incl. sentinel sweep and crash
> replay, new schema/sentinel-fill tests, docs integrity, crypto
> record, capability honesty. Method: tests read in full, handlers
> and capability construction traced, `gh run view` read-only
> (conclusions/SHAs/log-independent), crates.io API re-fetched
> live, git diffs for the R10 and push-count claims. No edits, no
> cargo, no commits.

## Verdicts by item

| Item | Verdict |
|---|---|
| A Run integrity (3 green runs + 4 lint-chain runs) | **Verified** |
| A Push-count claim (14 pushes; Items 3–5 group = 10, named root cause per push) | **Partially contradicted on arithmetic** — mechanism honest, counts off by a few under any counting convention; one run mischaracterised (§A) |
| B E1 ttl_and_caps real enforcement | **Verified** |
| B E2 denied-evaluate audit-fail test | **Verified** |
| C Vault tests (describe-only, tamper indistinguishability, locked, KDF upgrade, agent-manage, transplant) | **Verified** |
| D Sentinel sweep targets real persisted surfaces | **Verified** |
| D credential_fill_without_grant / locked typed | **Verified** |
| D crash_replay (kill → recovered driver gets no fill; exactly one journal row) | **Verified** (harness kill is a fake-driver flag, §D) |
| D Profile isolation + CDP hard deny audited | **Verified** |
| E fresh_schema_version_is_current (SQLite exact; PG current-max) | **Verified** |
| E sentinel_fill_recording_export_has_gap_and_no_value | **Verified** |
| F Docs integrity (per-item outcomes, crypto record, claim boundary, R10, E1/E2, residuals, batches unstarted) | **Verified** (crypto record re-verified live on crates.io) |
| G Capability honesty (`profiles` managed-only; IndexedDB never flipped) | **Verified** |

## A. Run integrity and push counts

gh confirms every spot-checked claim: 52072748002 Rust success
@`54ba36e`; 52073990124 Rust success @`a70c3f6`; 52073469620
Store contract success @`54ba36e`; lint-chain runs
52052520599@9298f21, 52064183253@3f2eb50, 52071153639@1cdeb70,
52072087537@0e210a1 all **failure** — matching the run log's
characterisation (each failed on the named lint/compile root
cause family; the two I can attribute from titles/statements —
fmt hunks, `doc_lazy_continuation`, deprecated `Array::from_slice`,
unused binding — are consistent with the fix commits that
followed them). The harvest commit `3f2eb50` cites run 52063709665
(gen clean-tree failure), consistent with the log's
"gen clean-tree only; artefact harvested" entry.

**Push-count arithmetic does not reconcile — honestly reported
mechanism, inaccurate totals.** PHASE3.md claims 14 pushes with
Items 3–5 group = pushes 4–13 (10 pushes). Counting from git:
`c1a3a8b..HEAD` contains **20 commits**, and the narrative's own
push list names more distinct pushes than its total (push 9
harvest, 10 lint roots, 11 vault clippy, 12 render clippy,
13 test clippy, 14 docs — plus pushes 5–8 fixes that are also
runs in the log). Under "one push per commit" the batch is 20
pushes, Items 3–5 (a129088…7cf223e plus the fix cascade to
54ba36e) ≈ 15. Under any convention the stated 14/10
undercounts. The *substance* of the claim is nonetheless honest
and verified in kind: the overrun is declared in the open with a
named root cause per push (compile frontier advancing crate by
crate under the no-local-build rule), the run log enumerates
every run id and its failure cause, and no compliant-count
fiction is asserted. This is a bookkeeping inaccuracy, not a
concealment — but the exit record should carry corrected numbers
(20 commits; Items 3–5 group ≈15 pushes) since PHASE3's own
discipline makes push counts reportable facts.

One run-log mischaracterisation, minor: `52071688977` @`c56ddc8`
is recorded "cancelled by successor push" in the log chain —
cannot verify cancellation reason from conclusion alone via the
calls made here; treat as plausible/unverified detail.

## B. E1/E2 tests

**`ttl_and_caps_enforced` (extended) — verified real enforcement.**
Beyond the retained recorded-fields asserts, it now proves:
first navigate succeeds (driver `navigated` counter == 1);
second navigate denied with exact status `budget_exceeded` and
counter still 1; extract (also page-consuming) denied the same
way with extract counter 0; non-consuming `List` still ok;
stored `pages_used == 1`; deny audit row queried from the store
(`session.act.navigate` + decision deny + detail contains
`budget_exceeded`); and an intra-batch case — `[navigate,
navigate]` in *one* act call under cap 1 yields ok then
`budget_exceeded` with the second driver's counter at 1. This is
exactly the extension my Batch 1 review requested. Error kind,
counters, audit row and stored usage are all asserted.

**`gate_b_audit_failure_on_denied_evaluate_surfaces_audit_unavailable`
— verified.** Same production `FlakyAudit` injection as the
Batch 1 allow-path test (wired into `SessionService::new`), now
arming the *deny* row: `act` returns exactly
`SessionError::AuditUnavailable`, driver counter stays 0 through
both the fail-closed refusal and the subsequent recovered typed
denial (`authz_scope_missing` asserted on retry), and
`denied_count() >= 1`. The denial persists when the sink
recovers — enforcement independent of the row, as claimed.

## C. Vault tests (`crates/nyx-vault/tests/vault.rs`)

All six tests are non-vacuous and assert values, not absence of
crash:

- **Describe-only:** describe JSON asserted free of the sentinel
  with fingerprint length 64; lease on bound origin returns the
  exact value + matching fingerprint + expiry; wrong origin →
  `OriginMismatch`, unknown ref → `NotFound` (typed variants);
  stored row asserted byte-free of the sentinel plaintext.
- **Tamper indistinguishability:** wrong passphrase, flipped
  ciphertext byte, and flipped wrapped-master-key hex digit all
  produce `SealedOpenFailed`, and the first two are asserted
  **pairwise equal in both `to_string()` and `.code()`** (:165–173)
  — same variant *and* message across all three tamper points,
  exactly the claim.
- **Locked:** `VaultError::Locked` on lease/set both
  uninitialised and after `lock()`, with `is_unlocked() == false`.
- **KDF upgrade on rotate:** header params asserted equal to the
  upgraded set; old passphrase → `SealedOpenFailed`; new
  passphrase leases the original sentinel record intact. Note
  (accurately disclosed in residuals): rotation re-wraps the same
  master key — records untouched — which the test's shape
  (lease still works post-rotate) is consistent with.
- **Agent principals cannot manage:** set/delete/rotate/
  create_profile each → `PermissionDenied` (the agent fixture
  even holds `credential:use`, so the denial is management-layer,
  not scope absence in disguise).
- **Transplant rejection:** profile A's sealed blob is planted
  verbatim into profile B's row via the store and
  `load_profile_state(B)` fails `SealedOpenFailed` — the profile
  id is genuinely in the AAD, exercised end-to-end, not merely
  asserted in prose. Sealed-at-rest byte check and ACL
  grant/deny flips also asserted.

Crypto record spot-check (live crates.io API, this review):
chacha20poly1305 0.11.0 — Apache-2.0 OR MIT, created
2026-06-28 ✓; argon2 0.6.0 — MIT OR Apache-2.0, rust-version
1.85 ✓; hkdf 0.13.0 — MIT OR Apache-2.0, 1.85, 2026-03-30 ✓;
zeroize 1.9.0 — Apache-2.0 OR MIT, 1.85, 2026-06-12 ✓. The
Item 1 record's versions, licences, rust-versions and dates all
reproduce; first attempt without a User-Agent was rate-limited
(403-class empty body), retry with UA succeeded 200 — the
backend's "fetched 27 December" sourcing is plausible and the
facts are correct regardless.

## D. Credential/profile legs + sentinel sweep

**Sweep targets are real persisted surfaces — verified.**
`assert_sentinel_absent` (vault_profile.rs:349–401) searches:
ActionLog rows as actually read back from the service
(payload/args_hash/result/action concatenated), persistent audit
rows from `list_audit` (action/target/detail), the recording
export YAML built from those rows, the describe JSON, and the
sealed DB row byte-wise. The Chromium contract leg adds the
real element-dump JSON (`session_contract.rs:822–825`,
SENTINEL-CRED-CONTRACT-5) and an in-memory evaluate readback that
the doc correctly bounds to the contract leg only. Substring
searches are appropriate here because the sentinel is a fixed
recognisable string; every surface named in PHASE3.md's sweep
paragraph is genuinely searched.

- **Without-grant:** second action in batch denied
  `authz_scope_missing`, driver fills asserted not to contain
  the sentinel (driver untouched for that action, :504–514).
- **Locked vault:** exact `configuration_required` status +
  driver fill counter untouched + audit row asserted (:543–550).
- **Origin mismatch:** exact `credential_origin_mismatch`,
  error message asserted sentinel-free, fills length frozen at 1.
- **Crash replay:** the "kill" is a fake-driver `dead` flag flip
  plus the supervisor `crash_session` hook (:764–768) — not a
  real process SIGKILL (the driver is in-process fake; the
  pinned-Chromium leg does not crash-replay). Within that
  honesty limit the asserts are exact: recovered driver is a
  *new* driver (len 2), its fills list is empty, replayed kinds
  contain navigate/click/assert, gaps contain
  fill_credential+evaluate, all replay results ok, and the
  journal holds **exactly one** fill_credential row (:797–803).
  PHASE3.md wording ("harness kill") matches the mechanism; no
  real-process-kill claim is made.
- **Profile isolation:** roundtrip asserts cookie/localStorage
  contents after remount (tok-123/cart), cross-principal mount
  launches nothing (driver count frozen at 2 across the denied
  attempts, :646–694), and the CDP hard deny is asserted via a
  real audit row whose detail contains
  `credentialed_profile_cdp_denied` (:696–703) — not merely the
  absence of a launch.

## E. Item 5 tests

- **`fresh_schema_version_is_current`** (contract.rs:690–737):
  SQLite branch asserts the exact ordered list `[1,2,3,4,5,6,7,8]`
  *and* each v8 table's presence in `sqlite_master`; Postgres
  branch asserts version 8 is present **and maximal**
  (`versions.contains(&8)` + `max() == Some(&8)`) — i.e. it
  asserts currency, not merely no-error init. It ran in the live
  leg (9 tests incl. this one and `sqlite_db_file_is_0600`).
- **`sentinel_fill_recording_export_has_gap_and_no_value`**
  (vault_profile.rs:809–865): literal fill with
  `SENTINEL-FILL-77` is executed (driver fills == [sentinel],
  proving materialisation happened), export YAML asserted free
  of the sentinel with the fill present as a gap, and raw
  ActionLog payload text asserted sentinel-free. Exactly the
  test my Batch 1 review requested.

## F. Docs integrity

- **Per-item outcomes match git log:** a129088 (vault+v8),
  259655d (profiles), f638b40 (leases/surfaces/replay),
  7cf223e (fresh-schema), 9298f21/bc68539 (E2/E1), 57d1077
  (Item 1 record) — all present with the claimed subjects;
  PHASE3.md's commit attributions check out.
- **Claim boundary verbatim:** "IndexedDB restore is
  unimplemented in Batch 2 — the profile record carries an
  `experimental_indexeddb` label (default false) only" —
  present and consistent with code (§G).
- **R10 untouched — verified by diff:** `git diff --name-only
  c1a3a8b..HEAD` contains no webhook paths
  (`nyx-jobs/src/webhooks.rs` untouched); the "R10 touch log:
  none" claim is accurate.
- **E1/E2 text present** in the Batch 2 entry-conditions block,
  matching the landed commits and tests.
- **Residuals match the backend list:** IndexedDB label-only,
  current-origin-only localStorage, mount-import navigations
  uncharged, full-journal replay (no checkpoint windowing),
  same-master re-wrap, env-only unlock — all six present in
  PHASE3.md's residuals paragraph, plus the carried G/H
  residuals. Nothing dropped silently.
- **Batches 3–6** still `_Not started._` (four occurrences);
  no exit language (exit remains "not declared" throughout).

## G. Capability honesty

- **`profiles: true` only on managed launches — verified.**
  Both construction sites that set it are the Chromium launch
  paths (`launch_inner` and the isolated-launch builder,
  nyx-render lib.rs:2060, :2173), each annotated "contract-
  proved in CI". The CDP-attach construction
  (`attach_cdp_endpoint`, :1649–1653 region) sets
  navigate + defaults — `profiles` stays false there; the
  `unlaunched()` defaults are all-false. The session layer
  additionally hard-denies credentialed-profile-over-CDP at
  create time with its own audit detail (lib.rs:1143ff in
  nyx-session: "credentialed_profile_cdp_denied") — session
  service and render capabilities agree.
- **`experimental_indexeddb` never flipped — verified.** Column
  defaults to 0 in both backends (lib.rs:1106 DEFAULT 0;
  pg.rs:417 DEFAULT 0); profile creation binds false unless a
  request explicitly sets it (serde-defaulted bool,
  nyx-server:740); no code path in the tree sets it true
  (grep for `experimental_indexeddb: true` / `= true` finds
  only the column-read comparison). The label is carried,
  never acted on.

## QA position

**Batch 2 evidence is accurate enough to clear Batch 3 entry
(technical gate).** The vault tests prove indistinguishability,
upgrade and AAD transplant rejection with exact assertions; the
sentinel sweep searches genuinely persisted surfaces; E1/E2
close the two Batch 1 findings with enforcement tests, not
renames; capability claims match construction sites; R10 is
verified untouched by diff. Security's separate delta remains
the other gate half, as PHASE3.md itself states.

Smallest remaining fixes:
1. Correct the push-count figures in PHASE3.md (20 commits in
   range; Items 3–5 group ≈15 pushes) — the honesty mechanism
   is right, the arithmetic is not.
2. (Optional) A real-process crash-replay leg in the pinned-
   Chromium contract suite, so "harness kill" need not carry
   the weight alone.
