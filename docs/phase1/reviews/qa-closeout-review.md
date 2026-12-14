# QA closeout review — Gate A residuals, bench dispositions, docs and CI diet at HEAD

> Scope: HEAD `7469051`, verifying the residual items from
> `qa-gatea-bench-review.md` plus the consolidated backend batch
> (`2133e2a` Gate A residuals, `15458b9` loopback bind, `6c051c1`/
> bench dispositions already reviewed, `99580da` doc corrections,
> `4a81126` ledger tests, `ca3acb9` CI cosmetics, `5aa63a8` spike
> strengthening, `ba8c6dd` rebinding test, `7469051` dispositions).
> Method: code read as written (the ignored Chromium test cannot run
> here — its *assertion design* is judged), `gh run view` read-only
> for runs 49292002887 / 49272004061 / 49289075900 including log
> greps, Python port of the current scorer key paths. No edits, no
> cargo, no commits.

## Verdict table

| Item | Verdict |
|---|---|
| A Direct-denied-navigation reorder (before proxy abort, policy-cause label) | **Verified** |
| A Page-survival semantics (pre-check before page close) implemented + asserted | **Verified** (scoped to policy-denied main URL, as documented) |
| A Deny audit-count assertions; img/script attribution | **Verified with looseness noted** (aggregate ≥2 threshold, §A) |
| A Positive control strengthened (WS leg counted, ≥4 hits, Allow recorded) | **Verified** (aggregate ≥4, per-leg isolation limited, §A) |
| A Redirect-to-private-during-load leg | **Verified** (hits-delta is the load-bearing assert) |
| A Proxy-death segment correctly labelled + abort-race poll | **Verified** |
| B Ledger tests: missing licence key, blank fields, captured_at null/missing; comment corrected | **Verified** |
| C PHASE1.md diet citation corrected (49268488355 lint-red, 49272003852 green) | **Verified** |
| C Stale S3 status row updated | **Verified** |
| C bench/README baselines sentence updated | **Verified** |
| D Leakage monotonic + gate row; both-empty Option-F1 zero-score; regression bands incl. held-out; health-wait fail-fast; P2 declarations | **Verified** (bench code unchanged since prior review except ledger tests; numbers re-ported) |
| E Run 49292002887 exercised the strengthened assertions; workflow/test at run sha vs HEAD | **Verified** (test body identical HEAD↔run sha; post-run change is one unrelated +24-line pure-policy test) |
| F CI diet final state; security filter evidenced by 49272004061 / 49289075900 | **Verified** |

**Sign-offs: (i) bench slice as honest partial nightly — YES.
(ii) spike evidence as documented — YES**, with the residual
loosenesses in §A recorded. Neither sign-off extends to Phase 1
exit criteria 1–3, which remain open exactly as the docs state.

---

## A. Spike test strengthening (`crates/nyx-render/src/lib.rs`)

**Direct-denied navigation reorder — verified.** The assertion now
sits at lib.rs:1481–1500, *before* the proxy abort at :1546–1548 and
after the enforced-page settle. It asserts the refusal cause string
`"blocked by render policy"` (`:1488`), which only the pre-check
produces (navigate pre-check, :853–858) — attribution to policy
denial is now mechanically distinguishable from dead-proxy refusal,
closing the §A4 defect from the previous review. The proxy-death
segment is explicitly relabelled as such in-test (`:1541–1545`:
"hits staying flat here is tautological") and asserts the distinct
`"render proxy unavailable"` cause (:1563–1565), with the
capability drop now **polled** for up to 5 s (:1549–1560) instead of
asserted immediately after `abort()` — the abort-race flake noted
in the prior review is designed out.

**Page survival — verified as designed.** `navigate()` gained a
main-URL policy pre-check *before* `self.page.take()` (lib.rs:
827–859): resolve-once → `proxy_policy_decision` → on Deny, audit +
refuse with the page untouched. The test asserts survival via
`page_content()` still containing `NyxS3Fixture` (:1491–1495) and
zero new evil hits (:1496–1500). The design comment is honest about
scope (:829–831): the proxy re-classifies on the wire regardless;
the pre-check decides survival and refusal cause. Two limits,
both consistent with the documentation: survival holds only for
policy-denied *main URLs* — a goto failure after the pre-check
(e.g. the redirect leg) still replaces the page (:863–878), and the
test correctly does not claim survival there; and the pre-check's
independent resolve could in principle disagree with the proxy's
wire resolve for rebinding hostnames (IP-literal fixtures are
unaffected; enforcement remains at the proxy either way).

