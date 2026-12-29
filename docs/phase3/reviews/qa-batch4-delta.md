# QA delta verification — Phase 3 Batch 4 close-out (HEAD `5e90f45`)

> Read-only verification completed 29 Dec 2026 against the working
> tree at `5e90f45` (the commit after the last green code head
> `6796a61`; the following `cf1cff7` adds only the security delta
> review). Evidence: test source read in full (nyx-extract B4-E1/E2
> and llm-rung tests, nyx-llm config + HTTP contract, nyx-store
> contract, nyx-jobs answer suite, chunk tests), production paths
> traced (answer, llm_extract, MCP/REST sync extract, session
> extract, CLI extract), `gh run view` for nine cited runs, the
> bench-exit F1 artefact downloaded and recomputed, git history
> and diffs for run/push/gen claims. This file overwrites an
> earlier same-name draft that was present untracked in the tree
> when this verification began; no content from that draft was
> relied upon.

## Verdicts by item

| Item | Verdict |
|---|---|
| A Run integrity (9 runs spot-checked incl. docs-push) | **Verified** |
| A Push-count arithmetic (12 pushes / 16 commits) | **Verified exact** |
| A bench-exit F1 artefact at `6796a61` | **Verified 245/0/0, invented 0, determinism true** |
| B B4-E1 password exclusion | **Verified** |
| B B4-E2 sync `llm:` gate + absent-from-`auto` | **Verified** (provenance-inspection strength, as designed) |
| C nyx-llm config resolution/validation/key hygiene | **Verified** |
| C HTTP contract (real reqwest, bearer, usage, error-body non-echo) | **Verified** |
| C Cross-host redirect denial | **Partially verified** — policy code present and correct-reading; no wire test exercises a redirect (§C) |
| D Reservation contention/settle/release, both backends | **Verified**; settle-upward exactness only implicit (§D) |
| D Unreported-usage floor + ledger row | **Verified** |
| D Both LLM budget kinds end-to-end | **Verified** |
| D `llm:egress` pre-network denial (counter 0) | **Verified at jobs-service layer; transport legs untested** (§D) |
| D Audit fail-closed on denial | **Verified** |
| E Answer fake-provider inventory (11 claimed) | **Verified — 11 answer tests + 2 llm-extract tests present** (§E) |
| E Refusal floor boundary | **Partially verified** — extremes proven; exact-⅓ boundary unconstructed (§E) |
| E Injection fixture | **Verified** (delimiter containment + benign output; no-tool by construction) |
| E Bogus citation / foreign snapshot / provider error / key-in-request | **Verified** |
| F Chunking exact slices + double-run equality | **Verified** |
| F FR-18 deferral honesty; BM25-in-retrieval | **Verified** (BM25 exercised end-to-end; no scoring-function unit test) |
| G `llm:` projection / repair-once / provenance / no determinism claim | **Verified** |
| G Unwired async paths honest `configuration_required` | **Verified by code trace** (scrape, session, CLI extract) |
| H MCP answer real + search still 503; mcp_surface unweakened | **Verified** |
| H REST `/v1/answer` scope/404; CLI answer key-off-argv; doctor key-free | **Verified** |
| H Gen harvest additive (2 disclosed description-line replacements) | **Verified by diff** |
| I Docs integrity (status vs git log, residuals, untouched Batch 3, unstarted 5–6, empty exit row) | **Verified** |
| I F1 suite untouched post-freeze | **Verified — zero commits** |

**Technical gate: CLEARS Batch 5 entry.** Every load-bearing
claim in the Batch 4 status has a corresponding exact assertion
in code that ran green in CI at `6796a61`, and the two
limitations found (redirect-deny wire test, transport-level
egress-denial tests) are coverage gaps around proven service
behaviour, not evidence gaps under a claim. Details and the
smallest remaining fixes follow.

## A. Run integrity and push arithmetic

