# Phase 3 Batch 6 delta security review — soak harness/pre-registration, golden replay, demo, evidence pack

- **HEAD reviewed:** `5e1932ca206a6457663eb8169e47c5f3f5153a81`
- **Date:** 30 December 2026. Read-only review; this report is the only
  file written. No code edits, no commits, no builds/tests; `gh` used
  read-only.
- **Scope exclusion (precise):** this sign-off judges the Batch 6
  evidence pack **excluding the scored soak campaign verdict**. Run
  `52652834231@fa0449a` was `in_progress` at review time (dispatched
  2026-12-30T01:14:46Z; segment 0 of 6×4 h). The campaign verdict —
  per-segment budget outcomes and whole-campaign minima — is
  chief-collected later from the segment artefacts and is **not**
  judged, pre-judged, or implied here. What is judged now: the
  pre-registration, the soak harness and workflow that will produce
  that data, the golden replay, the demo, root-cause honesty, and
  evidence-pack honesty.
- **CI verified via `gh`:**
  demo success `52651825150@fa0449a` ✓ ·
  golden success `52584498774@27635d6` ✓ ·
  F1 restatement success `52651830076@fa0449a` ✓ ·
  Rust success `52651815474@fa0449a` ✓ and `52653062420@5e1932c` ✓ ·
  scored soak `52652834231@fa0449a` **in progress** (see exclusion) ·
  demo failure `52584509532@27635d6` inspected at log level ·
  soak plumbing smoke `52584412585@27635d6` success (non-evidence,
  as labelled). Artefacts downloaded read-only and checked
  independently: `demo-transcript-52651825150` (citation
  `sha256:21de0cd2…581f4` binds to the scrape snapshot; elapsed
  0.039 s; `llm_usage` 133+9=142), `golden-replay-52584498774`
  (`diff-report.json` verdict PASS, 12/12 pages equal at both
  layers, both `--version` strings recorded; spot-diffed snapshot
  bytes equal), `nyxbench-f1-suite-52651830076` (`scores.json`
  245/0/0, invented 0).
- **Normative:** `PHASE3.md` Batch 6 entry pre-registration
  (30 Dec 2026 outcomes are annotated against it, §1 below);
  `security-batch5-delta.md` inheritance (R12 wording, demo
  live-view condition, accepted residuals); carried residuals
  R1/R4/R5/R7/R8/R9/R10/R11/R12 as restated at `PHASE3.md:2297-2341`.

## Verdicts per area

| Area | Verdict |
|---|---|
| 1. Pre-registration integrity | **Closed** |
| 2. Soak harness & campaign workflow (verdict excluded) | **Closed** |
| 3. Golden determinism replay | **Closed** |
| 4. Demo (hermetic leg) | **Closed** |
| 5. Root-cause honesty (run 52584509532) | **Closed** (product gap named as residual) |
| 6. Evidence-pack honesty | **Closed** |
| 7. Regressions / deps | **Closed** |

**FINAL: YES — Batch 6 security sign-off for the evidence pack,
excluding the pending soak campaign verdict stated above.** The
pre-registered budgets and version set were recorded before any
scored run and not rewritten after; the soak harness drives the real
`SessionService` gate path with loopback-only grants and no
untracked power; the golden replay asserts exact pinned builds
before execution and does not let screenshot diagnostics move the
pass bar; the demo is honestly labelled hermetic/stub/local-wheel
with the Claude Code and publish legs recorded outstanding/gated,
not dressed up. The soak data itself remains for the chief to
collect (see §8 collection checklist); nothing in this sign-off
pre-empts it.

---

## 1. Pre-registration integrity — Closed

