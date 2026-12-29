# Phase 3 Batch 3 delta security review — ladder, recipes, frozen F1 suite

- **HEAD reviewed:** `77452bb3ea3f1530b41553ecc37f455f5e547d1f`
- **Commits:** `6c22093` (C1/C2), `c24458a` (ladder/learner/plugin),
  `0783eca` (v9 store), `11834fb` (freeze), `c53d77a` (harness),
  `3f20e87`/`454fec1` (surfaces), `a230273` (pre-freeze alias).
- **Date:** 29 December 2026. Read-only review.
- **CI verified via `gh`:** Rust `52522808388@77452bb` ✓ ·
  bench-exit `52518944832@c53d77a` ✓ (f1-suite job; 1.0 micro, invented 0) ·
  store-contract `52520212941@454fec1` ✓.

## Verdicts per area

| Area | Verdict |
|---|---|
| 1. C1 KDF floors | **Closed** |
| 2. C2 recovery re-check | **Closed** |
| 3. Recipe trust boundary | **Partially closed** |
| 4. Learner safety | **Closed** (bounded residuals noted) |
| 5. Semantic rung integrity | **Partially closed** |
| 6. Plugin slot | **Closed** |
| 7. Suite/harness integrity | **Closed** |
| 8. Determinism as security property | **Closed** |
| 9. Regressions / gen diffs | **Closed** |

**FINAL: YES — Batch 3 security sign-off; Batch 4 entry clears.** Batch 4
(LLM egress + `answer`) inherits the gates listed in §10 — in particular
`llm:` is today an honest `configuration_required`, and nothing in Batch 3
widens egress. Residuals accepted are in §10; the only items worth fixing
*before* Batch 4 touches egress are noted there.

---

## 1. C1 KDF floors — Closed

Every read path validates: `load_header` pins `algo == "argon2id"` and
bounds m/t/p against floors (64MiB/t3/p2) and ceilings (1GiB/t16/p8),
rejecting typed `InvalidHeader` *before* derivation (`nyx-vault`
constants + `kdf_bounds_reason`, diff `6c22093`). `derive_kek` re-checks
defence-in-depth, so `initialise`/`rotate_passphrase` cannot write a
below-floor header either. No other reader of `vault_meta` exists that
derives keys except via `load_header` (unlock/rotate/lease all funnel
through it); describe/list paths never take the header into a derivation
at all. Tests exercise real header tampering (below-floor m and t/p,
inflated m, wrong algo; legitimate header still opens; refused rotation
leaves header byte-identical; below-floor initialise writes nothing) —
genuine, not mock-level.

## 2. C2 recovery re-check — Closed

`verify_profile_restore` (live attenuated `profile:mount` grant incl.
the profile-id constraint, plus live ACL re-read, denied fail-closed
audited as `session.profile.mount`) is enforced *inside*
`import_profile_into`, before `load_profile_state` is even called —
so both restore paths (create/mount and `recover_session`) pass
through it, and no other caller of storage-state import exists
(grep: two call sites, both through the helper). `recover_session`
additionally re-reads the live principal first (revoked ⇒ audited
`session.recover` deny, no driver launched). No cookies are imported
before checks on any path: import is the last step after verification,
and a failed import closes the driver and fails the row. The
revoked-during-downtime test is genuine: grant revoked via the store
while crashed ⇒ typed `ScopeMissing`, driver count unchanged (nothing
launched), deny audit row with `restore_grant_missing_or_revoked`,
then a positive control re-issuing the grant recovers *and the new
driver demonstrably receives cookies+localStorage* — the counters
would have caught a leak. (One nuance: the re-issue in the test writes
the grant row directly via the store, which is exactly the state a
revocation-then-regrant produces; fine.)

## 3. Recipe trust boundary — Partially closed

Held gates: strategy allowlist enforced at store write
(`validate_recipe_artefact_json`, `nyx-store:567-640`), at typed parse
(`parse_recipe_json`: forbidden-key sweep → `deny_unknown_fields` →
`validate_recipe`, `nyx-extract:1863-1871`), and again at runtime
application. Hash pin: `compute_recipe_hash` hashes the **canonical
re-serialisation** (keys sorted at every level, `BTreeMap` fields,
excl. `recipe_id`/`recipe_hash`) — two byte-different serialisations
of the same artefact hash identically, and any content tamper breaks
the pin; row↔artefact id/hash agreement checked at write. That is the
correct design for the malleability attack. Selector sanity caps
length (1024) and rejects `javascript:`/`<script`/`evaluate(` substrings.
REST list is describe-only; GET re-validates via `parse_recipe_json`
before returning anything (`nyx-server:1087-1157`). No POST/import
route exists (routes are two GETs, `:3370-3371`); CLI has no import
command. Recipes are store-wide readable by any `extract`-scoped
principal and contain selectors/hashes only — no secrets, no values;
same accepted metadata boundary as datasets (Batch 2 §2 disposition).

