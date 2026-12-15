# QA final verification — Phase 1 exit package (HEAD `748ef07`)

> Scope: Batch D spike legs, S4 settle, S5 memory/NFR-5, WSL2 run,
> PHASE1.md exit-evidence table, bench-suite integrity after the
> C1/C2-fix batch. Method: code read as written (ignored Chromium
> test cannot run here — assertion *design* judged), `gh run view`
> read-only (conclusions, job lists, log greps), evidence artefacts
> downloaded from runs 49360512047 / 49389886051 / 49426443059 and
> their `results.json` recomputed against the docs, Python port of
> scorer/slope arithmetic. No edits, no cargo, no commits.

## Per-criterion QA recommendation

| # | Criterion | Recommendation | Basis |
|---|---|---|---|
| 1 | Fidelity ≥ Crawl4AI-OSS, same corpus, pinned, methodology published | **Met** | Artefact-verified 0.7614 vs 0.6353, held-out and per-class gates blocking/pass (§E1). Scope caveat: the 14-page skeleton corpus defined for the Phase 1 interim bar. |
| 2 | ≥40 pps HTTP sustained + leak-free 1 h | **Met with documented residual** | Attempt 1 honestly recorded failing (33.51); remediation rerun median-of-3 **86.28 pps** artefact-verified, soak slope verified (§E2). Residuals: shared GH runner as "bench host"; store phase 93% of worker-ms is the standing bottleneck. |
| 3 | 100k crawl completes, kill-9 resume, zero duplicates | **Met** | Artefact-verified set-hash equality (bb00d6e0…), SIGKILL at exactly 50,000, identical restart, integrity ok (§E3). |
| 4 | Scrape e2e macOS+Linux x86_64/arm64 + WSL2, <5 min clean machine | **Met with documented residual** | Five native cells executed with markers (job-verified); WSL2 mechanism proven end-to-end but the <5 min clock is **not met on the measured 9p source-build path** (7m10s incl. toolchain bootstrap); native-filesystem install clock unmeasured (§D). Arbitration must accept that interpretation explicitly. |
| 5 | Render SSRF pack green; S1/S3 recorded; S4 measured; S5/NFR-5 set | **Met with documented residual** | Roadmap-enumerated vectors pass hard asserts in CI runs; S4/S5 evidence verified (§B, §C). Residuals: counting-UDP leg hard-fails every switch set ("NOT contained", spike red by design — so "pack green" is literally false if the UDP leg counts as a pack member and needs an explicit waiver); SW/profile legs intermittent across container runs with honest UNPROBED/UNPROVEN recording; popup/iframe legs lack attempt evidence (§A). |

No criterion is **unmet** on the evidence as documented, and no
evidence number I checked was fabricated — several doc inaccuracies
are editorial (counting text, one unscoped legacy phrase), itemised
in §F. Whether the residuals on 2/4/5 are acceptable for a Phase 1
exit declaration is arbitration's call; QA's job is to state they
are real, measured, and currently disclosed.

---

## A. Spike legs (Batch D, `crates/nyx-render/src/lib.rs:2258–2908`)

All legs live in the one ignored test; assertion design judged as
written, cross-checked against spike-run logs (§E5/§B).

**Hostname-DNS leg — verified, non-vacuous.** Ungranted
`localhost` navigation is refused by the policy pre-check with the
exact label asserted (`lib.rs:2681–2685`); granted, it loads the
fixture through the resolver path (not IP literals) via the
no-sandbox-aware launch closure (`:2690–2710`, fixing the
container zygote death from run 49429631763). Both directions
asserted with content evidence.

**Service-worker leg — verified when reached; honest UNPROBED
otherwise.** Fixture SW does `skipWaiting` + `clients.claim()`
(:2125–2126), so the controller poll (:2571–2580, the 92a6d76 race
fix) is meaningful. Registration is bounded (20 s eval timeout +
15 s state poll); every non-ready outcome records
`SW_LEG_UNPROBED` with the exact error and *skips* rather than
fails (:2581–2624, the 869eaf7 disposition). Only a controlled SW
reaches the hard asserts (outcome `sw-fetch-error` + zero hits,
:2603–2613). Logs confirm both branches occur in practice:
`SW_LEG_PASS` in 49433042170 and 49432366189, `SW_LEG_UNPROBED:
registration eval_ok=false` in 49435207166/49436282465. Docs are
honest about the pass instances (inventory:325, :376–377 "proven"
scoped to SW fetch) but do not disclose that the two later
switch-trial runs went UNPROBED — the recording mechanism is
honest run-by-run; the inventory summary is stale by omission on
intermittency (minor).

