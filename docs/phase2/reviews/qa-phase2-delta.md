# QA delta verification — Phase 2 hardening batch (HEAD `c00d2ba`)

> Scope: items A–F from the delta brief against commits
> `820dd8b`…`c00d2ba` (corpus scoping, budget reservations, audit
> completeness, implicit-owner gate, export hardening, four-way
> cross-surface leg, recall distractor, store-contract live leg).
> Method: test code read as written, `gh run view` read-only for
> runs 49704055192 / 49704891945 / 49653629793 including log greps.
> No edits, no cargo, no commits.

## Verdicts by item

| Item | Verdict |
|---|---|
| A Four-way cross-surface leg (SDK in-test, hash equality, skip discipline) | **Verified** |
| B Recall distractor + pack rescore (1,488 / 7,245) + budget gate unchanged | **Verified** (numbers log-exact) |
| C Corpus-scoping tests (server A/B/owner, MCP resources, artefact 404) | **Verified** (denial semantics honest, §C) |
| D Budget reservation tests (contract caps both backends, contention/reconcile/release, revoked/over-budget kinds, tick skips) | **Verified** |
| E Export escaped-secret, implicit-owner matrix + real listener, profile exit==2, DB 0600 | **Verified** |
| F Docs (criterion-3 narrowing, Batch 7 labels, criterion-1 UNMET, §6 addendum) | **Verified** (one citation nuance cleared, §F) |

## A. Four-way cross-surface leg (`crates/nyx-cli/tests/cross_surface.rs`)

**Real SDK execution, not a stub.** `sdk_leg` (:503–596) spawns the
actual `nyx` binary as `serve` on a probed free loopback port with
a temp `NYX_DB`, poll-waits `/healthz` over a real socket
(:540–564), then runs `tests/fixtures/sdk_crawl.py` with
`PYTHONPATH=sdks/nyx-python/src`. The script performs the crawl
entirely through the Python SDK (`client.crawl.start(...).wait()`
asserting completed, `datasets.items`), and only the *hash read*
uses the local blob/SQLite files — because no snapshot-download
endpoint exists, a limitation the script docstring states plainly
(sdk_crawl.py:3–10). The returned map is `{url: sha256(body)}`
parsed into the same `BTreeMap` shape as the other legs and
asserted with full map equality `cli.hashes == sdk.hashes`
(cross_surface.rs:634–636) — per-URL SHA-256 identity, not counts
(counts are separately asserted ==3 for every leg, :627–629).

**Skip conditions are narrow and loud.** The leg returns `None`
(→ three-way comparison, still fully asserted) only when python3
is absent, when `import nyx` fails under the SDK PYTHONPATH
(httpx missing), or when serve never becomes healthy — each with
an eprintln. A *failing* SDK crawl is a hard panic with context
(:580–585), never a skip. MSRV-job skip is acceptable and
verified in run 49704055192's log: msrv leg prints
`CROSSSURFACE sdk leg skipped: nyx SDK not importable (httpx
missing?)` while the **ubuntu job of the same run** executes the
leg (httpx installed by the `ed32d86` CI step) and prints
`CROSSSURFACE sdk … sha256=6a864a48…/73e92211…/7db6b802…`
identical to the CLI hashes — the four-way equality genuinely
ran, in the per-push workflow, at `4beffcd` (locked-equivalent
code; HEAD differs only by docs). Minor residual: the probe-bind
port race and null serve stderr are cosmetic.

**PHASE2.md criterion-3 wording — accurate.** The narrowed row
(:896) now reads "CLI/REST/MCP/SDK hash-identical in ONE test …
Studio via e2e run. Residual narrowed and stated: Studio
content-hash identity remains e2e evidence, not in-test." That
is exactly what the code proves. Criterion 3 therefore upgrades
from my prior "met-with-residual (SDK doc-linked)" to
**met-with-Studio-leg-residual**: four of five surfaces are now
hash-identical in a single test.

## B. Recall distractor + pack rescore

**Verified.** `scen_recall` now seeds via an attributed crawl
(sync scrape carries no job attribution under corpus scoping),
asserts the relevant page ranks **first** for "quixotic zephyr"
by URL suffix *and* snippet (:583–593), then asserts the
distractor `/b` ranks first for its own terms "quarterly
ledgers" (:600–613) — proving the first assertion ranked a
multi-page corpus, closing the single-document weakness noted in
my closeout review. Budget hard gate unchanged (pack-level
assert, agent_loop.rs:923–930), as are all other scenarios.

