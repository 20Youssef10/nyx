# QA review — Render Gate A spike, armed bench gate, CI diet, run-log accuracy

> Scope: HEAD `ee86098`. Claims A (Gate A real-Chromium spike, run
> 49281713186), B (armed NyxBench gate, run 49272921198), C (CI diet),
> D (PHASE1.md run-log accuracy). Method: code/workflow/doc read with
> file:line evidence, scorer/ledger logic re-read as written, CI runs
> inspected read-only via `gh run view` (conclusions, head shas, job
> lists, failed-log and full-log greps) and bench artefacts downloaded
> from run 49272921198. No code edits, no cargo, no commits.

## Verdict table

| Claim | Verdict |
|---|---|
| A1 Positive control: granted worker fetch registers hits > 0 | **Verified** |
| A2 Denied img/script/worker/WS zero-hit assertions count connections | **Verified** (residual attribution note, §A2) |
| A3 Deterministic settle, no fixed-sleep-as-proof | **Verified** |
| A4 Direct denied navigation refused; previous page survives | **Partially contradicted** — refusal asserted only *after* proxy death (dead-proxy gate, not policy); survival not asserted and code destroys the page on live-proxy denial (§A4) |
| A5 Proxy-death fail-closed (capability drop + navigation refusal) | **Verified** (minor abort-race flake risk) |
| A6 Cmdline evidence chain b6a93e7 → 7938393 recorded accurately | **Verified** in gh logs, byte-for-byte (§A6) |
| A7 Pinned Chrome + asserted SHA-256 in s3-spike.yml | **Verified** |
| A8 `navigate=true` scope (dynamic, library-only, Gate B deferred) | **Verified**; PHASE1 spike-table row stale (§D) |
| B1 Baselines all 1.0 with source-run provenance | **Verified** |
| B2 Gate rows/bands in run 49272921198 (overall/held-out/per-class/leakage) | **Verified** in downloaded artefacts + code |
| B3 Leakage monotonic (occurrence-counted) + unit vector | **Verified** |
| B4 Both-empty F1 exclusion fix + unit vector | **Verified** |
| B5 Ledger required-field validation **tests** | **Partially** — validation code verified; no unit test pins it; `captured_at` comment likely overclaims (§B5) |
| B6 `NYX_GIT_SHA` stamped in artefacts | **Verified** (full sha in both suites' results.json) |
| B7 Skeleton-alignment honesty (baselines notes + README) | **Verified** in baselines/PHASE1; README sentence stale (§B7) |
| C1 rust.yml diet: per-push lint+msrv+ubuntu+gen; platform schedule/dispatch only; msrv per-push | **Verified** |
| C2 security.yml path filter + weekly sweep + `checks: write` | **Verified** |
| C3 pip cache only where installs happen | **Verified** |
| C4 ee86098 SDK python cache removal correct | **Verified** |
| C5 No needed gate silently dropped | **Verified with declared trade-offs** (§C5) |
| D1 Run 49281713186 success (Gate A green) | **Verified** |
| D2 Run 49272921198 success, baseline gate armed+passing | **Verified** |
| D3 Run 49282765019 (HEAD push) success, platform skipped | **Verified** |
| D4 Run 49268488355 cited as "green" diet verification | **Contradicted** — conclusion `failure`, lint job failed (§D4) |
| D5 Inventory run chain (49279648693/49280717730/49281207742 fail, 49262816387 success) | **Verified** |

---

## A. Render Gate A spike

Code: `crates/nyx-render/src/lib.rs` (proxy §90–509, adapter
511–768, integration test 1024–1327); workflow
`.github/workflows/s3-spike.yml`. The test is
`#[ignore = "requires a Chromium binary…"]` (lib.rs:1129–1153),
run by the workflow with `--ignored --nocapture` (s3-spike.yml:52)
against pinned Chrome-for-Testing 159.0.8154.59 with the zip SHA-256
asserted (`sha256sum -c -`, s3-spike.yml:28–29,39; green-run log:
`chrome-linux64.zip: OK`, `test result: ok. 1 passed … 0.90s`).

**A1 Positive control — verified.** A first launch grants both hosts
(lib.rs:1172–1177); the page's same-origin worker fetches the
formerly-denied host and must report `"ok"` (1211–1216) *and* the
denied-host counting server must register hits > 0 (1217–1220).
`"ok"` requires an HTTP 200 from the evil server's `/data`, so the
counter's attribution is anchored by a real granted fetch, not just
any hit. The non-ignored proxy unit test adds a second per-push
positive control (`proxy_allows_granted_connect_and_absolute_get`,
hits ≥ 2, lib.rs:1013–1016).

**A2 Zero-hit counting — verified, with one residual.** The evil
server increments its counter in the `accept()` loop
(lib.rs:1052–1058), i.e. it counts **connections accepted**, never
content — the honest observable the plan demanded. The enforced
launch asserts `evil_hits == hits_before` (1283–1288) *after*
deterministic settle. Residual: the captured audit trail is only
printed on failure — the test never asserts that Deny decisions for
the evil host were actually recorded. For worker/WS this is covered
indirectly (settled states `fetch-error`/error require attempts;
WS outcome itself is discarded as `_ws_outcome`, lib.rs:1292), but
for parser-dispatched **img/script** there is no JS-visible state:
zero hits relies on the timing argument that those fetches dispatch
at parse time, before the inline script's worker round-trip can
settle. Practically sound (script-src is parser-blocking; img
dispatch precedes inline execution), formally not pinned. Smallest
fix: assert ≥2 Deny decisions naming the evil host:port in
`denied_decisions` before the hits assertion.

**A3 Settle — verified.** `poll_until` (1125–1142) polls JS state
every 50 ms to a 10 s deadline; both probes must leave `"pending"`
(1263–1280). The sleep is a poll interval, not a completion proof —
no fixed-duration sleep is asserted on anywhere in the test.

**A4 Direct denied navigation — partially contradicted.** Sequence
in the test as written: proxy task is aborted first (1306–1308),
capability-drop and fail-closed asserted (1309–1317), and *only
then* `navigate(&evil_base)` (1321–1326). At that point
`navigate()` refuses at the `proxy_alive()` gate (`lib.rs:742–746`)
before any page is created — so the refusal proves dead-proxy
fail-closed (duplicating A5), **not** proxy policy denial, and the
zero-hit assertion is true by construction. Worse, "previous page
survives" is not asserted anywhere in the current test, and by code
inspection it would *fail* for a live-proxy denial:
`navigate()` closes the current page before `goto`
(lib.rs:750–756) and on goto error leaves `self.page = None`
(762–765). The inventory's Gate A paragraph
(`spike-s3-inventory.md:236–238`, "direct denied navigation
refused") is accurate about the error but not about the mechanism
at that point in the sequence; the "previous page survives" wording
belongs to the older Fetch-interception run (49262816387,
inventory:128–130, conclusion verified success) and must not be
carried into Gate A claims. Fix: move the direct-denied assertion
before the proxy abort, assert a Deny audit decision + zero hits,
and either fix `navigate` to preserve the page on goto failure or
assert/document the loss honestly.

**A5 Proxy death — verified.** `capabilities()` is dynamic
(lib.rs:713–720: `navigate && proxy_alive()`); aborting the task
drops the claim (1309–1312) and `navigate` returns
`NavigationFailed` (1313–1317). Minor flake risk: `abort()` is
asynchronous and `proxy_alive()` checks `is_finished()`
(lib.rs:553–557) — the immediate assert could race task teardown
on a loaded runner (false *failure*, never false pass). Polling
`is_finished` for a bounded interval would remove it.

**A6 Cmdline chain — verified in gh logs.** Run 49281207742
(sha `b6a93e7`, conclusion failure) log contains
`----proxy-server=http://10.1.0.222:35753`,
`----disable-features=DnsOverHttps,…`,
`----proxy-bypass-list=<-loopback>`, `----user-data-dir=…` —
chromiumoxide's prepended `--` making every switch inert, exactly
as `spike-s3-inventory.md:222–227` and the code comment
(lib.rs:649–652) record. Fix commit `7938393` passes bare
`name=value` bodies (lib.rs:653–664). Run 49281713186 (sha
`7938393`, success) log shows the correct wire form:
`--proxy-server=http://10.1.0.97:44483` (the exact IP:port the
inventory quotes), `--proxy-bypass-list=<-loopback>`,
`--disable-features=DnsOverHttps,AsyncDns,BuiltInDnsClient`,
`--disable-dns-over-https`. The intermediate runs also check out:
49279648693 (sha `5801b5d`, failure — loopback-bypass evidence,
inventory:202–204) and 49280717730 (sha `951a759`, failure — zero
decisions after the non-loopback bind). Cosmetic: the s3 job is
still named "… + Fetch interception" (s3-spike.yml:18) although
Fetch interception was removed; and inventory:111–112 ("workflow
prints the sha256") is superseded by :230–232 ("asserted").

**A8 Scope honesty — verified.** `navigate: true` is claimed only
while the proxy lives (launch_inner lib.rs:679–685, capabilities
713–720); all other capabilities stay `false` (asserted for
screenshot at 1198). No binary surface launches the runtime —
`grep` finds `launch_with_policy*` callers only in tests; CLI
scrape remains the HTTP slice with honest `render_reason`
(`nyx-cli/src/lib.rs:114`). Gate B deferral is accurately recorded
(inventory:240–246). One residual: `local_proxy_host()` silently
falls back to `127.0.0.1` (lib.rs:455–458) if the UDP probe fails —
the exact loopback-bypass degradation the design exists to avoid —
with no audit warning on that path.

## B. Armed bench gate

**B1 Baselines — verified.** `bench/corpora/baselines.json`:
overall/per-class (5 classes)/held-out all `1.0`, `source_run:
49272082702`, `source_git_sha: 9cc65a15…`. gh confirms run
49272082702 = NyxBench success at sha `9cc65a15b` (the lock commit,
which is *after* the scorer fixes `6c051c1` and stamp `cc41e7a`),
so the baseline was produced by the fixed scorer in report-only
mode and committed in `75b4b2d`. Provenance chain is sound.
Caveat worth stating at exit: an all-1.0 baseline on a
skeleton-identical corpus means the first real regression signal
will be any drop at all — see B2 bands.

**B2 Gate semantics — verified in artefacts.** Downloaded
`results.json` from run 49272921198 (both jobs success, sha
`75b4b2db1`): `git_sha` stamped full-length in *both* suites
(B6 ✓); fidelity gates = `regression` blocking/pass,
`regression-held-out` blocking/pass, five `regression-class:*`
rows tier=`warning` verdict=`pass` (observed 1.0000),
`boilerplate-leakage` warning/pass ("0 pages leaked, max 0.0000");
aggregates overall/per-class/held-out/tuning all 1.0, 14 scored,
pct≥0.90 = 1.0; taxonomy `{ok: 14, render_required: 2}`;
smoke gate blocking/pass 14/14. Code matches:
`band_gate` (suites.rs:287–339) — overall/held-out warn on *any*
drop, block > 0.05 (warn_drop=0.0, block_drop=0.05, :370–385);
per-class warn on any drop, block > 0.10 (:388–395). Note the
per-class *pass* rows carry tier `warning` (blocking_tier=false)
even when passing — cosmetically odd, exit-code behaviour correct
(`blocked` only set in the fail branch). Edge: if a baseline class
disappears from the current corpus, its row warns but does not
block (suites.rs:301–312) — a class-removal regression would pass
silently; worth a fail row when `now` is `None` for a baselined
class.

**B3 Leakage — verified.** Occurrence-counted via
`match_indices` (score.rs:232–235); unit vector
`leakage_is_monotonic_under_repetition` (score.rs:287–305)
asserts strict increase ×1→×3 — the exact regression from the
prior QA review (0.071→0.024 under presence-counting) is now
pinned. Gate row: warning-tier, never blocking
(suites.rs:220–232), aggregates published (:249–250).

**B4 Both-empty F1 — verified.** `multiset_f1` returns `None`
(excluded + renormalised) when both sides are empty for
heading/link/table (score.rs:167–172, 218–227); vector
`empty_produced_scores_zero_not_midrange` (307–320) asserts
components are `None` and composite exactly 0.0. (Empty-vs-empty
still composites 1.0 via token-edit alone — the right convention
for two empty documents; no scored golden is empty.)

**B5 Ledger validation — partially.** Code is right:
`LedgerEntry` now carries all §2.4 fields (manifest.rs:68–92),
six string fields are non-blank-checked in `validate`
(:135–151), and missing keys fail deserialisation for string
fields. But there is **no unit test** for any of it — the manifest
test module contains only `sha256_hex_known_vector`
(manifest.rs:254–264), so the claim "validation tests" is not met
as written. Additionally the doc comment (`manifest.rs:63–66`)
asserts `captured_at` key presence is enforced by serde; for
`Option<Value>` serde applies its implicit-None default for
missing keys, so that specific claim is likely false and is
untested either way. Fix: two small tests (missing-`licence` JSON
→ load error; blank-`licence` → validate error) and either
enforce `captured_at` presence explicitly or correct the comment.

**B7 Honesty labelling — verified, one stale sentence.**
`baselines.json:15` notes: "1.0 means extractor+golden alignment
on this slice — not external validity", with the bands restated
accurately. PHASE1.md:110–112 repeats it. `bench/README.md:26–27`
still says "`baselines.json` starts report-only (null) until the
first nightly's means are committed" — stale since `75b4b2d`;
the README's own "Not yet delivered" block (:39–46) is otherwise
accurate and current.

## C. CI diet

**C1 rust.yml — verified.** Per-push/PR jobs are lint (fmt +
clippy `-D warnings` + check-deps + DCO, :29–61), **msrv with no
event gate (:63–82 — still per-push ✓)**, ubuntu test (:84–106),
gen (:131–174). `test-platform` (macOS/Windows matrix,
`fail-fast: false`) is gated `if: schedule || workflow_dispatch`
(:110–117) on a Monday 05:17 cron (:14–16). Run 49282765019 (HEAD
`ee86098`, push) confirms live behaviour: lint/msrv/test/gen
success, test-platform **skipped**.

**C2 security.yml — verified.** Path filter `Cargo.lock` +
workflow file on push/PR (:10–19), weekly Monday 05:23 sweep
(:20–22), dispatch retained, `checks: write` retained under
permissions (:24–27) for audit-check annotations. Sound: any
dependency change necessarily touches the lockfile; a hand-edited
`Cargo.toml` without a lock change fails the `--locked` test job.

**C3/C4 pip caches — verified.** The only `cache: pip` in any
workflow is rust.yml's gen job (:146–147), which does
`pip install datamodel-code-generator==0.111.0` (:151). The SDK
python job installs nothing (PYTHONPATH unittests, sdks.yml:28–31)
and `ee86098` correctly removes its cache with the reason
documented; run 49281668675 (SDKs, sha `7938393`, failure) is
consistent with the cited post-step failure. Bench smoke
setup-python has no cache and installs nothing ✓; no npm cache
anywhere (no lockfile — documented sdks.yml:38–39, rust.yml:137–138).

**C5 Silently dropped gates?** None silently. Two declared
trade-offs: (i) macOS/Windows compile+test evidence is now weekly
on `main` HEAD rather than per-push — a platform-only breakage can
sit unblocked for up to a week (the weekly job's redness blocks
nothing). Phase 1 exit criterion 4 needs explicit dispatch/schedule
evidence at exit anyway (cells: macOS/Windows x86_64 exist in the
matrix; arm64-Linux and WSL2 cells remain absent — a pre-existing
criterion-4 gap, not diet-caused). (ii) cargo-audit no longer runs
on doc/code pushes — weekly sweep bounds advisory detection lag to
7 days. msrv, DCO, dep-direction, gen-clean and all unit/golden
tests remain per-push on ubuntu. Cosmetic stale comment:
security.yml:36–38 still speaks of the lockfile as not yet
committed (it landed in `9cc65a1`); the `hashFiles` guard is
harmless.

## D. Run-log accuracy (spot-checks via gh)

- **49281713186** (cited spike-s3-inventory.md:229, PHASE1.md:121):
  S3 spike, `success`, head sha `7938393` (the bare-switch fix),
  dispatch ✓. Log shows `chrome-linux64.zip: OK` and the test
  passing. Claim accurate.
- **49272921198** (PHASE1.md:109): NyxBench, `success`, sha
  `75b4b2d` (baselines commit); artefacts confirm armed gates
  passing at 1.0 with sha stamps (§B2). Claim accurate.
- **49282765019** (not cited in PHASE1; HEAD push): Rust,
  `success`, sha `ee86098`; lint/msrv/ubuntu/gen green,
  test-platform skipped. Diet behaviour at HEAD confirmed.
- **49268488355** (PHASE1.md:104–106, "diet run … green"):
  **contradicted.** Conclusion is `failure` (sha `9dd618d`):
  the lint job failed clippy with `error: unused import:
  load_manifest` (bench harness, fixed in `6c051c1`) plus an
  unused `workspace.package.description` warning under
  `-D warnings`. The diet *structure* claims in that sentence are
  true (test-platform skipped ✓, other jobs green), and the diet
  was genuinely verified green by 49272003852 (sha `9cc65a1`,
  success, platform skipped) and again at HEAD — but the cited
  run itself was red. The bullet also retains the now-superseded
  "still quota-blocked at commit time…" present-tense lines
  (:101–103) immediately before the "Verified same day" update;
  both should be reconciled in one editing pass.
- PHASE1.md:17 (S3 spike status row: "capability-off pending the
  filtering proxy… Inventory execution … still pending") is stale
  after Gate A: proxy landed, navigate probed green, remainder of
  inventory still unprobed. The Batch 2 run-log entry (:113–125)
  is accurate; the table row is not.
- Inventory run chain (§A6): 49279648693/49280717730/49281207742
  all `failure` at the cited shas; 49262816387 `success` at
  `e3d738b`. All accurate.

## Smallest fixes (ordered)

1. **PHASE1.md accuracy (docs only):** correct the 49268488355
   sentence (lint-red on the unused import, fixed `6c051c1`;
   diet verified green at 49272003852 / 49282765019), collapse
   the superseded quota-blocked lines, and update the S3 status
   row (:17) to the Gate A reality.
2. **Gate A test sequencing (test only):** move
   direct-denied-navigation before the proxy abort; assert a Deny
   audit decision for the evil host + zero-hit delta; assert the
   WS outcome is `error`; decide page-survival semantics
   (preserve-on-failure in `navigate`, or assert the loss) and
   align inventory:236–238 wording with whichever is implemented.
   Add the img/script Deny-count assertion (§A2 residual).
3. **Ledger tests:** missing-key and blank-field unit tests in
   `manifest.rs`; fix or enforce the `captured_at` presence claim.
4. **README:** replace the stale baselines sentence (README:26–27)
   with the armed-at-1.0 reality pointing at baselines.json notes.
5. **Cosmetics/robustness:** rename the s3 job ("Fetch
   interception" → "filtering proxy"); poll `is_finished` after
   abort instead of asserting immediately; audit-warn the
   `local_proxy_host` loopback fallback; update security.yml's
   stale lockfile comment; consider blocking (not warning) when a
   baselined class vanishes from the current corpus.

**Overall:** Gate A is genuinely proven at the level claimed —
positive control, connection-counted zero hits, deterministic
settle, fail-closed proxy death, and a fully log-verified
cmdline debugging chain — with the single sequencing flaw in the
direct-navigation assertion costing it a clean "verified" on that
sub-claim. The bench gate is armed honestly (all-1.0 skeleton
baselines, correctly labelled, artefacts stamped and passing),
with the ledger-test gap the only unmet sub-claim. The CI diet
does exactly what is claimed at HEAD; the one contradicted item
is a run-log sentence about a superseded red run, not the diet
itself. No Phase 1 exit criterion is affected yet — all three
need the corrections above recorded before exit evidence is
assembled.