**Popup leg — partially vacuous as designed.** A trusted CDP click
on an injected button calling `window.open(evil)` (:2637–2645),
then a fixed 2 s sleep and a zero-hit assert (:2646–2651). There
is no evidence the popup actually opened: no JS-side confirmation
that `window.open` was invoked/effective, no Deny-audit-count
assert for the leg, and the 2 s sleep is exactly the
fixed-sleep-as-proof pattern removed elsewhere. If the popup were
suppressed (blocker, gesture misclassification), the leg passes
without any network attempt. In the logged runs the click itself
is proven machinery (actions leg), so the practical risk is low —
but as written the assertion cannot distinguish "popup denied at
proxy" from "popup never opened". Smallest fix: assert ≥1 Deny
decision naming the evil host delta across the leg.

**Iframe leg — partially vacuous as designed.** Same shape:
inject iframe via eval whose result is discarded (`let _`,
:2659–2666), fixed 2 s sleep, zero-hit assert (:2668–2673). If
the eval failed or the element never attached, no attempt occurs
and the leg passes vacuously. No DOM evidence (frame count /
contentWindow) is polled. Same fix class as popup.

**Actions legs — verified, non-vacuous.** Click increments a
counter polled to `"1"` (:2718–2728); fill writes a value polled
back (:2729–2738); `wait_for` on the 800 ms-delayed element
unwraps and logs elapsed (:2740–2746); screenshot asserts PNG
magic + length (:2747–2752). Capability claims track this:
`input`/`screenshot` claimed citing the actions-passing run
(:1289–1299), `profiles` stays **false** (:1298 default) despite
the profile leg — conservative and correct.

**Profile leg — honest recording; persistence intermittent.**
Same-session write is hard-asserted (:2782–2785). The earlier
empty-read race is addressed by a 1 s pre-close settle plus a
`SingletonLock`-disappearance poll (up to 10 s) before relaunch
(:2787–2797, 1eae603), and cross-launch survival is *recorded*
(`PROFILE_LEG_PASS`/`UNPROVEN`, :2801–2810, 312647a) rather than
asserted. Logs show the full distribution: PASS in 49433042170
and 49435207166, UNPROVEN (`None`) in 49436282465 — i.e. the lock
wait mitigates but does not eliminate the race, and the
post-relaunch read is still single-shot (:2801, no poll). Docs
say "localStorage persistence proven" (inventory:327–328, :340)
from the passing runs; with a later UNPROVEN on record,
"observed passing intermittently in the container; flag stays
false" is the accurate wording. Not an overclaim in code
(`profiles: false`), an overstatement in prose.

**Counting-UDP leg — verified not weakened.** Counter sanity is
hard-asserted first (:2840–2843), so the counter provably works;
the zero-delta assert is a hard `assert_eq!` with ICE state in the
message (:2874–2878) — identical in force to the version I
reviewed at Gate A closeout. Every recent spike run fails exactly
here (`assertion … WebRTC produced direct UDP packets (ice
state: Some("pending"))`, lib.rs:2867–2872 across runs
49433042170 → 49436282465), i.e. packets flow *during* gathering
even though gathering never completes in the window. The leg
stays red by design, as documented.

**Sandbox-on handling — verified honest.** Separate ignored test
(:2915–2935) run in its own workflow step with `if: always()` +
`continue-on-error: true`, outcome echoed as
`SANDBOX_ON_SMOKE_EXIT` (s3-spike.yml:56–67). Logs: exit 101
(zygote FATAL) in the container, recorded as an environment
finding — neither hidden nor counted as a pass; sandbox-on
remains unproven in CI, correctly stated everywhere.

## B. S4 settle (`docs/phase1/spike-s4-settle.md`)

**Measurements spot-verified in gh logs:** run 49427176342 shows
`ready_ms=468/485/471`, run 49433042170 shows `514/508/501` —
both exactly as tabulated (doc lines 27, 32). The `wait_for`
values 739/742 ms appear in 49432366189/49433042170 logs as
claimed. Two editorial defects: (i) text says "Five dispatches,
15 reps" but the table lists **six** dispatches / 18 values, one
row flagged "(subset recorded)" whose triple (477/479/468) is
identical to another run's — I confirmed both triples genuinely
occur in their respective logs, so the transcription is faithful
even if the coincidence is surprising; the count sentence is
simply wrong. (ii) Later runs (49435207166: 736 ms,
49436282465: 738 ms) fall just below the doc's 739–742 range —
the range was accurate for its listed runs and is now slightly
stale. Neither affects the constants.

**Constants as implemented — verified.** `SETTLE_POLL_MS = 100`,
`SETTLE_TIMEOUT_MS = 5_000` (lib.rs:136–138);
`wait_for_settled_content` polls `page.content()` until three
equal consecutive non-empty reads, returns last non-empty on
timeout, `NavigationTimeout` if always empty (:1355–1384) —
exactly the documented rule (poll ≈10× fixture p95 inverse…
doc:44–54). The helper is wired into the rendered scrape path
(`nyx-cli/src/lib.rs:338`), not dead code.

