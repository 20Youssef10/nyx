# QA final verification — Phase 2 exit package (HEAD `2f7b003`)

> Scope: agent-loop pack, MCP-vs-CLI experiment, cross-surface
> contract, U11 scripted smoke, Batch 5 live store contract,
> Batch 8 CLI claims, PHASE2.md Batch 9/exit-evidence accuracy.
> Method: test code read as written (assertions judged, not just
> names), `gh run view` read-only for runs 49675451579 /
> 49676310731 / 49682422506 / 49676318499 / 49644582934 /
> 49655974492 / 49634931299 incl. log greps, rerun artefact
> downloaded, git history checked for formula-freeze ordering.
> No edits, no cargo, no commits.

## Per-criterion QA recommendation

| # | Criterion | Recommendation |
|---|---|---|
| 1 | U11 completed by a non-developer, <10 min, zero terminal | **Unmet** (recorded as such; scripted smoke green is supporting evidence only — this is the owner D4 position and the docs preserve it verbatim) |
| 2 | MCP agent-loop pack green (≥90%, tokens below budget, budget stops runaway) | **Met** |
| 3 | Same job via CLI/REST/MCP/SDK/Studio — identical results, one audit trail | **Met with residual** — CLI/REST/MCP identity proven in one test with content hashes; SDK/Studio legs are doc-linked contract/smoke runs with *different* crawl specs, not a five-way content equality (§C) |

## A. Agent-loop pack (`crates/nyx-mcp/tests/agent_loop.rs`)

One scored test, 10 scenarios, each a fresh harness (temp DB,
provisioned agent principal, duplex rmcp client); failures are
collected per scenario (`run!` macro, :804–835) and the pack
asserts the budget scenario passed (hard gate, :875) and
passed·10 ≥ 9·total (:876–885). Token accounting counts request
JSON + result-text bytes per MCP call (:152–169).

Scenario-by-scenario assertion audit:

| Scenario | Proves its claim? |
|---|---|
| scrape_and_extract_title | Yes — fixture marker in markdown (:301–309) and `x-css: h1` title containing "Home" (:331–333), both via `call_ok` (any error code fails). |
| crawl_small_site_poll_to_completion | Yes — completed state + pages ≥ 2 (:367–372); docs/run show the exact 3. |
| dataset_export_csv_after_crawl | Yes, via documented shortcut — MCP has no artifact-download tool, so artefact bytes are read from the store job event (`:416–443`), then CSV line count = items+1 *and* contains the fixture host (:454–460). The shortcut is disclosed in code and in agent-loop-results.md:27. |
| schedule_create_and_fire | Yes, deterministically without waiting — reads the stored `next_due` and ticks exactly there (:492–516), asserts exactly one firing and completion. Proves scheduler-fire mechanics, not wall-clock cron progression. |
| recall_finds_seeded_page | Adequate smoke, weakest scenario — one seeded page exists in a fresh DB, so any hit is that page; snippet containing the query term "quixotic" is still real content evidence (:558–564). No distractor/ranking assertion exists. |
| webhook_register_with_elicitation_approve | Yes — no error, secret absent from response text, row stored (:594–610). Approve-branch attribution comes from contrast with the deny scenario. |
| **budget_stop_runaway (hard gate)** | **Yes — "no job created" is asserted mechanically:** job count via MCP `job_list` before the denied submit must equal the count after (`:633–655`), denial must be exactly `budget_exceeded`, and the scenario fails if the gate never denies within 4 submit+drain rounds (:668–670). The loop-until-denied design is robust to the estimate formula. |
| scope_deny_principal_create_without_admin | Yes — exact `authz_scope_missing` code (:699–704) plus store lookup proving no principal row (:705–718). |
| elicitation_deny_blocks_mutation | Yes — exact `elicitation_declined` code (:747–752) plus empty webhook list (:753–759). |
| map_links_only | Yes — both `/a` and `/b` link suffixes present (:790–795). |

**Run evidence (49675451579, Rust, success, sha `743d95d`):** the
pack actually ran (not skipped) in *both* the ubuntu and msrv jobs;
log lines `AGENT-LOOP PACK SCORE: 10/10` and per-scenario
`AGENTLOOP … tokens_bytes=…` reproduce agent-loop-results.md §1
**exactly**, including the 6,746-byte total (≈1,686 est. tokens)
and every per-scenario byte count. Roadmap ≥90% target met at
100% with the budget hard gate passing.

## B. MCP-vs-CLI experiment (`bench/harness/src/experiment.rs`)

**Frozen-before-runs — verified by git history.** The suite file
was created in `1717ee7` (2026-12-16 01:01 +0200 = 23:01Z) with
`composite = success·50 + token_efficiency·25 + speed·25` and the
D9 margin rule (`cli >= 0.8*mcp` ⇒ demotion verdict) already in
code (`experiment.rs:85–91, 658–666`). The first run
(49676310731) was dispatched 23:42Z — after creation. The full
diff creation→HEAD touches the formula only in a doc-paragraph
rewrite (`84487a4`); the numeric code path is unchanged. The
claim "frozen in code before the first run" is accurate.