**Audit-count attribution — verified with looseness.** Enforced leg
now asserts ≥2 recorded Deny decisions whose reason names
`127.0.0.2` (:1505–1515). The classifier's reason format
(`"{host} resolves to non-public address {bad} (no net:private
grant…)"`, nyx-fetch lib.rs:367) does contain the host string, so
the filter works as written. Looseness to record: ≥2 is an
aggregate threshold — worker-fetch deny + direct-navigation
pre-check deny alone could satisfy it without img/script denies
being recorded, and Deny reasons carry no path, so per-vector
attribution is still partly the (now much stronger) timing
argument: parser-dispatched img/script attempts precede the inline
script whose worker/WS settle gates the hits assertion. This is a
residual weakness in *attribution granularity*, not in the
zero-hit evidence itself.

**Positive control — verified with the same caveat.** Both probes
must settle (`:1365–1380`, previously worker-only), hits ≥ 4
asserted naming img/script/worker/ws (:1389–1393), ≥1 Allow audit
decision asserted (:1394–1401), and the WS leg is now grantable
via the https CONNECT grant (:1330–1333, landed in `5aa63a8`).
Aggregate-threshold caveat as above: ≥4 hits does not isolate the
WS leg per se, though WS settle + `ws://` construction semantics
(a handshake *error* requires an attempted connection) cover it
in practice. In the enforced leg the WS outcome is still discarded
(`_ws_outcome`, :1469) — the zero-hit delta remains the
load-bearing WS evidence, which is sufficient given the control.

**Redirect leg — verified.** Granted page 302s to the denied
origin (`/redir-evil`, lib.rs:1240–1247); the test accepts either
a `NavigationFailed` or an Ok page *without* evil content, and in
both branches asserts zero new evil hits (:1520–1539). The Ok
branch alone would be weak (an error page contains no evil
content), but the hits assertion is branch-independent and is the
actual proof.

Also landed and checked: mandatory-audit launch API (no unaudited
constructors; `discarding_audit()` explicit, lib.rs:639–657),
loopback-only proxy bind (G-01, :540, asserted in
`proxy_denies_connect_without_connecting` :1066–1072 — this also
retires the earlier LAN-bind fallback concern), WebRTC/QUIC
launch switches (:719–726, presence cmdline-verified, effect
honestly unclaimed), and a successive-answer rebinding pure-policy
test (ba8c6dd, lib.rs:924–942).

## B. Ledger validation tests (`bench/harness/src/manifest.rs`)

**Verified.** Three new tests (:290–355): `captured_at` null *and*
missing both parse; a JSON entry with no `licence` key fails
deserialisation; blank licence/permission_basis/takedown fail
`validate` (via the uniform non-blank loop :135–151, which covers
all six string fields). The doc comment is now corrected
(:63–68, :83–88): it states plainly that serde's implicit-Option
default makes missing `captured_at` parse as `None` like explicit
null, tolerated deliberately for authored artefacts — exactly the
semantics my prior review flagged as likely-misdescribed, now
pinned by test rather than asserted in prose. As written the
blank-field test is sound (sha256 `None` ⇒ no file reads; empty
manifest ⇒ page loop vacuous; `unwrap_err` on the collected
errors).

## C. Doc corrections (`99580da`)

**Verified accurate.** PHASE1.md now states run 49268488355 "was
lint-red (unused harness import, fixed in `6c051c1`) with the diet
structure itself behaving (platform skipped)" and cites
49272003852 (`--locked`, platform skipped) as the green
verification — matching the gh conclusions and the failed-log
error I pulled in the prior review. The superseded
"quota-blocked at commit time" present-tense lines are reworded
into past tense within the same bullet. The S3 status row now
reads Gate-A-landed with remaining rows/Gate B unprobed — accurate
against the code and the inventory. `bench/README.md` baselines
sentence now states populated-from-49272082702, armed-and-passing
49272921198, with the caveat pointed at baselines.json notes —
accurate. The spike inventory's M-J paragraph additionally
*self-corrects* the earlier LAN-bind evidence (noting run
49279648693 predated the bare-switch fix, so its mangled
`----proxy-bypass-list` never tested the bypass removal) — that
correction is consistent with the cmdline evidence verified
previously.

## D. Bench P1 dispositions (spot-check at HEAD)

Bench scorer/suites/workflow files are byte-identical to the state
reviewed in `qa-gatea-bench-review.md` (`git diff ee86098 HEAD`
over those paths is empty; this batch touched only
`manifest.rs` in the harness). Re-confirmed by reading + Python
port of the current key paths:

- **Leakage monotonic:** occurrence-counted (`match_indices`,
  score.rs:232–235); port: ×1 = 0.0714, ×3 = 0.1667 — strictly
  increasing ✓. Warning-tier gate row present (suites.rs:220–232),
  aggregates published.