All nine spot-checked runs exist with the claimed SHA and
conclusion: greens 52540777468 (Rust, `6796a61`), 52542063846
(Store contract, `6796a61`), 52542072473 (NyxBench Exit
Evidence, `6796a61`), 52543155727 (Rust, `5e90f45`, completed/
success — the docs push, now final); failure chain
52534711726@f5b03d3, 52535704974@a8bd1fa, 52536893534@e14b72b,
52538403373@537251b, 52539570160@09f90d7. **Push arithmetic
reconciles exactly:** `b1c43ef..6796a61` = 16 commits (counted),
12 enumerated pushes with a named root cause each in the run
log, and the Batch 3 correction (39 commits in
c1a3a8b..77452bb) is appended in PHASE3.md rather than silently
rewritten. (The run log's earlier Batch 3 text still states
"14 pushes total" at line 1440, immediately followed by its own
correction blockquote — the correction governs and is cited at
Batch 4 entry; acceptable append-only practice.)

**bench-exit @6796a61:** artefact downloaded —
micro TP 245/FP 0/FN 0, P=R=F1 1.0, macro 1.0, five classes
53/48/48/48/48, invented 0, `determinism: true`, threshold 0.95,
five recipe hashes, byte-identical to the Batch 3 artefact.
The frozen suite is untouched by Batch 4 (below) and still
perfect, which is the correct regression posture for the new
`llm:` rung existing outside `auto`.

## B. B4-E1 / B4-E2

- **Password exclusion — verified, both directions.** The gate
  is at the single value harvester (`candidate_value_text`,
  nyx-extract lib.rs:1046–1058): `is_password_input` (:1030–1044)
  rejects `type=password` (case-insensitive) and
  `autocomplete=current-password|new-password` before any
  attribute/text read. The test proves record-level absence for
  both labelled password and autocomplete-token controls while
  the ordinary username input harvests normally, and pins the
  helper directly over every input node (`assert_ne` vs both
  secret strings). PHASE3.md's "sole value-attribute harvester"
  wording is accurate against the call sites read.
- **B4-E2 — verified.** Both sync `llm:` ids return empty
  records + `configuration_required`; the absent-from-`auto`
  assertion inspects every produced record's provenance
  strategy (never `llm:`-prefixed). That is the strongest
  available proof shape for an absence claim on this ladder:
  provenance is construction-stamped per record, so an
  auto-run llm rung could not hide. The wired async rung is a
  separate entry point (§G), so the pin remains true by
  construction, as documented.

## C. nyx-llm config and HTTP contract

- **Precedence — verified.** `resolve()` (config.rs:222–239)
  picks env over file per key with blank-env falling through to
  file; the unit test asserts env model/key win while provider/
  base_url fill from file, and flat `llm.*` lines parse.