Pre-registration commit `6edcdd6` (2026-12-29T17:56Z) precedes every
scored Batch 6 dispatch: golden `52584498774` created
2026-12-29T18:20:43Z@`27635d6`, demo/F1 at `fa0449a`
2026-12-30T01:07Z, soak dispatched 2026-12-30T01:14:46Z@`fa0449a`.
Budgets, version set and demo protocol are fixed at
`PHASE3.md:2013-2159` ("may not be loosened after the scored
campaign is dispatched", `:2015-2020`). The post-`6edcdd6` diff of
`PHASE3.md` annotates (evidence table `:564-571`, outcomes
`:2161-2268`, arbitration `:2270-2295`) and does not numerically
rewrite the pre-registration: soak slope/growth/warmup, FD bound,
descendant bounds, minima, failure budget (`:2030-2061`), the exact
Chromium set with both sha256 digests (`:2062-2077`), the
screenshot-diagnostic exclusion (`:2091-2093`, stated before any
diff was seen), the 12-page list (`:2094-2103`), and the ≤30 s demo
definition (`:2104-2140`) all stand as committed. Constants in the
harness mirror them verbatim (`session_soak.rs:47-66`). The interim
outcomes header explicitly carries "No Phase 3 exit is declared
here" and "Row 2 … IN PROGRESS — no soak verdict is stated before
its data exists" (`PHASE3.md:2163-2166`); the declaration section
still reads "Not declared" (`:2351-2353`).

## 2. Soak harness & campaign workflow — Closed (verdict excluded)

Harness (`bench/harness/src/session_soak.rs`, `b05577c`/`3d6b941`/
`7091379`):

- **Real gate path, no bypass.** Drives in-process
  `SessionService<AnyStore>` over `ChromiumDriverFactory` — the
  Batch 1 contract composition — because crash/recover are service
  APIs (`:3-13`, `:853-859`). Every action goes through
  `service.act(principal, …)` (`:559-562`) and fails the cycle
  unless every result is `"ok"` (`:563-568`); `crash_session`/
  `recover_session` are the real service calls (`:661-673`), not
  mocks. The `fill`→gap invariant is asserted, not assumed:
  recovery must record `fill` as a gap and must not replay it
  (`:674-687`), matching the service's own gap rules
  (`nyx-session/src/lib.rs:2126-2127,2263-2272`).
- **Principal and grants.** Single owner principal via
  `bootstrap_owner` (`:831-835`), disclosed in the methodology
  artefact ("agent-scoped session paths are covered by the Batch 1
  contract suites", `:1003-1004`). Render grants are loopback-only
  `http`/`https` to `127.0.0.1`, port-unbounded only because the
  fixture port is ephemeral, with a stated reason (`:845-852`).
  No `evaluate` action is exercised; the only fill is the harmless
  literal `"soak-harmless"` (`:647-649`).
- **Containment of artefacts.** Workload runs against the loopback
  fixture server (`bench_suites.rs:41,92`; `server.py:183` binds
  `127.0.0.1`). The temporary DB lives under a pid+nanos temp dir
  (`:776-784`) and is removed at segment end (`:1074`); uploaded
  artefacts are `out/` only — `counters.json`/`samples.jsonl`/
  `methodology.md`/`state.json`. Sample rows carry numbers only
  (`:197-208`): no snapshot bodies, screenshots, credentials or
  page content leave the temp DB.
- **Measurement honesty.** Budgets are per-segment and labelled
  segmented-never-uninterrupted (`:15-23`, counters note `:979`,
  methodology `:993-997`). `/proc` descendant walk parses ppid
  after the last `)` (space-safe comm, `:429-434`) and BFS with a
  seen-set, so ppid cycles cannot loop it (`:437-452`). RSS/FD
  unavailable fails closed where judged (`:289-291,304-306,323-325`).

Workflow (`.github/workflows/session-soak.yml`): dispatch-only
(`:17`), top-level `contents: read` (`:32-33`), grouped
concurrency with `cancel-in-progress: false` (`:35-37` and per
segment) — a scored campaign cannot be silently cancelled into a
different result. Segment jobs chain `needs` sequentially, carry
cumulative state by artefact by `run_id` name (`:140-149` and
successors), assert the pinned Chromium sha256 before exec
(`:89-97`), and upload evidence `if: always()` (`:131-138`), so a
failed segment is recorded failed per pre-registration
(`PHASE3.md:2060-2061`). `NYX_CHROMIUM_NO_SANDBOX=1` (`:110`) is
the established GH-container precedent (ephemeral runner,
loopback fixtures, proxy-pointed launch); not a new posture.

**Low residuals (do not move this verdict; chief to note at
collection):**

- Descendant-RSS growth is judged on the **last sample**, while the
  pre-registration words it as last-5-mean (`PHASE3.md:2038-2039`
  vs `session_soak.rs:283-286`). The deviation is disclosed by the
  code and cuts both ways (noisier, not systematically looser);
  the chief should read segment-5 counters with it in mind.
- Whole-campaign minima (≥5,000 sessions/cycles, ≥30,000 actions,
  ≥24 crash-recoveries, `PHASE3.md:2046-2050`) are **not**
  machine-enforced by the per-segment verdict — only per-segment
  minima are (`session_soak.rs:344-355`). A run of six individually
  PASS segments could in principle miss a campaign minimum; the
  cumulative `state.json` carries the numbers for the chief's
  collection check (§8).
- Minor semantics, all disclosed in code: actions-by-kind count
  attempts before the call (`:551-558`); crash cadence keys on
  attempted cycles (`worker_loop` `:756-758`), where the
  pre-registration says completed cycles (`PHASE3.md:2056-2057`);
  descendant-RSS `None` passes silently (`:336-343`), unlike the
  RSS/FD unavailable paths. None can manufacture a PASS on the
  scored Linux path; each slightly blurs what a PASS means and is
  recorded here so the chief's verdict can be worded precisely.

## 3. Golden determinism replay — Closed

Workflow (`.github/workflows/golden-determinism.yml`):
dispatch-only (`:13`), `contents: read` (`:15-16`),
`cancel-in-progress: false` (`:18-20`). Exact versions and sha256
pins (`:28-31`) match the pre-registration (`PHASE3.md:2066-2076`)
character-for-character: `.59` `90a50ae5…a423`, `.33`
`892ea184…09e`. Download is from the official Chrome-for-Testing
bucket, `sha256sum -c -` runs **before** `unzip` and before any
execution (`:48-58`), and `chrome --version` is recorded per
binary (`:55`) as well as in the harness (`golden.rs:301-314,365`).

Harness (`bench/harness/src/golden.rs`): launches via the
production `ChromiumCdpRuntime::launch_config` path (`:366-375`),
which starts the loopback filtering proxy and points Chromium at
it from the first byte (`nyx-render/src/lib.rs:2217,2244`) — the
same proxy-pointed launch the R12 envelope was measured under.
Loopback grants only (`:316-330`); fixture bound to
`127.0.0.1:0` (`:257-259`); deterministic extraction only, fixed
options/schema (`:391-415`); a missing artefact counts as
inequality (`:148-156`); inequalities are recorded verbatim with
no canonicalisation escape hatch (`:13-16` header, report
`:471-483`). `NYX_CHROMIUM_NO_SANDBOX=1` (`golden-determinism.yml:64`)
is again the container precedent, gated on the env var in-harness
(`golden.rs:356`). Screenshot hashes are diagnostics only, exactly
as pre-registered (`PHASE3.md:2091-2093`; `golden.rs:417,479,532-537`) —
in the event they also matched, which the report does not rely on.

Independently verified from the artefact: `diff-report.json`
verdict PASS, 12/12 pages, `snapshot_equal` and
`downstream_equal` true on every page, both version strings
recorded; spot-diff of snapshot bytes across versions is empty.
The `27635d6`→`fa0449a` delta is `docs/phase3/demo/` only
(`git show fa0449a --stat`), so the golden code at the scored head
is identical to the run head, as `PHASE3.md:570,2181-2184` states.

## 4. Demo (hermetic leg) — Closed

Workflow (`.github/workflows/demo.yml`): dispatch-only (`:18`),
`contents: read` (`:20-21`), `cancel-in-progress: false`
(`:23-25`). The `nyx-py` wheel is built locally from
`sdks/nyx-python` and installed **from the wheel file** into a
fresh venv (`:60-63`); there is no `pip install nyx` anywhere in
the leg (grep-verified; the only occurrences are explicit
negations). One honest qualification: `pip wheel`/`pip install`
will fetch the wheel's declared dependency `httpx>=0.27,<1`
(`sdks/nyx-python/pyproject.toml:18`) and the `hatchling` build
backend from PyPI — disclosed build-time network in
`docs/phase3/demo/README.md:56-59`. That is dependency fetching,
not publication of `nyx-py`; the R11 claim ("never worded as
shipped", `README.md:14-20`) holds.

Fixture and stub are loopback-only (`fixture_server.py:60`,
`stub_llm.py:122`, both `127.0.0.1`); the fixture server refuses
path traversal (`fixture_server.py:46-55`). The stub is labelled a
stub everywhere it matters: docstring (`stub_llm.py:4-13`), HTTP
`Server` header (`:64`), `/healthz` `{"stub": true}` (`:80`),
workflow header (`demo.yml:8-11`), README (`README.md:22-31`),
and the run's own transcript (`model: "nyx-stub"`,
`provider: "openai-compat"`). Env handling carries only the dummy
`NYX_LLM_API_KEY=stub-key-not-a-secret` (`demo.yml:104`); no real
key is read, and MCP tool arguments carry no keys or endpoints
(question + snapshot ids only, `demo_client.py:266-269`).

Framing fidelity is real: newline-delimited JSON-RPC
(`demo_client.py:4-8,64-93`) against rmcp's stdio transport
(`nyx-mcp/src/lib.rs:2783-2790`); the transcript records server
`rmcp 3.13.0`. The `--as-owner` PTY mode (`demo_client.py:142-157`)
allocates a genuine terminal; the binary's TTY gate is unchanged
and still audits-and-denies without one
(`nyx-cli/src/lib.rs:2747-2762`). A same-user local process
allocating a PTY is exactly the interactive-owner path the gate
exists for, not a bypass; the `--agent` pipes mode is documented
for provisioned principals (`demo_client.py:33-35,134-141`).
Assertions were strengthened, not weakened, by the fix (§5):
citation [1] must equal the scrape-returned snapshot id
unconditionally (`demo_client.py:287-300`), `llm_usage` must be
present and positive (`:301-306`), and elapsed ≤30 s is asserted
in-client (`:307-309`). Transcript artefact independently
confirms: 0.039 s launch→answer, fact present, citation
`sha256:21de0cd2748a4827c49bfabf4a2f56582120a357b040552739441341587fb1f4`
(`chunk-0@0-340`), usage reported.

## 5. Root-cause honesty — Closed (product gap named)

The stated cause of run `52584509532` verifies end-to-end. The
failed log shows `DEMO_FAIL … "no snapshot for url
'http://127.0.0.1:45153/guide.html' in the caller's corpus"` from
the `answer` tool. In product code, url-based resolution falls
back to the snapshot id when no pages-row exists
(`nyx-jobs/src/answer.rs:483-487`) and therefore cannot match a
URL for sync-scrape snapshots (`:493-497`) — exactly the v1
linkage gap the outcomes describe (`PHASE3.md:2236-2238`). The
fix `fa0449a` is scoped to `docs/phase3/demo/` only (2 files) and
resolves by the snapshot id `scrape` returned, which the
visibility-checked path accepts (`answer.rs:507-513`:
`snapshot_visible_to` before body fetch — fail-closed,
indistinguishable not-found for foreign ids).

Judgement: the client fix is legitimate and disclosed, and the
citation assertion got stricter. But it does not make the
underlying shape good: **answer-by-URL cannot find sync-scrape
snapshots in v1**, so the natural scrape-then-ask-by-URL flow
fails where snapshot-id resolution succeeds. That is a product/
API gap, not a security defect (no cross-principal read opens;
the failure is a refusal). It is already restated as
R9-encountered (`PHASE3.md:2313-2317`); this review names it as a
standing residual for the arbitration pack so the demo workaround
is never misread as the gap being closed.

## 6. Evidence-pack honesty — Closed

Row-by-row against the table (`PHASE3.md:564-571`) and outcomes
(`:2161-2268`):

- **Row 1 (F1) — "Met on the numbers (chief arbitrates exit)"**
  is accurate: run, job, artefact and 245/0/0 all verify against
  `scores.json`; suite untouched.
- **Row 2 (soak) — "IN PROGRESS — no verdict before data exists"**
  (`:569`): no pre-written verdict anywhere; arbitration item 2
  carries no suggested wording (`:2276-2283`). Correct.
- **Row 3 (golden) — "Met (chief arbitrates exit)"** (`:570`):
  verified in §3.
- **Row 4 (demo) — "Met with residuals"** (`:571`): the hermetic
  leg (0.039 s, citation, usage, local wheel) verifies in §4;
  the Claude Code leg is recorded **outstanding** with a bounded
  check (`command -v claude` absent, no binary at the named
  paths, key env unset, credentials file present but **not read**;
  `:2252-2258`) — and the demo tree contains no `claude`
  invocation or credentials read (grep-verified), so no
  substitute client is dressed up. The publish leg is
  "**R11-gated, not shipped**" (`:571,2292-2295`). The
  "Met with residuals" wording is the honest maximum for this
  evidence; exit itself is left to the chief.
- **No exit, no shipped claims:** "Not declared"
  (`:2351-2353`); every `pip install nyx`/`shipped` hit in the
  Batch 6 material is a negation or a roadmap quotation (grep
  across `docs/phase3/`). The Batch 5 demo condition is held:
  demo materials never present screenshot-poll as live view for
  credentialed profiles, and the R12 partial-pass wording is
  kept verbatim in both the demo README (`README.md:33-43`) and
  the residuals restatement (`PHASE3.md:2332-2341`).
- **Residuals restated, none reopened:** R1 environment-incapable
  (`:2299-2303`), R5 owner run outstanding (`:2304-2306`), R7
  carried measured (`:2307-2308`), R8 WSL2 untouched (`:2309-2312`),
  R9 boundaries incl. the live-encountered demo shape
  (`:2313-2317`), R10 accepted tradeoffs incl. Batch 5 (a)–(l) and
  Batch 4/5 QA carries by reference (`:2318-2324`), R11 gate
  (`:2325-2328`), R4 rotation race (`:2329-2331`), R12 verbatim
  (`:2332-2341`), plus the honest "no CHANGELOG exists / no schema
  change" note (`:2342-2346`). Consistent with the Batches 0–5
  accepted lists; nothing was silently dropped or re-scored.

## 7. Regressions / deps — Closed

`git diff --stat 3e93cac..HEAD`: 19 files, all bench harness,
workflows, demo assets, `PHASE3.md`, `Cargo.lock`,
`scripts/check-deps.py`. **`crates/` and `sdks/` diffs are empty**
— no product behaviour changed in Batch 6. The two new
`nyx-bench → nyx-session/nyx-render` edges are the documented
top-of-tree test-surface exception (`scripts/check-deps.py:150-155`,
`bench/harness/Cargo.toml` comment), justified by crash/recover
being service APIs; `Cargo.lock` only gains those two dependency
edges on `nyx-bench`, no version moves. Existing pins untouched
(`s3-spike.yml` not in the diff; workflow diffs are new files
only). No `__pycache__` is tracked (`git ls-files | grep
pycache` empty; local caches are ignored via `.gitignore:23`).
Rust green at both heads (`52651815474@fa0449a`,
`52653062420@5e1932c`).

## 8. Chief collection checklist (for the excluded soak verdict)

This sign-off deliberately does **not** judge the following;
the chief collects them when run `52652834231` completes:

1. All six segment artefacts + final cumulative `state.json`:
   per-segment PASS/FAIL from `counters.json` (`verdict.reasons`
   verbatim), budgets unchanged since `6edcdd6`.
2. Whole-campaign minima from cumulative state (not machine-
   enforced by segment verdicts, §2): ≥5,000 sessions, ≥5,000
   completed cycles, ≥30,000 actions, ≥24 crash-recoveries, and
   read §2's last-sample/attempt-counting semantics into the
   wording.
3. A failed segment (exit 1) halts the `needs` chain by design:
   record it as failed with its artefact; no rerun-until-green.

## Accepted residuals (tight list)

Carried, restated in `PHASE3.md:2299-2341` and **not** reopened
here: R1 (UDP containment environment-incapable, non-claim
stands), R4 (audit rotation race), R5 (owner U11 real-user run
outstanding), R7 (carried measured), R8 (WSL2 boundary
untouched), R9 (sync-scrape owner-visibility/no-URL-linkage;
dataset metadata store-wide readable), R10 (accepted tradeoffs
incl. Batch 5 (a)–(l) + Batch 4/5 QA carries), R11 (publication
gated on trademark clearance), R12 (partial-pass, verbatim).
New/ sharpened by this review:

- **(i) answer-by-URL misses sync-scrape snapshots** (R9-
  encountered live in the demo, §5): fail-closed product gap;
  snapshot-id resolution is the v1 corpus path. Not a security
  defect; must not be misread as closed by the demo fix.
- **(ii) soak verdict semantics** (§2): descendant-RSS judged on
  last sample vs pre-registered last-5-mean wording; actions
  counted attempt-side; crash cadence on attempted cycles;
  whole-campaign minima left to chief collection. Low; wording
  precision for the arbitration pack.
- **(iii) demo legs outstanding by record:** Claude Code
  real-client leg (binary absent in checking environment) and
  published-install leg (R11). Hermetic leg complete; neither
  residual is worded as met anywhere.

**FINAL: YES — Batch 6 security sign-off for the evidence pack
excluding the pending soak campaign verdict (run `52652834231`,
chief-collected per §8). Rows 1/3/4 and harness/pre-registration
integrity are sound as evidenced; the soak verdict itself is
explicitly not judged here.**