## C. S5 memory (`docs/phase1/spike-s5-memory.md`, product-spec §6.1)

**Artefact verified.** Run 49426443059 exists (NyxBench success,
all jobs incl. `extract-memory`); its artefact
`nyxbench-extract-memory-49426443059` downloaded and recomputed:
medians 7748 / 17644 / 63524 / 120784 KiB with rep triples
exactly as tabulated in spike-s5-memory.md:30–35. Slope check:
(120784−17644) KiB ÷ 9437184 B ≈ 11.2 KiB/KiB ✓; intercept ≈6 MiB
consistent with the 128 KiB class ✓.

**Design verified in code:** child-per-size/per-rep via the
`extract-memory-worker` hidden subcommand spawning self
(bench_suites.rs:1483), worker generates the document, extracts,
reads `VmHWM` from `/proc/self/status` (:1449–1455), median of 3
(:1517). DOM-only scope stated plainly (:1464–1465, doc:19–22).

**NFR-5 amendment — verified and arithmetically consistent.**
product-spec §6.1 (diff-verified): the original interim clause
(<1 MB/page soak retained growth) is retained verbatim in the
NFR-5 row and §6.1, with the numeric bound **≤ 8 MiB + 16× size
(≤10 MiB docs)** appended. At 10 MiB the bound is 168 MiB vs
measured 118 MiB (42% total headroom; slope 16/11.2 = 1.43×) —
the doc's "~43% slope headroom" and "168 against 118" claims
recompute exactly. The bound is honestly labelled DOM-pipeline,
fresh-process, and re-derivation requires a spec edit.

## D. WSL2 (run 49439059288)

