# QA delta verification — Phase 3 Batch 3 close-out (HEAD `77452bb`)

> Scope: F1 freeze integrity, score reproduction from artefact,
> harness honesty (coercion, invented counting, determinism,
> disjointness), learner evidence, recipe store/allowlist, Item 1
> semantic-rung tests, C1/C2 entry-condition tests, run-log and
> doc integrity. Method: hashes recomputed with Python over the
> full manifest (not a sample), artefact `scores.json` downloaded
> and its arithmetic recomputed, scorer/coercion/learner code read
> in full, `gh run view` read-only for 8 cited runs incl. log
> grep for the CI assertion, git-order checks for the freeze.
> No edits, no cargo, no commits.

## Verdicts by item

| Item | Verdict |
|---|---|
| A Freeze integrity (order, definition-in-freeze, sha256s, post-freeze untouched) | **Verified** |
| B Score reproduction (artefact arithmetic + CI assertion ran) | **Verified** |
| C Harness honesty (coercion looseness, invented counting, determinism, disjointness, missing-field) | **Verified** — coercion is in the extractor, scorer equality is strict `serde_json::Value ==` |
| D Learner evidence (byte-identical, held-out, ≥50% support, halved fallback, Document-node fix) | **Verified**, with the fallback-confidence behaviour carrying no direct unit test (§D) |
| E Recipe store/allowlist matrix + v9 fresh/upgrade + PG leg | **Verified** |
| F Semantic rung (labels/table/patterns, double-run, missing-stays-missing, ladder order, spaced-slash) | **Verified** |
| G C1 KDF floors / C2 recovery-denied tests | **Verified** |
| H Run-log integrity (≥8 spot-checks, gen harvests) | **Verified** |
| H Push-count table (14 total; Item 1 group ×7) | **Partially contradicted on arithmetic** — mechanism honest (named root cause per push, full chain enumerable), totals undercount like Batch 2 (§H) |
| I Docs integrity (status complete, F-1 boundary, residuals, Batch 2 untouched, empty exit row) | **Verified** |

## A. Freeze integrity

- **Order — verified by timestamps.** Freeze `11834fb`
  2026-12-29 14:12:37+0200; harness `c53d77a` one minute later
  (14:12:44); bench-exit scoring run 52518944832 dispatched
  afterwards at `c53d77a`. The pre-freeze alias commit `a230273`
  (14:12:26, eleven seconds before the freeze) touches exactly
  one file — `crates/nyx-extract/src/lib.rs`, one line — no
  pages, no gold. Its "pre-freeze" label is accurate, though
  the one-minute adjacency means the alias landed against a
  suite composed in the same working session; the freeze
  manifest/gold/page bytes are what they are regardless of
  authoring order, and nothing post-freeze touches them.
- **Definition frozen in the commit — verified.**
  `git show 11834fb:targets.json` contains `f1_definition:
  "f1-definition-v1"`, `suite_id: nyxbench-f1-suite-v1`,
  frozen_on 2026-12-27, 60 targets (5 classes × 12). HEAD's
  manifest is byte-identical to the freeze commit's.
- **Hashes — all recomputed, all match.** Every one of the 60
  target page sha256s and all 15 training sha256s recompute
  equal to the manifest (Python `hashlib`, full set — no
  sampling). Train/eval disjointness holds on id, path *and*
  sha256 (three independently empty intersections).
- **Post-freeze suite edits — none.** `git log 11834fb..HEAD --
  bench/corpora/f1-suite/` is empty; likewise from `c53d77a`.
  No dated-note gold edits exist because no gold edits exist.