Attack residuals (why Partial, all Low):

- **Duplicate JSON keys:** `serde_json` is last-wins. A payload like
  `{"strategy":"css",…,"strategy":"plugin:x"}` parses to the last
  value in *both* the raw sweep struct and the typed parse, so no
  disagreement between validator and applier is possible within this
  codebase — but an external consumer using a first-wins parser on an
  *exported* file could disagree. Exports come from
  `recipe_to_json` (struct-serialised, duplicates unrepresentable),
  so the seam is theoretical. Note only.
- **Confusable keys:** forbidden sweep lowercases ASCII via
  `to_lowercase()` (Unicode-aware) but does not NFKC-normalise —
  `scrіpt` (Cyrillic і) sails past the sweep *and* past
  `deny_unknown_fields`? No: serde matches field names exactly, so a
  confusable key is an *unknown* field and denied. The sweep is
  defence-in-depth for nested payloads; the typed parse is the wall.
  Held.
- **Selector injection:** CSS/XPath locators are evaluated by
  `scraper`/`eval_xpath` against the in-memory DOM — never executed
  as JS, no page-context breakout exists in the extract pipeline.
  A crafted selector can time-oracle (pathological XPath backtracking
  is bounded by html5ever DOM size; per-call cost is CPU only) or
  extract unintended *page* text into a field — which is extraction’s
  job, and the caller chose the recipe. No exfiltration channel
  beyond the record itself.
- **Oversized artefacts:** no explicit artefact-size cap in
  `parse_recipe_json` (selector is capped at 1024 chars/field, fields
  map is unbounded in count). A store row is operator-supplied via
  `recipe learn` (local owner) — corpus is local-first; add a total-
  bytes cap when an import surface ever lands (F-1 gate makes this
  non-urgent). `recipe_export_cli` writes to a caller-chosen `--out`
  path (`nyx-cli:2646-2656`) — operator’s own filesystem choice, no
  traversal semantics (path is used verbatim, not joined with ids).

## 4. Learner safety — Closed

Parsing is `Html::parse_document` (html5ever) — no custom XML, no
entity-expansion surface beyond the browser-grade parser. Induction
is bounded by construction: snapshots sorted/deduped canonically
(`learn_recipe`, `nyx-extract:~2000-2140`), ≥50% support threshold,
candidate validation by re-selection per supporting snapshot.
Worst-case cost is O(snapshots × fields × candidates × DOM) with
candidates capped by `selector_candidates_for`’s fixed ladder — a
hostile snapshot set could make learning slow (CPU) but the inputs
are caller-chosen local files (CLI `recipe learn` reads named files,
`nyx-cli:2587-2600`); no remote trigger exists. Determinism:
`BTreeMap`/`BTreeSet` throughout (zero `HashMap` in the crate),
sorted field processing, key-sorted JSON-LD traversal — no iteration-
order dependence found.

## 5. Semantic rung integrity — Partially closed

Page-controlled labels/microdata can steer extraction — that is the
rung’s purpose, and wrong-field extraction is bounded by schema
projection and coercion (invented fields impossible: only schema
fields are ever emitted, `claim_semantic_hits` resolves in a pinned
total order). The credential-adjacent question: `candidate_value_text`
returns the `value` attribute for `<input>` elements
(`nyx-extract:1010-1016`) and the semantic rung’s label-for rule reads
the *labelled control’s* value — a page with
`<label for=p>Password:</label><input id=p type=password value=…>`
(attacker-authored page, e.g. a phishing clone) *can* place the
input’s value into a schema field named like a credential **if the
caller’s schema asks for such a field**. That is extraction doing its
job on hostile data into a caller-declared field; the value then
flows as `untrusted_web_content` data, never as authority. But it is
stored in dataset payloads/AuditAdjacent surfaces like any extracted
text, and a *password-type input’s* value attribute is exactly the
kind of thing that should never be harvestable by a label trick.
Severity **Low-Medium**: recommend excluding `type=password` inputs
(and generally password-typed controls) from `candidate_value_text`
in the semantic/heuristic paths. This is the one semantic-rung fix
worth landing before Batch 4 (LLM prompts must never be fed
credential-shaped extractions either).