- **Endpoint safety at load — verified.** `validate()`
  (config.rs:84–108) rejects unknown provider ids, zero/over-
  ceiling timeouts, and non-loopback http through
  `validate_endpoint` (:153–171; loopback = localhost/*.localhost
  or IP-literal loopback). Tests pin `invalid_config` for
  off-loopback http and `unknown_provider` kind for a bogus id;
  loopback http (Ollama) validates. `provider_from_config`
  re-validates before constructing, so load-time is the only
  entry.
- **Key hygiene — verified.** Keys resolve only from
  env/file; `describe()` emits scheme+host only (userinfo
  stripped by construction, test asserts neither the key nor
  the URL password substring appears in serialised output,
  `key_present` boolean only). Request types carry no key
  fields and `deny_unknown_fields` rejects them (§E).
- **HTTP contract — verified on the real reqwest path.** The
  loopback stub captures raw request bytes: OpenAI-compat test
  asserts path, bearer header, model, exact text/model, and
  reported usage 48 total; Ollama maps prompt/eval counts to
  16 with `reported`. Error-body test: a 401 body containing
  `sk-secret-token` yields exactly `AuthRejected{401}` with the
  sentinel absent from both Display and Debug renderings —
  non-echo proven. Malformed 200 body → typed
  `malformed_response`. Unreported-usage shape is handled at
  the service layer (§D/E): `Usage::default()`-equivalent
  all-None figures flow to `reported: false` rows.
- **Redirect denial — partial.** `http_client` installs a
  custom policy: ≤3 hops, cross-host → `attempt.error`
  (lib.rs:285–302). Reading is correct, but no stub test serves
  a redirect, so the denial is code-verified only. PHASE3.md
  claims "cross-host redirects denied" without claiming a test
  — accurate, with the wire gap noted in the fixes list.

## D. Budgets

- **Atomic contention, both backends — verified.** Store
  contract `llm_usage_reservation_roundtrip_and_contention`
  (contract.rs:820–894) runs against the backend-parameterised
  harness: two 100-token holds fit a 250 cap, third denied;
  settle-to-70 (adjust −30) and release (−1 call, −100) land at
  exactly (1 call, 70 tokens); reported and unreported rows
  round-trip with exact field asserts (unreported: totals None,
  `reported=false`, estimated retained; ordering by id). The
  live PG run 52542063846 log lists this test `ok` among 12 —
  PostgreSQL verified, not just SQLite. Settle *below* estimate
  is asserted exactly; settle *above* estimate is exercised
  through `adjust_llm_usage` positive deltas in service paths
  but has no exact-over-reserve store assert — asymmetric
  corner, bounded risk.
- **Service-level behaviours — verified in answer.rs tests:**
  unreported keeps the reservation as floor (counters stay
  calls=1/tokens=estimate, ledger row unreported with None
  totals — `reported=false` asserted in the DB row via
  `list_llm_usage`); provider error releases fully (both
  counters 0, no ledger row); budget exhaustion denies the
  second call with typed `BudgetExceeded{budget:"llm_calls"}`
  and the provider counter frozen at 1. Both kinds are live:
  `llm_tokens_per_day` gates the unreported test's agent,
  `llm_calls_per_day` gates exhaustion, and `BudgetStatus`
  (`llm_calls_used`/`llm_tokens_used`) is asserted — no kind is
  silently unlimited.
- **`llm:egress` pre-network denial — verified at the service
  layer on both operations.** Answer: typed `ScopeMissing`,
  fake counter 0, deny audit row attributed to the agent
  (:338–371). llm-extract: typed `AnswerError::Auth`, counter 0
  (:650–672). Audit appends use propagating `audit(...).await?`
  on denial paths in both `answer.rs` (:259–272) and
  `llm_extract.rs` (:46–59) — fail-closed by construction, and
  the Batch 2 E2 test proves the same discipline for denied
  evaluate. **Transport legs:** MCP `answer` delegates to
  `jobs.answer` after principal resolution (nyx-mcp lib.rs:2467ff)
  and REST `answer_handler` authorizes `LLM_EGRESS` before
  delegating (nyx-server lib.rs:3299–3301) — code-traced, but
  no test drives an egress-denied answer through axum/rmcp.
  PHASE3.md claims the counter-0 property without naming a
  surface; accurate as written, with transport coverage the
  honest gap.

## E. Answer fake-provider inventory

PHASE3.md lists 11 scenarios; the file contains those 11 plus
`llm_extract_happy_path_schema_projects_and_records` (Item 4's
test, counted under Item 4 in the doc). Read in full
(answer.rs:173–672); every assertion is content-level:

- **Happy:** citation resolves to the *supplied* snapshot id,
  `[1]` preserved in text, `llm_used`, reported usage 50 in the
  summary **and** in the persisted ledger row (op `answer`),
  audit row carries `"llm_used":true`, provider called once.
- **Off-topic:** answer equals `REFUSAL_TEXT` exactly, `llm_used`
  false, usage None, **calls == 0**. Boundary honesty: the
  ≥⅓ matched-token floor (answer.rs:578) is proven at its
  extremes (zero-overlap refuses; boots answers) — no
  constructed exactly-⅓ or just-below case. Note also the
  floor counts distinct matched *query* tokens against query
  length, so a one-content-token question matches at 1/1.
- **Injection:** prompt captured from the fake; asserts the
  injection substring lies strictly inside the
  `<<<UNTRUSTED_PAGE_CONTENT … source_trust=…>>>` delimiters
  and the shipped answer contains the benign claim, not "gold".
  No-tool-invocation is by construction (completion-only trait,
  result type has no tool fields) and the test comment says so.
- **Bogus citation:** `[99]` stripped from output, valid `[1]`
  kept, `citations_dropped == 1` surfaced on the result (not
  merely logged).
- **Foreign snapshot:** typed `NotFound`, zero calls —
  indistinguishable-from-absent as designed.
- **Provider error:** typed `Provider` error, counters 0, no
  ledger row.
- **Multi-chunk:** 13-paragraph page; citation anchor asserted
  `chunk-…@start-end` shaped and the zebra paragraph present in
  the captured prompt. Offset *shape* is proven; decoding the
  anchor back to the exact source span is not asserted — the
  span invariant itself is proven at the chunk layer (§F).
- **Key-in-request:** real serde parse rejection of `api_key`,
  `provider`, and `model` fields against `AnswerRequest`
  (`deny_unknown_fields`, iface lib.rs:1664) — construction,
  not a runtime check that could be bypassed.

## F. Chunking (FR-18)

`chunk_text` is a pure function with exact-slice construction:
packed chunks are literally `source_chars[first.start..last.end]`
(chunk.rs:191–193), so the span invariant
(`end−start == text.chars().count()`, asserted per chunk in
tests) holds by construction, not by bookkeeping. Tests prove:
double-run equality (full `Vec<TextChunk>` equality),
heading governance before/after a heading block, oversized
paragraph splitting at whitespace within the token cap with
word-count preservation, empty→empty. The docstring and
PHASE3.md agree on the disposition: token-window +
structure-aware shipped; **embedding stage deferred** (FR-18
words it BYO-optional; no local path without new deps);
**link compaction not shipped** (recorded residual, prompt
chunks carry URL+text as-is). BM25 is real retrieval code
(answer.rs:158–184, k1=1.5/b=0.75, deterministic tie-break
score→snapshot→index) exercised end-to-end by the multi-chunk
and refusal tests; there is no direct unit test of
`bm25_scores` in isolation — acceptable given end-to-end proof,
noted for completeness.

## G. `llm:` rung

`extract_record_llm` (lib.rs:2501–2638) read in full:

- **Projection:** `llm_reply_record` iterates schema fields
  only, coerces per schema, drops every non-schema key — the
  happy test's fake emits `"invented":"nope"` and the record
  asserts its absence; required-field presence is enforced
  post-projection, else repairable failure.
- **Repair-once:** garbage→valid succeeds in exactly 2 calls
  with aggregated usage (15+15=30 asserted); garbage→invalid
  fails typed `strategy_failed` ("invalid after repair") with
  **calls == 2** asserted — precisely one repair round, on
  both the success and failure branches. Provider error on
  either attempt is typed by kind with `provider_error` set so
  callers don't parse validation strings.
- **Provenance:** `strategy == "llm:fake"`, `model ==
  "fake-model"`, `recipe_hash == None` all asserted; determinism
  is explicitly disclaimed in code docs (:2499–2500) and no
  determinism field/assert exists for this rung.
- **Absent from auto:** sync-ladder pin (§B) plus
  `llm_rung_absent_from_auto_suite_path` asserting no record
  attributes to `llm:` and `model` is None.
- **Unwired paths honest — code-traced per path:** jobs
  `scrape.rs` extraction calls sync `extract_record` only
  (:294–299); session extract calls sync `extract_record`
  (nyx-session lib.rs:2813), so `llm:` there lands on the
  pinned `configuration_required` validation; CLI extract
  intercepts `llm:` before dispatch with an honest exit-3
  message (main.rs:1242–1245); reprocess rejects non-
  deterministic strategies up front (reprocess.rs:86–91).
  Only MCP/REST sync extract branch to the billed helper
  (nyx-mcp:1603–1612, nyx-server:1686–1715). PHASE3 residual
  (a) describes this accurately.

## H. Surfaces

- **MCP:** `answer` is the real service behind principal
  resolution (lib.rs:2467–2491); `search` is the untouched
  advertised 503 stub (:2497–2515, scope check then
  `ConfigurationRequired`). **Diff check:** `mcp_surface.rs`
  has *zero* changes in `77452bb..5e90f45` — nothing was edited,
  hence nothing weakened; the pre-existing
  `config_required_tools_advertise_honestly` test (agent holds
  `llm:egress`) now exercises answer's unconfigured-host path
  through the real handler and still asserts
  `configuration_required` for answer *and* search.
- **REST:** `POST /v1/answer` authorizes `LLM_EGRESS` before
  the service call (lib.rs:3299), maps foreign refs to 404
  `not_found` distinctly from other errors (:3306–3322), and
  is operationId-documented in OpenAPI. No dedicated REST
  answer test exists (§D transport gap).
- **CLI:** `nyx answer` arm exists (question positional,
  `--snapshot/--url/--dataset/--json`); **no key/provider/model
  arguments anywhere in its definition** (main.rs:211–231) —
  configuration resolves only via env/file inside nyx-llm.
  Unconfigured exits honestly per the arm's doc.
- **doctor:** `llm_doctor_line` renders only the key-free
  `LlmConfigDescription` (provider, scheme+host, model,
  `key_present` yes/no) — read in full (cli lib.rs:925–941);
  `describe()` never carries the key (unit-pinned, §C). No
  token material can appear in either text or JSON doctor
  output by construction.
- **Gen harvest (`e14b72b`):** 592 insertions, **2 deletions** —
  both are the description strings the commit message discloses
  (answer description rewritten with the deny_unknown_fields
  rationale; "Optional source URL." → corpus-resolved wording).
  OpenAPI +276 (answer route, AnswerRequest/Result/Citation/
  LlmUsageSummary, additive Budget `llm_*` fields,
  Provenance.model), mcp-tools +39/−2, TS schema +221, models
  +41, lock +17 (nyx-llm edges only). "Additive" is accurate
  modulo the two disclosed description replacements.

## I. Docs integrity

- **Per-item outcomes match git log:** a750fa0 (E1/E2), 6941767
  (test fix), fdb1ccb (llm crate), 765f593 (fmt), 843d8e2 (v10),
  25a84d6 (answer+chunking), f130b5c (llm: rung), c823b2f (manual
  JSON), f5b03d3 (CLI/doctor), 537251b (README), e14b72b
  (harvest), 09f90d7/6796a61 (store guards) — each with the
  claimed subject.
- **Residuals complete:** (a) llm: async unwired, (b) Anthropic
  deferred-as-unknown-provider, (c) no live smoke, (d) FR-18
  deferrals, (e) url-corpus-only, (f) repair-failure usage
  unrecorded, (g) Batch 3 carry-overs (incl. the still-unpinned
  halved-confidence test), (h) R1/R5/R7/R9/R10/R11 unchanged —
  all present; nothing from the backend list dropped.
- **F1 suite untouched:** `git log 11834fb..5e90f45 --
  bench/corpora/f1-suite/` is empty.
- **Batch 3 rows untouched:** the `77452bb..5e90f45` PHASE3.md
  diff deletes exactly one line — Batch 4's own `_Not started._`.
- **Batches 5–6** `_Not started._`; exit `_Not declared._`; the
  exit-evidence skeleton remains empty. No exit language in
  Batch 4 text.
- **Push arithmetic exact** (§A) — the first batch whose stated
  totals reconcile with a commit count.

## Smallest remaining fixes (none blocking)

1. Wire test for cross-host redirect denial against a
   redirecting loopback stub (policy is code-correct, unproven
   on the wire).
2. Transport-level `llm:egress` denial tests for REST
   `/v1/answer` and MCP `answer` (service layer proven; axum/
   rmcp legs delegate tested code).
3. Refusal-floor boundary case (exactly ≥⅓ vs just-below) and
   a settle-*upward* exact-counter store assert.
4. (Record-keeping) 52543155727's success is now confirmed;
   no doc change needed.

**QA position: Batch 4 evidence is accurate and clears Batch 5
entry on the technical gate.** The budget discipline is proven
where it claims to live (atomic store reservation both
backends, settle/release arithmetic, counter-0 denials), the
answer inventory asserts content-level outcomes including the
zero-call refusal, and every surface keeps keys off its wire
while honestly 503-ing where unconfigured. The security delta
(`security-batch4-delta.md`, verdict YES) is the other half of
the entry gate, as PHASE3.md itself frames it.
