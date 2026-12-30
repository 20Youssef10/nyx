# QA delta verification — Phase 3 Batch 6 interim close-out (HEAD `5e90f45` → `5e1932c` docs)

> Read-only verification completed 30 Dec 2026. Evidence: git
> history/diffs (freeze order, push arithmetic, name-only ranges),
> `gh run view` for 20+ cited runs, artefact downloads
> (`demo-transcript-52651825150`, `golden-replay-52584498774`
> recomputed byte-for-byte, `session-soak-segment-5-52584412585`
> counters/samples recomputed, `nyxbench-f1-suite-52651830076`),
> and full reads of the demo client, stub, workflows, and soak
> harness constants. Scored soak campaign 52652834231 was
> in_progress at inspection (segment 0 running); its verdict is
> judged as *pending data*, per the brief.

## Verdicts by item

| Item | Verdict |
|---|---|
| A Pre-registration integrity (order, content, no silent budget edits) | **Verified** |
| B Demo run 52651825150 (transcript, timing, citation binding, stub labels, wheel leg, failure root cause) | **Verified** (timing measurement is real but narrow, §B) |
| C Golden run 52584498774 (12/12 equal both layers, versions/shas, code-identical claim) | **Verified** (all hashes recomputed from artefact bytes) |
| D Soak smoke run 52584412585 (carry, counters, cadence arithmetic, fail-by-design verdicts, constants) | **Verified** (cadence semantics reconcile exactly, §D) |
| E Scored campaign 52652834231 current state + completion arithmetic | **Verified in progress**; verdict **pending data** by design |
| F F1 restate 52651830076 (245/0/0 unchanged, suite untouched) | **Verified** |
| G Claude-leg honesty + `pip install nyx` absence | **Verified** (wording); environment claim itself unreproducible by construction, honestly framed |
| H Docs integrity (status vs git log, evidence rows, checklist, residuals, push counts, no CHANGELOG, no exit language) | **Verified** (two cosmetic notes, §H) |
| I Absences (bench/workflows/docs-only range, pins, research-docs, pycache) | **Verified** with one clarification (§I) |

## A. Pre-registration integrity

`6edcdd6` is timestamped 2026-12-29 19:56:36 +0200 (17:56Z).
The golden scored dispatch 52584498774 started 18:20Z that day —
**after** the pre-registration commit, as required. The soak
scored dispatch (2026-12-30T01:14:46Z) is later still. At
`6edcdd6`, PHASE3.md already contained the full version set with
both sha256 digests (`90a50ae5…a423`, `892ea184…09e`), the soak
budget block, and the demo protocol — verified by reading the
file at that commit. **No silent budget edits since:** the
`6edcdd6..5e1932c` diff over the budget paragraphs shows only
additions (segment verdict plumbing and outcome prose); slope
<1.0, growth <256, FD <64/segment, descendants ≤baseline+2 and
≤baseline+512 MiB, minima 5000/5000/30000/24 with ≥500+≥4 per
segment, ≤1% failure — every constant at HEAD matches the
pre-registered text and the harness constants (§D). The
pre-registration's "may not be loosened after dispatch" rule is
honoured in the only observable way: nothing loosened.

## B. Demo run 52651825150

Artefact downloaded and read in full. **Timing is genuinely
measured, narrowly:** `demo_client.py` starts
`time.monotonic()` at spawn (:210) and computes elapsed at the
answer response (:272), asserted `<= deadline_secs` (30.0)
before printing — so **0.039 s is the in-client wall from
`nyx mcp` spawn (PTY allocated) through initialize→tools/list→
scrape→answer**. That is a real measurement of the registered
definition ("MCP launch → final answer"); it is also narrow —
the stub answers from keyword rules in-process, so 0.039 s
evidences pipeline overhead, not model latency. PHASE3.md
states the number without embellishment; acceptable.

- **Answer fact:** "The guide says the fixture needs no build
  step[1]." contains the expected fact; scrape markdown excerpt
  carries the marker.