## 6. Plugin slot — Closed

Registry is compile-time only: `StrategySlotRegistry` (BTreeMap) with
`register(&mut self)` callable solely from host Rust code; grep finds
**zero** callers outside tests — no CLI/env/config/surface registration
path exists, so “code loading by config” is unrepresentable today.
Unregistered `plugin:<id>` ⇒ typed `configuration_required`, empty
records, never silent success (`nyx-extract:2504-2518`); registered
slots are projected onto schema fields only — extra keys from a slot
are dropped in `extract_with_slot` (`:2312-2335`), so invented fields
cannot enter records through the slot either. `llm:` remains honest
`configuration_required` (§10).

## 7. Suite/harness integrity — Closed

Freeze `11834fb` (14:12:37) precedes harness `c53d77a` (14:12:44) and
the first scoring dispatches (bench-exit `52518944832` at `c53d77a`,
plus the Rust-test assertion). Harness enforces, in code: `f1-definition-v1`
declaration equality, exactly-60 targets, per-page sha256 drift checks
for targets *and* training pages before scoring, train/eval
disjointness by id **and** path (`f1suite.rs:139-221`). Gold values are
authored as source data in `generate_suite.py` (same literals render
the pages; header states never derived from extractor output) —
independent by construction. `bench-exit.yml` is dispatch-only,
`permissions: contents: read` (`:38-39`), artefact upload only, no
write secrets. Honest bound already in PHASE3: hand-authored labelled
fixtures, criterion-1 discharge is Batch 6 arbitration — the 1.0 is
quoted nowhere as wild-web performance.

## 8. Determinism as a security property — Closed

No clock/RNG/env dependence anywhere in the extract crate (grep:
`SystemTime`/`thread_rng`/`rand` — zero hits). Pipeline bumped to
`0.3.0` with the ladder changes (`nyx-extract:40`) — breaking-change
honesty ✓. Double-run equality in the harness covers produced records
*and* the recipe-hash set (`f1suite.rs:237-246`).

## 9. Regressions — Closed

Gen diffs are additive only: `recipe_hash` field on `Provenance`
(`7e38450`: lock + OpenAPI/SDK additive) and two recipe GET routes
(`6b73016`: openapi + TS schema only). `mcp-tools.json` unchanged —
verified no new MCP tools (extraction surface unchanged). No import
API anywhere (grep: no `recipe import` command, no POST recipes route).
Dep-direction green in CI (`52522808388` lint job): `nyx-extract`’s
new edges (serde/sha2/plugin-api) are the sanctioned §8.1 set.

## 10. Final statement and residuals

**YES — Batch 3 security sign-off; Batch 4 entry clears.** Batch 4
inherits as entry conditions (not Batch 3 regressions): (a) `llm:`
egress only behind `llm:egress` + token budgets, provider-reported
usage authoritative (the R2 lesson), keys never logged; (b) page
content in prompts stays `untrusted_web_content` data, never tool
authority — the Batch 1/2 gates already enforce this shape; (c) the
semantic password-input exclusion (§5) should land before LLM prompts
consume extractions.

Accepted residuals:

1. Recipe artefact has no total-size cap (selector-capped only);
   duplicate-key/confusable-key classes are structurally neutralised
   by typed parse + canonical hash, not by the sweep alone.
2. Semantic rung can harvest `<input value>` for labelled controls
   (incl. password-typed) into caller-declared fields — Low-Medium,
   fix named in §5.
3. Recipes store-wide readable by `extract`-scoped principals
   (selectors/hashes only; accepted metadata boundary).
4. Learner CPU cost is caller-bounded (local files only); no remote
   trigger.
5. F1 1.0 is on hand-authored labelled fixtures — criterion-1
   discharge is Batch 6 arbitration, as recorded.
6. Phase 1/2 carried residuals unchanged (UDP containment, plaintext
   webhook secrets, KDF zeroize gaps beyond C1 floors, wal perms).

No must-fix-before-Batch-3-exit items remain open.