- **Missing-field case is real:** `product-detail-11`'s gold has
  4 fields (53 TP class total = 11×5 + 4) while its schema still
  declares `availability` optionally — the one genuine
  absent-gold-field probe in the suite (§C for how it's scored).

## B. Score reproduction

Artefact `nyxbench-f1-suite-52518944832` downloaded and
recomputed:

- Micro **TP 245 / FP 0 / FN 0**, P=R=F1=1.0; per-class
  53/48/48/48/48 — and the gold field census I computed
  independently from the committed gold files is **exactly**
  53/48/48/48/48 = 245. With FP=FN=0 the TP total is forced to
  equal the gold census, which it does — the arithmetic is
  internally forced, not merely asserted.
- `invented_fields: 0`, `invented_by_target: {}`
  (empty-object-gated at zero), `determinism: true`,
  threshold 0.95, **5 distinct learned recipe hashes** present.
- PHASE3.md's score table reproduces the artefact verbatim
  (micro + all five class rows + macro note).
- **CI assertion actually ran:** run 52522808388 log (ubuntu +
  msrv) contains
  `f1suite::tests::frozen_suite_scores_above_threshold_with_zero_invented
  ... ok` — not skipped. The test (f1suite.rs:397–417) calls the
  same `score_suite` over `default_suite_root()` and asserts
  targets==60, invented==0, determinism, micro ≥ 0.95 — the
  frozen definition in code (`F1_DEFINITION` const asserted
  against the manifest at :150–154), so PR CI gates on the exact
  artefact definition.

## C. Harness honesty (the coercion question)

**The scorer's equality is strict; looseness, such as it is,
lives in the extractor's schema coercion — where it belongs.**
Read in full (f1suite.rs:254–300): TP iff `produced[key] ==
gold[key]` as raw `serde_json::Value` equality. No numeric
tolerance, no string normalisation, no case folding in the
scorer. A value of `12.50` vs gold `12.5` would be unequal as
JSON numbers unless the extractor's coercion already normalised
it — and that coercion (nyx-extract `coerce_text` :240–281) is
the *schema-declared* behaviour frozen by the definition text
("exactly equal post-coercion value"): currency-prefix strip,
comma removal, `f64` parse, lowercase bool, trim. It is the
same coercion the Phase 2 ladder always applied (pre-existing
code, not Batch 3 looseness) and it cannot manufacture a TP
from a *different* number — parsing `"12.50"` to `12.5` is the
semantically correct equality for a numeric field, and gold
values were authored as numbers accordingly. String fields get
trim only. There is no tolerance. A manufactured-TP channel
would require coercion that rounds or truncates — the integer
path rejects non-integral floats rather than rounding them
(:264–268). **No manufacturing channel found.**

- **Invented counting — correct and gated.** Produced keys with
  no gold counterpart are counted per target by name
  (`invented_by_target`), summed into `invented_fields`, and
  the CLI/test gate requires exactly 0. Wrong-value fields count
  FP without counting as invented — the two failure modes are
  distinguished as the definition requires.
- **Missing-availability case — scored correctly.**
  `product-detail-11`: gold omits `availability`; if the
  extractor produced it, it would land in `invented` (FP +
  invented>0 → gate fail); omitting it matches gold exactly
  (no FN, since FN counts only gold-present fields). The
  schema declares it optional, so absence is the honest
  extraction outcome. The suite's perfect score therefore
  includes producing *nothing* for that field — correct under
  the frozen definition, and the one place a reader should
  note the score rewards restraint.
- **Determinism enforced genuinely:** the whole suite runs
  twice (`run_once` ×2, f1suite.rs:235–246) and requires both
  record-map equality *and* canonical-JSON byte equality *and*
  identical recipe-hash sets; any drift flips `determinism`
  false and fails the gate (exit 1 / test assert).
- **Disjointness enforced before scoring, not just documented:**
  definition-string check (:150), exact-60 check (:157),
  train/eval id+path intersection → fatal (:164–173), and
  per-page sha256 drift checks for both training (:181–186)
  and eval pages (:216–221) — all executed inside `score_suite`
  before any extraction. The manifest's own disjointness
  (verified independently in §A) is thus also machine-checked
  on every run.

One residual honesty note: gold was authored by hand from page
content as source data in `generate_suite.py` — the generator
and gold landed in the same freeze commit, so "authored before
extraction" is attested by the PHASE3 text and the a230273
extractor-only adjacency, not independently provable from git.
The page texts I sampled are label-explicit fixtures; gold
values match page text (spot-read during hash census).

## D. Learner evidence

`learner_is_byte_deterministic_and_recipe_applies_to_held_out_page`
(ladder_batch3.rs:56–96) is a real held-out proof: training is
three synthetic template pages; the held-out page ("Delta
Widget") is a fourth, unseen instance constructed in the test —
genuinely outside training inputs (not a suite page; the frozen
suite's own training set is separate and disjointness-checked
per §C). Byte-determinism is asserted three ways: serialised
artefact equality, `recipe_hash` equality, and full `Recipe`
equality; application double-run compares complete record
vectors. Support is asserted as `"…/3"` for every learned field
(predictor ≥50% rule implemented in `learn_recipe`:
`supporting.len() * 2 < total` skips, lib.rs:2063ff) and
learned strategies are asserted `css`-only.

**Mixed-template halved-confidence fallback — implemented,
documented, but without a direct unit test.** The rule exists
in code (first candidate validating on all supporting snapshots
wins at full confidence; otherwise most-common candidate,
ties lexicographic, ×0.5 — lib.rs:2010–2013, :2071ff), and
PHASE3.md discloses it as observed in suite training. No test
in ladder_batch3.rs constructs a mixed-template set and asserts
the halved confidence value. The behaviour is therefore
code-verified but test-unpinned — same class of gap as the
Batch 1 sentinel test, now closed for fills but open here.

**Document-node fix (`b1ca9ed`) — regression covered
indirectly.** The run log records the failing test that exposed
it (52513505103, "learned positional selectors carried a leading
empty segment"), and the learner test above exercises
positional-selector learning end-to-end (its template pages go
through the same candidate generation). There is no test
*named* for the Document-node case, but the learner test would
fail today if the leading-segment bug returned (selector
validation against the held-out page would miss). Acceptable.

## E. Recipe store/allowlist + v9

- **Rejection matrix — present and typed assertions.**
  Extract side (ladder_batch3.rs:99–133 + lib unit test :3331ff):
  tampered hash → err; unknown strategy → err containing
  "allowlist"; `plugin:` strategy → err; script-bearing artefact
  (extra top-level key) → parse err; malformed/empty JSON → err.
  None are `is_ok()`-negations without content — the unknown-
  strategy case pins the allowlist message.
- **Store side** (`recipe_versions_roundtrip_and_allowlist`,
  contract.rs:744–814): valid artefact round-trips exactly
  (create/get/latest/list all asserted equal); `plugin:evil`
  and script-bearing artefacts are rejected at *write* with
  `StoreError::InvalidRequest` and verified absent afterwards
  (`get…is_none()`) — the allowlist lives at the store boundary,
  not only at parse time.
- **v9 fresh + upgrade:** fresh `[1..=9]` asserted on SQLite
  (v0_frontier.rs:42, updated by c898c01-class fix) with all v8
  tables; a dedicated `v8_database_upgrades_to_v9_recipes` test
  exists (v4_platform.rs:386). PG leg: run 52520212941 success
  at `454fec1` (§A) covers the same contract suite on
  Postgres+SeaweedFS incl. `fresh_schema_version_is_current`
  (v8-present-and-maximal → now v9 in the same test's updated
  form) and the recipe roundtrip test.

## F. Item 1 semantic rung

- **`semantic_maps_labels_heading_table_and_patterns`**
  (lib.rs:3258–3288): drives labels (`Price:`/`SKU:`), heading
  title, table category, pattern fields (availability text,
  `4.5 / 5` rating) and asserts exact extracted values,
  `validation == "coerced"`, provenance selector path shape, and
  a genuine second-run comparison (`out.records ==
  again.records` — full record equality, not a status check).
- **`semantic_missing_stays_missing…`** (:3290–3328): required
  field absent everywhere → zero records + `failed: no semantic
  candidate…`; plugin/llm/heuristic-without-recipe each →
  empty records + `configuration_required` in validation.
  Missing-stays-missing is asserted, not assumed.
- **Ladder order:** the pinned precedence is stated in the crate
  doc (:5–9: css→xpath→jsonld→semantic→heuristic→llm:→plugin:)
  and in `extract_record`'s doc (:2357ff: "plugin:/llm: never
  run implicitly in auto"); `auto_ladder_prefers…` proves the
  css-miss→jsonld fallthrough with strategy attribution.
  Auto's full ordering beyond that single hop is code-stated
  rather than exhaustively tested rung-by-rung — acceptable for
  a precedence list whose individual rungs are each tested.
- **Spaced-slash rating (`ef6b480`):** the fix widens
  `match_rating_text` to accept `/` after the numeric token
  (lib.rs:1120); the regression surface is the semantic test's
  `<span>4.5 / 5</span>` fixture asserting `rating == 4.5` — the
  exact input that failed in run 52512582532 per the log. The
  one-line fix has no dedicated named test, but the semantic
  test would fail without it today.

## G. C1/C2 entry-condition tests

- **C1 `kdf_header_floors_reject_downgrade_inflation_and_unknown_algo`**
  (vault.rs:378ff): header is tampered *in the store* across
  four cases (m_cost downgrade, t/p downgrade, 4 GiB inflation,
  unknown `argon2i`), each → `VaultError::InvalidHeader` with
  vault still locked; legitimate header then opens; rotate with
  below-floor params → `InvalidRequest` **and header byte-equal
  afterwards**; initialise below floor → refused with *no header
  written*. All three brief cases present, typed, and the
  restored-header positive control included.
- **C2 `recovery_denied_when_profile_grant_revoked_during_downtime`**
  (vault_profile.rs:878ff): grant revoked *while down* →
  `ScopeMissing` typed error, driver-launch counter frozen
  (no import driver exists to receive anything — strictly
  stronger than a zero-import assert), deny audit row with
  `restore_grant_missing_or_revoked` detail asserted from
  `list_audit`; positive control re-issues the grant and
  recovery demonstrably imports (cookie `tok-123` + localStorage
  present in the new driver). Restore path covered; the mount
  (non-recovery) path with a revoked grant mid-session is
  covered by the Batch 1 revocation test (`session.grant.revoke`
  + per-action re-check), so both paths are proven between the
  two suites.

## H. Run-log integrity and push counts

Spot-checked 8 runs: 52075753766 failure@6c22093 (E0716 era),
52106130806 success@bda8df1, 52516864679 success@b1ca9ed,
52518944832 success@c53d77a, 52522808388 success@77452bb,
52520212941 success@454fec1 — conclusions/SHAs all match the
log's claims, including the final-green attributions. The
intermediate failure chain (compile→clippy→test→gen harvest) is
consistent with the fix-commit sequence in between.

**Gen harvests — verified.** `7e38450`: Cargo.lock +4 lines,
openapi.json +7 (shown to be the additive `recipe_hash` field on
Provenance in OpenAPI + Python model), TS schema +7 — matches
"lock edges + additive recipe_hash". `6b73016`: exactly two
files (openapi.json, TS schema), **zero** mcp-tools.json files —
"mcp-tools.json and Python models unchanged" is exact.

**Push-count arithmetic — partially contradicted, same pattern
as Batch 2.** `c1a3a8b..77452bb` contains **39 commits**. The
claimed 14 pushes enumerates named roots per push (verified in
kind: each named root cause corresponds to a real failure→fix
pair in the log), and "Item 1 group ×7 named roots" for pushes
3–9 is directionally right. But 14 total undercounts by any
convention (several enumerated "pushes" bundle multiple commits,
and the Item 1 CI cascade alone is 7 pushes *on top of* the
initial Item 1 push). As in Batch 2, the mechanism is honest
disclosure with named causes and no oscillation, while the
headline totals are inaccurate. The Batch 2 correction note
(PHASE3.md:1170–1180, appended after my review) shows the team
accepts this class of fix; Batch 3's totals need the same
correction pass.

## I. Docs integrity

- **Batch 3 status complete:** per-item outcomes with commits,
  frozen definition quoted (matches manifest `f1-definition-v1`
  and the harness doc comment), score table = artefact verbatim,
  honest bound paragraph ("hand-authored fixture pages …
  evidences criterion 1 *on the frozen suite as defined*;
  arbitration at Batch 6"), F-1 boundary stated three times
  with **no import API claimed** (export-only roundtrip; grep
  for import claims clean), residuals (recipe-not-wired honest
  `configuration_required` on REST/MCP extract, mixed-template
  fallback, fixtures-not-wild bound) all present in both the
  residual list and the item text.
- **Batch 2 rows untouched:** the full `a70c3f6..HEAD` diff of
  PHASE3.md removes exactly one line — Batch 3's own
  `_Not started._` — everything else is additions.
- **Batches 4–6** `_Not started._`; exit row still
  `_Not declared._`; the exit-evidence table skeleton
  (PHASE3.md:564) still has empty evidence columns — criterion 1
  arbitration correctly deferred to Batch 6, with no exit
  language smuggled into Batch 3 text.

## QA position

**Batch 3 evidence is accurate.** The freeze is genuinely
pre-registered (definition in the freeze commit, hashes
self-consistent, zero post-freeze suite edits), the score
reproduces from the artefact with forced arithmetic, the CI
assertion runs the identical scorer on the identical frozen
definition in every PR, and the harness cannot manufacture TPs
through coercion because its equality is strict and its
coercion is the pre-existing schema-typed extraction behaviour.
Train/eval disjointness is machine-enforced on every run.

**Does the F1 evidence support criterion-1-progress claims as
worded?** Yes — *as worded*. PHASE3.md claims the score
"evidences criterion 1 on the frozen suite as defined" and
defers discharge to Batch 6 arbitration; that is exactly what
245/0/0 on a hand-authored, label-explicit fixture suite proves.
QA concurs with the wording and notes the bound is real: these
pages are template-clean with explicit labels/microdata/JSON-LD,
the gold was authored for them, and the missing-availability
case rewards correct restraint rather than extraction recall.
A reader who took "F1 1.0" as wild-web extraction quality would
be misled — the docs do not invite that reading; arbitration
should not either.

Smallest remaining fixes, none blocking:
1. Correct Batch 3 push-count totals (39 commits in range;
   restate per-convention counts honestly).
2. Add a mixed-template learner test asserting halved
   confidence (the one implemented-but-unpinned behaviour).
3. (Optional) A dedicated spaced-slash rating unit test name
   for traceability, though the semantic test already pins it.