- **Citation binding:** the client asserts (post-fix,
  unconditionally) `citations[0].snapshot_id ==
  scrape.snapshot_id` and the transcript shows both equal to
  `sha256:21de0cd2…581f4`, anchor `chunk-0@0-340`. The URL field
  equals the snapshot id (owner-visible sync-scrape shape) —
  accepted by an explicit either-form assert in the client.
- **Usage:** `llm_usage` reported=true, 133+9=142, provider
  `openai-compat`, model `nyx-stub` — stub-labelled in the
  transcript, the stub server docstring/header
  (`NyxStubLLM/1.0 (STUB)`), demo README, and PHASE3.md.
- **Wheel leg — real local-file install:** workflow builds the
  wheel (`pip wheel ./sdks/nyx-python -w dist`, demo.yml:60),
  installs `dist/nyx_py-*.whl` (:62) into a fresh venv, verifies
  `import nyx`. **No `--no-index`**: the wheel's deps (httpx
  tree) resolve from the index — the *nyx* distribution itself
  never comes from an index, which is the R11 substance. Build/
  install seconds are timed separately into the step summary,
  excluded from the 0.039 s clock as pre-registered.
- **Framing vs rmcp:** the client speaks newline-delimited JSON
  matching rmcp's stdio codec (docstring cites the 29 Dec docs.rs
  verification); the run's initialize returned `rmcp 3.13.0`
  serverInfo and a 29-tool list, scrape+answer executed over
  the real wire — framing compatibility is proven by execution,
  not asserted.
- **Failure root cause — confirmed in the failed run's log:**
  52584509532 failed at answer with "no snapshot for url
  'http://127.0.0.1:45153/guide.html' in the caller's corpus"
  at 0.05 s — exactly the url-resolution miss PHASE3.md records.
  Fix `fa0449a` touches only `docs/phase3/demo/` (client +
  README, diff inspected) — genuinely demo-client-only, and the
  fix *strengthened* the citation assert (unconditional
  snapshot-id equality; previously conditional).

## C. Golden run 52584498774

Artefact downloaded; `diff-report.json` recomputed against the
per-page artefacts (all 12 pages × 5 files present for both
versions):

- **12/12 pages**: the six pre-registered F1 fixtures
  (docs-like-01/02, product-detail-01/02, article-01/02) and six
  fixture-site pages (getting-started, api, faq, widget,
  gadget, guide) — matching the frozen list exactly.
- **Snapshot hashes equal per page** across 159.0.8154.59 and
  159.0.8154.33 — independently recomputed from the artefact's
  `snapshot.html` bytes, not trusted from the report; all 24
  hashes match the report's pairs.
- **Downstream byte-equal**: record.json, markdown.md and
  links.json byte-identical per page (verified by direct byte
  comparison of the artefact copies).
- **Versions recorded** in the report are exactly the
  pre-registered pair; the workflow log shows both sha256
  constants asserted (`sha256sum -c` path) and both `--version`
  outputs (`Google Chrome for Testing 159.0.8154.59/.33`).
  Dispatch 18:20Z is after the 17:56Z pre-registration (§A).
- **Screenshot hashes present and diagnostic-only:** the report
  carries them under `screenshot_hashes_diagnostic_only` with
  the pass definition restated in-band; recomputed per-page
  screenshot hashes happen to be equal too, but the verdict does
  not depend on that (correctly — the pre-registration excluded
  them before seeing data).
- **Code-identical claim holds:** `27635d6..fa0449a` name-only
  diff is exactly `docs/phase3/demo/README.md` +
  `docs/phase3/demo/demo_client.py` — no golden-affecting code
  changed between the golden run's head and the scored head.

## D. Soak smoke 52584412585

Job list verified: build + 6 sequential 60 s segments, each
≈80 s wall including setup, `needs:`-chained, artefacts per
segment + cumulative state carry (8 names incl. the 16 MB bench
binary). Final segment artefact downloaded and recomputed:

- **Cumulative arithmetic exact:** 471 sessions = 471 cycles
  attempted/completed, 0 failed; actions 471×6 kinds + 942
  navigate = **3,297** (7.0/session — navigate×2, list, click,
  fill, wait_for, extract per cycle, as the harness defines);
  crashes 85 = recoveries 85 = gap-assertions 85.