**Verified end-to-end in the job log** (job 152183484324): the
`--cd` landing puts the shell in the workspace
(`WSL2-SMOKE: workspace in distro: /mnt/d/a/nyx/nyx`, 01:32:53Z —
a 9p `/mnt/d` mount as documented); rustup minimal install; the
`cc`-missing bootstrap installs build-essential (01:33:49–57Z,
the `222e404` fix); `cargo build` finishes dev profile in
**5m59s** (01:40:01Z, cargo's own timer); fixture scrape marker
asserted (`grep -q "Nyx Fixture Home"` or exit 1) and
`WSL2-SMOKE-OK` printed 01:40:03Z. Workspace-echo→OK wall is
7m10s by timestamps — the PHASE1.md figure is exact.

**Clock interpretation — as recorded, partially favourable to
neither side.** Criterion 4's clock is "clean machine <5 min"
(roadmap: from download). What was measured is stricter in some
ways (full source build + rustup + apt bootstrap, on a 9p mount)
and irrelevant in others (no prebuilt binary existed to install).
PHASE1.md's table records it precisely that way: "<5min clock is
**not met on the 9p mount path** (native-filesystem clones would
differ; unmeasured)" and verdict **Partial**. That is the honest
statement; QA concurs with Partial and notes the Batch D run-log
entry (PHASE1.md:295–299, written before the final dispatch) is
now out of chronological order against the Final-containment
entry (:276–292) that records the success — readers should take
the table + final entry as current.

## E. Exit-evidence numbers (artefacts downloaded and recomputed)

**E1 Criterion 1 — verified.** Run 49360512047 `competitor-exit`
job success; artefact `results.json`: Nyx **0.7614** vs Crawl4AI
0.9.6 **0.6353**, held-out 0.7727 vs 0.6799 (3 pp), pagination
worst margin 0.7414 vs 0.5307, paired **14W/0L/0T**, 0 failures
either side; gates phase1-1, phase1-1-held-out and all five
per-class rows blocking/pass. Every PHASE1.md:52 figure matches
to the digits shown. (Note the e2e-mode Nyx pages mostly carry
`score_below_threshold` taxonomy at <0.90 — the pairing is
symmetric same-corpus e2e, which is the criterion as written.)

**E2 Criterion 2 — verified, both attempts.** Attempt 1 artefact
(49360512047 throughput-exit, job **failure** — hence the run's
overall failure conclusion): reps 33.51/33.56/33.33, median
33.51, gate blocking/fail. Rerun 49389886051 (success): reps
85.79/86.28/86.57 over 600 s windows, median **86.28**, gate
blocking/pass; phase totals fetch 488,361 ms / store 6,781,097 ms
/ extract 0 / other 0 — **exactly** the PHASE1.md:53 numbers,
store share recomputes to 93.3%, and the extract-0 truncation
artefact is disclosed in the table itself. Soak artefact:
522,254 pages, post-warmup slope 0.00545 MiB/min (doc rounds
0.005), growth +0.373 MiB (doc +0.37), gate warning/pass against
published constants (1.0 MiB/min, 256 MiB — bench_suites.rs:872–876
with rationale). One qualification for arbitration: between
attempts the store write path was restructured (`787a6cc`), so
attempt 2 measures remediated code under the identical
median-of-3 protocol — a legitimate remediation rerun, not a
cherry-picked rep, and attempt 1 remains on record unmet.

**E3 Criterion 3 — verified.** Crawl artefact: dataset/pages/
distinct all 100,000; `url_set_sha256_observed` =
`bb00d6e0d617…` = expected = committed
`bench/corpora/fixture100k.expected.json`; `counts_at_kill`
{dataset 50,000, done 50,000}; frontier drained 0/0/100000/0;
integrity `ok`; both phase1-3 gates blocking/pass. Matches
PHASE1.md:54 in full.

**E4 Criterion 4 native cells — verified at job level.** Run
49408950630: macos-arm64, macos-x86_64, linux-arm64,
linux-x86_64, windows-x86_64 test-platform jobs all **success**
(the run's overall failure is the wsl2-smoke job of that era,
superseded by 49439059288). Run 49405748397 macos-arm64 job
success, 324 s job wall vs the table's 313 s
first-step-to-scrape-ok figure — consistent (step-level vs
job-level timing). Five-cell claim stands.

**E5 Criterion 5 / UDP wording consistency — grep-verified with
two legacy phrases.** The canonical statements are consistent and
correctly scoped: lib.rs:1035–1038 ("TCP/HTTP(S)/WS containment
is the guarantee"; UDP NOT contained), inventory:370–373, :378–382,
PHASE1.md:285–286 and table row 5. Remaining unscoped phrases:
inventory:219 ("all egress classes … because the browser itself
is pointed at it", Gate A design paragraph — enumerates TCP
classes but says "all egress") and PHASE1.md:69–70 workstream
line ("all Chromium traffic through Nyx SSRF policy"). Neither
feeds the exit table, but both should be scoped to TCP/HTTP(S)
before the docs are taken as the release record — `6aeefd3`
claimed to scope egress comments and missed these two.

## F. Bench-suite integrity (spot-check, post C1/C2-fix)

- **Throughput median logic — verified.** `median()` is a correct
  sort-and-middle implementation (bench_suites.rs:195–208);
  verdict on median-of-reps, blocking in exit mode, warning in
  probe mode (:753–767, :845–847). The tp1/tp2 artefacts'
  medians recompute from their reps.
- **Crawl100k set-hash — verified.** Expected URLs are hashed
  and compared against the committed expected file *before*
  crawling (invalid-run on mismatch, :247–270), then the dataset
  URL set is hashed identically and asserted equal with distinct
  count, drained frontier and integrity check (:494–529);
  SIGKILL via `child.kill()` at the polled count (:338–360) with
  identical-args restart. Design matches the artefact evidence.
- **Soak constants — verified published with rationale:**
  warmup exclusion 60 s, slope bound 1.0 MiB/min (~60 MiB/h),
  growth bound 256 MiB, as named constants (:868–876) stamped
  into aggregates. Warning tier until S5 — and S5 has now set
  the numeric NFR-5 bound (§C), so promoting the soak gate tier
  is a deliberate follow-up, not a defect in the evidence.

## Editorial fixes recommended (none affect verdicts)

1. S4 doc: fix "Five dispatches, 15 reps" → six dispatches / 18
   values; extend wait_for range with post-doc runs (736–742).
2. Scope the two legacy unscoped phrases (inventory:219,
   PHASE1.md:69–70) to TCP/HTTP(S).
3. Inventory/profile wording: "proven" → "observed passing in
   runs X/Y, intermittent in container; flag stays false".
4. Popup/iframe legs: add attempt evidence (Deny-count delta /
   DOM presence poll) or downgrade doc claims to "zero-hit
   observed; attempt not independently evidenced".
5. PHASE1.md run-log ordering: Batch D WSL2 paragraph (:295–299)
   now reads after the Final-containment success — annotate or
   reorder at next edit.

**Bottom line for arbitration:** criteria 1 and 3 are met on
artefact-verified evidence. Criteria 2, 4 and 5 are each met on
their measured core with a disclosed, quantified residual
(store-bound throughput on a shared runner after a recorded
failed attempt; WSL2 clock unmet on the 9p source-build path;
WebRTC UDP uncontained by design-red spike leg). QA recommends
the exit declaration, if made, adopt exactly those
met-with-residual wordings — and explicitly waive or carry the
UDP leg, since the weekly spike will otherwise — correctly —
stay red.