- **Both-empty F1:** `None`-exclusion renormalisation
  (score.rs:167–172, 218–227); port: empty produced vs
  heading-less golden composites 0.0 via token-edit alone ✓.
- **Regression bands incl. held-out:** overall/held-out blocking
  (warn ≤0.05 drop, block beyond), per-class block >0.10
  (suites.rs:367–398); held-out baseline is actually compared
  (`Baselines.held_out_mean`, suites.rs:35, 374–385) — exercised
  green in run 49272921198 artefacts (prior review).
- **Health-wait fail-fast:** bench.yml 30 s budgets with
  `::error::` + stderr dump + `exit 1` on missing port/health
  (unchanged since cc41e7a) ✓.
- **P2 declarations:** README "Not yet delivered" block
  (server-ceiling, 100k generator, throughput/crawl/soak/
  competitor absent) stands and is accurate at HEAD ✓.

## E. Spike run 49292002887 vs HEAD

gh: workflow "S3 spike (Chromium inventory)", **completed/success**,
head sha `5aa63a8f…`, dispatch, job
"s3 (real Chromium + filtering proxy)" success. Log confirms:
`chrome-linux64.zip: OK`, `launch_and_navigate_real_chromium …
ok`, and the cmdline shows `--proxy-server=http://127.0.0.1:37005`
(loopback bind, matching inventory:260–261 verbatim) with the
WebRTC switch present (1 occurrence in the main-process cmdline).

**The run exercised exactly the strengthened test at HEAD:**
`git diff 5aa63a8 HEAD -- crates/nyx-render/src/lib.rs` is a
single +24-line hunk adding the successive-answer rebinding
*pure-policy unit test* (ba8c6dd, lib.rs:~920) — the ignored
spike test body (lib.rs:1305–1566) is unchanged between the run
sha and HEAD, and the only other post-run commit touching code
paths is docs (`7469051`). The style commit `098aca1` predates
the run sha. The workflow file at the run sha already had the
renamed job (`ca3acb9` is an ancestor) and the asserted SHA-256;
no workflow changes post-date the run. Every strengthened
assertion now in the test — WS-inclusive positive control
(≥4 hits), redirect-to-private leg, direct-denial-before-abort
with page survival, correctly-labelled proxy-death segment — was
therefore inside the passing run, and the inventory's M-D summary
(inventory:289–298) describes them without overclaiming
(≥2 Deny phrased as ≥2; UDP effectiveness explicitly unproven).

## F. CI diet final state

HEAD workflows match the claims verified previously (rust.yml
unchanged in this batch; security.yml only comment refresh in
`ca3acb9`): per-push lint + msrv (ungated, rust.yml:63–82) +
ubuntu test + gen; `test-platform` gated
`schedule || workflow_dispatch` (rust.yml:112); security
path-filter unchanged (Cargo.lock + workflow). Run evidence for
the filter behaving both ways it should:

- **49272004061** — Security workflow, push at `9cc65a1` (whose
  sole change is committing `Cargo.lock`): triggered, cargo-audit
  job **success**. The filter admits lockfile changes ✓.
- **49289075900** — Security workflow, push at `ca3acb9` (touches
  `security.yml` itself): triggered, cargo-audit **success** ✓.
  The filter admits workflow changes ✓.

(The second "Security audit" check listed by gh on the latter run
is audit-check's reported check-run, not a workflow job.)

## Sign-off statement

**(i) Bench slice — QA signs off** as an honest partial nightly:
armed regression gates over an all-1.0 skeleton corpus, accurately
labelled alignment-not-validity in baselines/README/PHASE1,
declared absences (throughput/100k/soak/competitor/ceiling/
generator), and the ledger-validation gap from the prior review
now closed with pinning tests. This says nothing about Phase 1
exit criteria 1–3, which remain open by design.

**(ii) Spike evidence — QA signs off** as documented: Gate A
claims in the inventory are now scoped to what run 49292002887
actually proved (positive control incl. WS leg, connection-counted
zero hits with recorded denials, redirect denial, policy-labelled
direct denial with page survival, fail-closed proxy death),
residuals (UDP effectiveness, SW/popups/OOPIF/prerender, sandbox-
on cell, Gate B M-E…M-I) are enumerated rather than papered over,
and the doc corrections in §C are accurate. The recorded
loosenesses (aggregate ≥2 Deny threshold, discarded WS outcome in
the enforced leg, ≥4-hit aggregate positive control) are
attribution-granularity limits on secondary evidence; the primary
zero-connection evidence is sound. Gate B remains the barrier
before any Phase 1 exit claim for the render path.