**Both attempts preserved — verified.** Attempt 1 log:
`EXPERIMENT composite mcp=100.00 cli=38.49 (cli/mcp=0.385)`,
verdict line verbatim "MCP advantage ≥20% measured", CLI T3 FAIL
as documented. Rerun 49682422506 (success, sha `6c71f2b`):
`cli=55.09 (0.551)`, same verdict; downloaded artefact
methodology confirms MCP 100.00 / CLI 55.09 *(passed 3/3)* /
verdict verbatim — CLI T3 is ok now (104 bytes, 64 ms). The
original 38.49 measurement remains unsoftened in
agent-loop-results.md §2 with the addendum separately recording
the rerun (:88–122). Verdict wording is consistent across
experiment.rs:660–666, both run logs, agent-loop-results.md:68/117
and PHASE2.md:1675–1692. The documented asymmetries (in-process
MCP vs subprocess-per-task CLI, full `--json` CLI payloads) are
recorded in the results doc (§2 caveats) — measurement-only
framing is honest.

**CLI T3 root-cause fix — verified real.** `59af889` wires
`StateStore::ensure_dataset` into `run_crawl`
(`crates/nyx-crawl/src/driver.rs:718`, before worker appends;
trait default at `nyx-store/src/lib.rs:3994`). Regression test
`direct_crawl_creates_dataset_entity_then_exports`
(`crates/nyx-cli/tests/dataset_entity.rs:86–141`) drives the real
binary as subprocess: crawl `--dataset expd` → asserts
`dataset_items == 3` → `dataset ls` lists the entity → `dataset
export` writes header+3 CSV rows containing the fixture host.
That is a genuine end-to-end pin of the exact failure mode
(entity row missing → export unresolvable), not a mock.

## C. Cross-surface identity

**CLI/REST/MCP technical legs — verified strong**
(`crates/nyx-cli/tests/cross_surface.rs`): CLI leg is a real
subprocess of the built `nyx` binary (`:143–182`, asserts
pages/items == 3 in its JSON); REST leg drives the axum router
in-process with an agent API key (202 assert :263–265, worker
drain, completed assert) **and** asserts a `job.submit` audit row
with matching principal id *and* target job id (:290–308); MCP
leg is a duplex rmcp client with the same audit-attribution
assert (:472–486). Identity is proven by full `BTreeMap`
equality of `url_key → SHA-256(snapshot body)` across legs
(:114–132, :526–527) plus per-leg pages/items/hash-count == 3
(:521–523) — identical URL sets *and* per-URL payload hashes,
not just counts. Run 49675451579 log lines
`CROSSSURFACE cli|rest|mcp http://127.0.0.1:42519/… sha256=…`
reproduce the documented hashes **6a864a48… / 73e92211… /
7db6b802…** exactly for all three legs (the doc table's 46293
port is the ubuntu-job leg's ephemeral port; body hashes are
port-independent and identical).

**SDK/Studio legs — verified as far as they go; residual stands.**
Batch 6 run 49644582934 (`SDKs`, success): log-counted **[ok]
lines = 15 Python / 14 TypeScript**, matching the documented
counts exactly, over a live ephemeral `serve` (scrape snapshot
hash, map links, extract, crawl completion, dataset items,
webhook HMAC verify/reject, embedded lifecycle). Batch 7 run
49655974492 (Studio, success): build+serve smoke and the U11
e2e job green. What these runs do **not** show is *identical
results* against the cross-surface test's crawl: the SDK scripts
use their own crawl specs (dataset items 5 in Python, 10 in TS
per the logs — neither 3, neither hash-compared to REST/MCP),
and the Studio e2e proves form→schedule→export behaviour
without content-hash comparison. The docs state this scope
honestly ("satisfied by doc-linked Batch 6/7 evidence, not
re-run here", agent-loop-results.md:143–150; PHASE2.md:896
table row mirrors it), so there is no overclaim in the record —
but criterion 3's five-surface "identical results" is proven
for three surfaces in one test and supported by contract/smoke
evidence for the other two. Hence met-with-residual, not clean
met. Note also the PHASE2 table at :896 cites Batch 7 run
49653629793 while agent-loop-results.md:164 cites the Batch 7
developer-rehearsal run 49655974492 — both conclusions success
(verified for the latter); the two citations are different runs
for slightly different claims, worth one clarifying word but not
an inaccuracy.

## D. U11