- **Cadence reconciliation:** smoke used `--crash-every-cycles 5`.
  The harness increments a **per-worker local cycle counter**
  and crashes when `cycle.is_multiple_of(5)` — crash cadence is
  per-worker, and counters reset each segment (fresh process).
  A global interpretation predicts 471/5 ≈ 94; per-worker with
  segment-boundary truncation predicts ≈85 (each worker's
  partial tail below its next multiple-of-5 is discarded at
  segment end, ×4 workers ×6 segments). Observed per-segment
  deltas (12,16,13,12,16,16) match per-worker semantics with
  uneven worker loads — crash counting is honest; the
  pre-registration's scored cadence ("per worker, every 100")
  is what the code implements.
- **Segment samples** show the honest shape: descendant count
  spikes to ~40 mid-segment and returns to baseline 1 at drain
  (final sample), descendant RSS likewise — the baseline+2 /
  +512 MiB budgets are judged on the **drained** sample, which
  is what the pre-registration wrote.
- **Fail-by-design verdicts recorded, not hidden:** segment 5
  verdict FAIL with the single reason "segment minimum workload
  unmet: 84 sessions < 500 minimum" — the other budget checks
  (slope 0.0, growth 0.0, FD 0.0, descendants 1→1, RSS growth
  0.02 MiB) all pass and are printed. Budgets in
  `counters.json` match the harness constants
  (session_soak.rs:48–66) and the pre-registered text exactly.
  Two low-severity observations: post-warmup samples per 60 s
  segment = 2, so slope/growth verdicts in smoke rest on very
  thin data (by design — smoke is plumbing); and final-segment
  "workload 397 s" sums measured per-segment workload (66 s × 6
  ≈ 397), consistent with the 60 s requests plus drain.

## E. Scored campaign 52652834231

Current state at inspection (2026-12-30T01:27Z): **in_progress**,
head `fa0449adb`; build job completed success (01:21:45Z);
**segment 0 in_progress since 01:21:59Z** (~6 min elapsed at
inspection — the "segment 0 running" claim is accurate, nothing
more can yet be said). Workflow defaults are the pre-registered
values (`segment_secs` default `"14400"`, `crash_every_cycles`
default `"100"`, `smoke` default false; per-segment
`timeout-minutes: 300`, `concurrency.cancel-in-progress: false`
at workflow and per-segment level, sequential `needs:` chain).
Completion arithmetic: dispatch 01:14:46Z + ~7 min build +
6×(4 h workload + ~1.5 min setup/overhead) ≈ 25.2 h → lands
2026-12-31 ~02:30Z, inside the claimed 01:30–04:00Z window;
plausible, with queue waits the only wildcard (segment queueing
would push past it, which would be a scheduling fact, not an
evidence defect). Artefact carry mechanism (prior-state download
per segment) is already proven by the smoke run's six-segment
chain (§D). **Verdict: pending data** — correctly recorded as
IN PROGRESS in PHASE3.md with no verdict language; QA judges
the harness + pre-registration (§A, §D) sound and defers the
soak verdict to the completed campaign.

## F. F1 restate 52651830076

Artefact downloaded: identical to Batch 3/4 — micro 245/0/0,
P/R/F1 1.0, macro 1.0, invented 0, determinism true, same five
recipe hashes. `git log 11834fb..HEAD -- bench/corpora/f1-suite/`
is empty — the suite (and therefore the score) is untouched
since freeze; Batch 6 changed no extraction code (§I), so the
restatement is a true no-change regression proof, not a re-fit.

## G. Claude leg honesty

I cannot re-verify the backend's shell history, and the record
does not ask me to: PHASE3.md states the bounded check's
*results* (binary absent at the named paths, env var unset,
credentials file exists but was not read, no client installed or
run) and records the leg **outstanding** in both the status text
and the evidence-table row ("Met with residuals"). That is the
honest shape: a negative availability claim with its method
named, no substitute client dressed as Claude Code. Grep for
bare `pip install nyx`: hits in PHASE3.md are exactly the
criterion quote (:58), the R11 row, the F-7 flag, the
pre-registration's "Never `pip install nyx`" instruction, and
the residuals' "remains unshipped" wording; demo/README and
demo.yml hits are the prohibitions themselves. No shipped-claim
exists anywhere.