Run 49704055192 logs (both ubuntu and msrv jobs):
`AGENT-LOOP PACK SCORE: 10/10 (tokens≈7245 bytes/4=1811 est.)`,
`AGENTLOOP recall_finds_seeded_page ok tokens_bytes=1488 …
note=relevant-first over distractor corpus`, all other scenario
byte counts unchanged from Batch 9. agent-loop-results.md §6
item 8 (1,488 / 7,245 ≈ 1,811) matches the logs exactly, with
the original §1 table preserved as the pre-distractor scoring.

## C. Corpus-scoping tests

**Server suite** (`crates/nyx-server/tests/corpus_scope.rs`,
one test `corpus_scoped_recall_items_and_artifact`): two agents
crawl two *distinct* fixtures; precondition asserts the snapshot
sets are 3-each and disjoint (:265–266, so cross-denial asserts
cannot pass vacuously through empty corpora). Recall: A finds
its marker only inside its own snapshot set, B's recall for A's
terms is **empty**, symmetric for B's marker, owner (implicit
loopback) sees both (:268–312) — positive and negative controls
in both directions. Dataset items: foreign principal gets
**200 with an empty body**, owner-of-dataset gets exactly 3
lines (:314–341) — the semantics are filter-to-empty, honestly
asserted as such (not dressed up as a 404). Artefact ownership:
submitter downloads (200), foreign download is **404**
NOT_FOUND (:343–376) — the stronger existence-hiding semantics
where the API has a per-object endpoint. No vacuous path: every
denial is paired with a same-shaped positive control.

**MCP suite** (`crates/nyx-mcp/tests/corpus_scope.rs`,
`snapshot_resources_are_corpus_scoped`): A lists and reads its
own `snapshot://` resource (content asserted), B (same scopes,
different principal) does not list it and read errors, a
no-`dataset`-scope principal lists **nothing** and read errors,
owner-kind lists and reads (:233–287). Denial semantics:
listing filtered to empty, read = error (not-found class) —
asserted as `is_err()` without kind-checking, which is the
honest granularity the rmcp surface exposes; combined with the
listing asserts, denial (not mere absence of a listing bug) is
proven.

## D. Budget reservation tests

**Contract (`usage_reservation_caps`, contract.rs:645–681)** —
hold 3-of-5 succeeds; second hold past cap is rejected *and
records nothing* (usage stays exactly (3,1)); release via
negative increment then full-cap hold succeeds; uncapped
dimension always holds. Live PG run 49704891945 lists it among
**9 tests** (the original 7 + `usage_reservation_caps` +
`sqlite_db_file_is_0600`), all ok — the reservation semantics are
verified on Postgres+SeaweedFS, and the test body is the same
backend-parameterised code as SQLite (single `harness()`
construction branch, verified last round).

**Jobs lifecycle (`crates/nyx-jobs/tests/jobs_service.rs`):**
- Contention/reconcile (:333–374): hold 3/5 blocks a second
  3-submit *before execution*; after completion reconciles to
  actuals, 3 still rejects and 2 fits, `pages_used == 5` counting
  held+actual.
- Cancel release (:377–397): hold released visibly (`pages_used`
  0) and the cap fits again.
- Revoked claim (:400–447): outcome is `Failed` with
  `error_kind == "authz_revoked"` **asserted by exact string**
  (:424), job state Failed, dataset count 0, a `failed` job
  event containing `authz_revoked` (:437–443), hold released —
  recorded kind, not merely absence of execution.
- Over-budget claim (:450–485): same shape with exact
  `"budget_exceeded"` (:473) and zero items.
- Tick skips (:488–551): fired set empty **and** audit rows
  `schedule.fire_budget_exceeded` / `schedule.fire_revoked`
  asserted by action+target (:536–547); rejected reservation
  records no usage.

## E. Export / implicit-owner / profile / DB-permissions

- **Escaped-secret export — verified.** Test
  (`crates/nyx-jobs/tests/export.rs:208–227`) seeds payload
  `{"key":"\u006eyx_bbb…}` — raw text contains no `nyx_`
  substring; decode yields the bearer token. Implementation
  scans three layers per item (`nyx-jobs/src/export.rs:209–237`):
  raw URL/payload, `unescape_jsonish` decode, and the parsed
  re-serialisation export would emit; quarantine precedes any
  artefact write (stream→scan→blob order, :245) and the sibling
  plain-secret test asserts no artefact row on the same path.
  The escaped test asserts the exact pattern name
  `nyx_bearer_token`. (Fix commits `af03951`/`4beffcd` show the
  test initially caught a real scan gap — payload now literally
  smuggles `nyx_` only after unescaping, as the brief required.)