**Verified.** Run 49676318499 (Studio workflow, dispatch at
Batch 9 head `743d95d`): `ui e2e (U11 scripted smoke)` success,
log line `1 passed (1.0m)` (playwright `u11-smoke.spec.ts`:
form-scheduled fixture crawl → CSV export). **Wording preserved
verbatim:** PHASE2.md:894 "Criterion remains UNMET — no real
non-developer run yet (D4)", :1694–1695, and agent-loop-results.md
:160–162 all keep UNMET-pending-real-user with scripted smoke
explicitly "supporting evidence only". No drift toward claiming
criterion 1 met was found anywhere in the exit table or Batch 9
status.

## E. Batch 5 live contract (run 49634931299)

**Verified.** Log: `running 7 tests`, all seven named tests ok
(`blob_dedup_roundtrip`, `frontier_complete_page_atomicity`,
`job_claim_fencing_two_owners`, `monitors_diffs_insert_and_page`,
`principals_crud_revoke_and_audit`, `schedules_fire_once_under_lease`,
`seq_counters_monotonic`), `7 passed` on Postgres+SeaweedFS.
**No weakened live-leg assertions:** `contract.rs` selects the
backend in exactly one place — `harness()` env branching
(:52–105, store constructor + blob constructor); a grep for env
branching finds no other backend conditional in the file, and
all seven test bodies are written once against the uniform
`AnyStore`/`AnyBlobStore` surfaces, so the live run executes the
identical assertions as the SQLite PR variant by construction.
Workflow cron is re-enabled (`store-contract.yml` schedule
Mon 06:17 UTC, comment citing this green run).

## F. Batch 8 CLI spot-checks

- **`--profile` — verified.** Global flag (main.rs:25–30)
  validated before dispatch with `exit(2)` on invalid names
  (:804–813, one resolution path via `NYX_PROFILE`); test
  `profile_flag_and_env_honoured` (`crates/nyx-cli/tests/profile.rs`)
  drives the real binary subprocess per case: env-selected
  profile shows `profiles/work.toml` + `profiles/work/nyx.db`
  defaults, flag-set→env-get round-trips, default config stays
  untouched, `../evil` rejected with the invalid-profile message.
  Minor: the test asserts failure + message, not the numeric
  exit code 2 (code-verified at main.rs:809). Old session-local
  `--profile` now accepted-and-ignored, documented in code
  (main.rs:416–417) and results doc §5.
- **Worker stub — verified honest.** `nyx worker` arms to
  `config_required_exit("cluster worker personality lands in
  Phase 4; use nyx serve…")` (main.rs:2191–2193) with the stub
  labelled in the command doc (main.rs:343); PHASE2.md Batch 8
  records the Phase-4 deferral explicitly. Plan deferral is
  recorded, not disguised as implementation.
- **Schedule wizard — verified honestly documented.** The wizard
  exists (`wizard_schedule`, main.rs:712ff; TTY fallback when
  flags absent :439, :1826) and PHASE2.md's Batch 8 test bullet
  states plainly: "Wizard path untested interactively
  (documented; flags path covered)" — with the flags path
  covered by the schedule add→tick→complete test. No claim of
  wizard coverage exists to contradict.

## G. PHASE2.md Batch 9 / exit-table accuracy

Spot-checked against gh: 49675451579 (Rust success @743d95d —
pack + cross-surface numbers as above), 49676310731 (experiment
38.49 log line), 49682422506 (rerun success, 55.09 artefact),
49676318499 (U11 smoke success, 1 passed), 49644582934 (SDK
15+14 [ok] lines counted), 49634931299 (7/7 contract). All run
ids, conclusions, token totals (6,746 bytes), composites
(38.49 preserved + 55.09 rerun, cli/mcp 0.551) and the three
cross-surface hashes in the Batch 9 status (:1667–1701) and
exit-mapping table (:890–896) match the underlying logs and
artefacts. The one citation nuance is the Batch 7 Studio run id
(49653629793 in the table vs 49655974492 in results §4 — both
green, different legs; §C). No exit declaration is made in
PHASE2.md ("exit arbitration pending"), consistent with the
evidence state.

## Smallest remaining fixes

1. **Criterion 3 residual (only substantive one):** either add
   SDK/Studio legs to the cross-surface test under identical
   specs with dataset-hash equality, or keep the current
   met-with-residual wording permanently in the exit record.
   Nothing to fix in the three proven legs.
2. **Recall scenario:** seed a distractor page to make the
   recall assertion non-trivial (currently single-document).
3. **Profile test:** assert numeric exit code 2 for invalid
   names (one-line addition; behaviour already correct).
4. **Doc polish:** disambiguate the two Batch 7 run citations
   (49653629793 serve-smoke vs 49655974492 e2e rehearsal) in one
   place.

**Bottom line:** criterion 2 is met on log-verified evidence
with its hard gate genuinely asserted; criterion 3 is met for
CLI/REST/MCP by content-hash identity and supported — not
proven to the same standard — for SDK/Studio; criterion 1
remains unmet by the owner's own D4 disposition, with the
scripted smoke green as supporting evidence and its wording
intact everywhere it matters. QA recommends recording exactly
that, and no stronger, at exit arbitration.