## H. Docs integrity

Batch 6 status per-item outcomes match the git log
(6edcdd6/b05577c/3d6b941/c31d060/7091379/27635d6/fa0449a/
5e1932c — subjects verified). Evidence-table rows: row 1 lists
F1 evidence + run IDs (carried from the skeleton, now filled —
verified against §F); row 3 golden (verified §C); row 4 demo
"Met with residuals" (warranted by §B+G); row 2 **IN PROGRESS**
with no verdict wording — correct. The arbitration checklist
maps criterion → evidence → suggested wording for all four
rows. Residuals block restates R1/R5/R7, R8 *untriggered*
(correctly labelled — Batch 6's demo ran on ubuntu-latest
native fs, so no WSL2 re-verification was triggered or
claimed), R9 (including the live encounter in the demo fix),
R10, R11, R4, and the R12 partial-pass line **verbatim**
(compare Batch 5 entry boundary — text-identical, including
"probe ≥60 bar failed in-log"); screenshot-poll≠live wording
present in residuals and demo README. Push counts under
`cf1cff7..48524ec` reconcile (20 pushes named, 21 commits
counted — the one-push/two-commit bundling is the documented
volunteer-honest pattern, and unlike Batch 3 the totals are
stated consistently). **No CHANGELOG exists** (confirmed:
no file at repo root; residuals text says the same). No exit
language — "Not declared" stands; Batch 5 rows are untouched
except the already-reviewed Batch 6 entry/corrections (diff
deletions limited to Batch 6's own `_Not started._` lines).

Cosmetic notes only: the R12 verbatim line's line number has
drifted (+~250 lines vs the brief's ~2333 reference) — content
intact.

## I. Absences / range hygiene

`git diff --name-only 3e93cac..HEAD` grouped: three new
workflows, `bench/harness` (golden/session_soak suites),
`bench/corpora/fixture-site/soak.html`, demo assets under
`docs/phase3/demo/`, PHASE3.md, `Cargo.lock`+`check-deps.py`
edges — i.e. **bench/**, the three named workflows, and
**docs/phase3/** only. No product code changed in range: no
`crates/nyx-{extract,session,server,mcp,cli,llm,store}/src`
files appear (crate manifests only where edges required), so
the F1 strip and golden code-identity claims hold structurally.
Explicitly: `nyx-extract` diff is empty. **Pins intact** —
Cargo.toml still carries `rmcp =3.13.0`, `chromiumoxide =0.9.1`,
`object_store =0.14.2` exact pins; the only lock churn is
additive edges for bench/demo deps. `research-docs/` untouched
(absent from the range). `__pycache__` directories exist on
this maintainer machine under `sdks/` and `scripts/` — they
pre-date this batch (Sep–Oct timestamps in tree) and are not
in the Batch 6 range; no committed pycache anywhere in range.

## QA position

**Batch 6 interim evidence is accurate.** Pre-registration
genuinely precedes every scored dispatch and was not loosened;
the golden pass reproduces byte-for-byte from its artefact; the
demo transcript binds citation→snapshot with the stub labelled
at every surface; smoke counters reconcile to the cycle (per-
worker crash cadence included); and the F1 restatement is a
true no-change proof. **The soak verdict is explicitly pending
campaign data** — segment 0 has run only minutes; QA judges
the harness/budgets/carried-state mechanism sound (proven by
smoke) and defers the criterion-2 verdict until segments land,
exactly as PHASE3.md records it.

Smallest remaining items:
1. On campaign completion: record per-segment verdicts verbatim
   (no rerun-until-green was promised — hold that line even if
   a segment fails on minima).
2. (Optional) A `--no-index` install variant note in demo docs
   so the local-wheel leg is airtight against index resolution
   ambiguity for the *nyx-py* distribution itself (deps from
   PyPI are build-time only and disclosed).