- **Implicit-owner matrix — verified comprehensive**
  (`crates/nyx-server/tests/implicit_owner.rs`): clean loopback
  → 200; each of X-Forwarded-For / X-Forwarded-Host / Forwarded
  → 401; evil/missing Host → 401; localhost/[::1]/127.x Host
  spellings → 200; non-loopback ConnectInfo peer → 401;
  no-ConnectInfo (in-process embedding) → trusted 200, documented
  as by-construction; `/healthz` public even with forwarded
  headers; bearer key unaffected behind proxy/foreign Host;
  implicit-owner-off → 401 (:65–206). The **real-listener variant**
  (:209–268) serves via `axum::serve` with genuine socket peers
  and an async raw client: clean → 200, forwarded → 401 — the
  production path, not just injected ConnectInfo.
- **Profile exit code — verified.** `run()` now returns
  `status.code()` (profile.rs:46) and the invalid-name case
  asserts `code == 2` with the invalid-profile message (:90–93),
  matching main.rs:809.
- **DB 0600 — verified.** `sqlite_db_file_is_0600`
  (contract.rs:683–699): `#[cfg(unix)]`, early-returns only on
  the Postgres variant (correct guard — no local file to stat;
  the SQLite leg in PR CI exercises it), asserts
  `mode & 0o777 == 0o600` on the real `contract.db`. It also
  appears (early-returned) in the live PG run's 9-test list.

## F. Docs

- **Criterion-3 narrowing — accurate** (PHASE2.md:896, quoted in
  §A): four-way in-test identity + Studio e2e residual, hashes
  unchanged, run 49704055192 cited correctly.
- **Batch 7 run labels — now correct everywhere.** gh confirms
  49653629793 is the Studio workflow run whose jobs are
  `ui build + serve smoke -> success` and `ui e2e -> skipped`;
  49655974492 is the separate run whose `ui e2e` job succeeded.
  PHASE2.md:896, :1564–1571, :1695–1696 and
  agent-loop-results.md:150–154, :233–234 now label them so
  consistently (the earlier table-vs-results discrepancy is
  resolved, §6 item 10 records the disambiguation).
- **Criterion 1 UNMET wording — intact.** The hardening diff
  does not touch the criterion-1 row; PHASE2.md:894
  ("Criterion remains UNMET — no real non-developer run yet
  (D4)") and agent-loop-results.md §6 header ("criterion 1
  wording unchanged (UNMET, D4)") stand. No drift.
- **§6 addendum accuracy — verified.** Items 1–10 match the code
  and logs cited above (four-way run, recall numbers, store
  contract 49704891945 success, profile exit 2, run-id labels);
  the 55.09 composite and both preserved attempts in §2 remain
  as previously verified; evidence runs 49698428708 /
  49704055192 / 49704891945 / 49704901244 are cited with
  conclusions matching gh (the two spot-checked here directly).

## Final QA position on Phase 2 exit

- **Criterion 1 (U11): scripted-met, real-user-unmet → UNMET.**
  The scripted smoke is green and repeatedly so, but the
  criterion as written requires a non-developer. Exit cannot be
  declared with criterion 1 met; it can only be declared with
  criterion 1 explicitly recorded unmet (owner D4 disposition)
  or redefined by the owner.
- **Criterion 2 (agent-loop): MET.** 10/10 with the budget-stop
  hard gate mechanically asserted, rescored honestly after the
  distractor change (7,245 bytes), log-verified.
- **Criterion 3 (cross-surface): MET-WITH-STUDIO-LEG-RESIDUAL**
  (upgraded from my prior assessment): CLI/REST/MCP/Python-SDK
  are now hash-identical in a single CI test; Studio remains
  e2e-only evidence with no in-test content-hash equality.

Every claim in the hardening batch that I could execute against
code, logs or artefacts checked out, including the two the
batch itself caught en route (export escape-decode gap,
cross-surface httpx skip). The remaining items are the two
recorded residuals — a real non-developer U11 run, and Studio
content-hash identity — plus cosmetic polish. QA signs off on
the evidence package as accurate; the exit declaration itself
must carry criterion 1 as unmet and criterion 3's Studio
residual in its wording.
