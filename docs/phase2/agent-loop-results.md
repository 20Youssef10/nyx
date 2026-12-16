# Phase 2 Batch 9 — agent-loop pack, MCP-vs-CLI experiment, cross-surface evidence

Dated 15–16 Dec 2026. All runs are GitHub Actions (cloud verification
only; no local cargo). This document collects evidence; it does not
declare Phase 2 exit — exit arbitration belongs to the user after
QA/security review.

## 1. MCP agent-loop scored pack

Pack: `crates/nyx-mcp/tests/agent_loop.rs` — one scored test
(`agent_loop_pack`), 10 deterministic scenarios over an in-process
duplex MCP client and a loopback fixture site, each under a
provisioned agent principal with scoped grants and budgets.
Scoring, frozen before the first run: pack score = passed/total;
per-scenario tokens = (tool-request JSON bytes + tool-result text
bytes) over the scenario's MCP calls, reported as bytes/4
(estimated tokens). The budget-stop scenario is a hard gate.

Run: [49675451579](https://github.com/20Youssef10/nyx/actions/runs/49675451579)
(Rust, HEAD `743d95d`) — **10/10 passed (100%)**, above the ≥90%
roadmap target. Token total 6,746 bytes ≈ 1,686 est. tokens.

| Scenario | Result | Tokens (bytes) | Est. tokens | Note |
|---|---|---|---|---|
| scrape_and_extract_title | ok | 1,007 | 251.8 | title extracted |
| crawl_small_site_poll_to_completion | ok | 824 | 206.0 | pages=3 |
| dataset_export_csv_after_crawl | ok | 689 | 172.2 | CSV rows=3 (artefact read via store shortcut: MCP has no artifact-download tool) |
| schedule_create_and_fire | ok | 667 | 166.8 | schedule fired via tick + completed |
| recall_finds_seeded_page | ok | 989 | 247.2 | 1 hit |
| webhook_register_with_elicitation_approve | ok | 231 | 57.8 | registered via elicitation approve; secret never echoed |
| budget_stop_runaway | ok | 1,606 | 401.5 | **hard gate**: `budget_exceeded` held, denied submit created no job |
| scope_deny_principal_create_without_admin | ok | 240 | 60.0 | `authz_scope_missing` before the gate; nothing created |
| elicitation_deny_blocks_mutation | ok | 353 | 88.2 | `elicitation_declined`; no webhook row stored |
| map_links_only | ok | 140 | 35.0 | 2 links |

## 2. MCP-vs-CLI experiment (owner decision D9)

Suite: `bench/harness/src/experiment.rs` (`nyx-bench agent-experiment`),
job in `.github/workflows/bench.yml` (dispatch + weekly Mon 06:29 UTC;
not PR CI). The composite formula was frozen in code **before** the
first run and was not changed afterwards:

`composite = success_rate*50 + token_efficiency*25 + speed*25`, with
`token_efficiency = clamp(min_tokens / tokens_surface, 0, 1)` and
`speed = clamp(min_time / time_surface, 0, 1)` (minima over the two
surfaces); tokens counted as bytes/4 per surface (MCP: request JSON +
result text; CLI: subprocess stdout+stderr). Tasks T1–T3 (scrape+
extract, crawl+count, export CSV rows) run on identical fixture data
with a fresh store per surface. Margin rule (D9): if
`cli >= 0.8 * mcp`, the recorded verdict is "MCP wedge not proven by
this experiment — D9 demotion applies"; otherwise "MCP advantage
≥20% measured". Measurement only: no product behaviour was changed
based on the outcome.

Run: [49676310731](https://github.com/20Youssef10/nyx/actions/runs/49676310731)
(bench, agent-experiment job, HEAD `743d95d`).

| Surface | Task | Result | Tokens (bytes) | Time (ms) |
|---|---|---|---|---|
| MCP | T1 scrape+extract | ok | 1,005 | 9 |
| MCP | T2 crawl+count | ok | 803 | 14 |
| MCP | T3 export csv rows | ok | 236 | 2 |
| CLI | T1 scrape+extract | ok | 9,735 | 5,520 |
| CLI | T2 crawl+count | ok | 280 | 2,124 |
| CLI | T3 export csv rows | FAIL | 51 | 4 |

Composites: **MCP 100.00, CLI 38.49** (cli/mcp = 0.385).
Recorded verdict, verbatim: **"MCP advantage ≥20% measured"**.

CLI T3 failure root cause (diagnosed from source after the run; the
run itself was not re-measured or re-tuned): the embedded CLI crawl
driver appends dataset items but never creates the dataset *entity*
row — only the JobService submit/tick paths do that — so the
follow-up `nyx dataset export exp` fails with `dataset 'exp' not
found` (~51 bytes of stderr, exit before any job runs). This is a
genuine minor product gap (embedded crawl → CLI dataset export is
broken end-to-end; Batch 8 CLI export tests seeded datasets through
JobService, so the gap was not covered). Recorded as a finding for
post-Phase-2 addressing; per the measurement-only rule no product
change was made in Batch 9 on account of this outcome.

Caveats, recorded honestly: CLI wall-clock includes a fresh
subprocess spawn per task (the surface as defined), while MCP runs
in-process; CLI token counts include full `--json` crawl payloads.
The composite weights were pre-registered, so these asymmetries are
part of the measurement, not adjustments to it.

### Addendum (16 Dec 2026): CLI export bug fixed, experiment rerun

The CLI T3 failure above was root-caused and fixed as a product bug
(not a measurement change): `run_crawl`
(`crates/nyx-crawl/src/driver.rs`) now calls the new
`StateStore::ensure_dataset` (default trait method over the
idempotent `create_dataset` on SQLite and Postgres) after resolving
the dataset name and before any worker appends — commit `59af889`.
Regression coverage: `direct_crawl_creates_dataset_entity_then_exports`
(`crates/nyx-cli/tests/dataset_entity.rs`: crawl `--dataset` →
`dataset ls` lists it → `dataset export` writes header+3 CSV rows),
plus idempotency assertions in the store contract suite. Rust CI
49680499145 green (one MSRV `Store(Busy)` flake on first attempt,
green on `--failed` rerun).

The agent-experiment was then rerun unchanged (same frozen formula,
tasks and thresholds) at HEAD `6c71f2b` (fix `59af889` + one unrelated
brand commit): [49682422506](https://github.com/20Youssef10/nyx/actions/runs/49682422506).

| Surface | Task | Result | Tokens (bytes) | Time (ms) |
|---|---|---|---|---|
| MCP | T1 scrape+extract | ok | 1,005 | 11 |
| MCP | T2 crawl+count | ok | 803 | 17 |
| MCP | T3 export csv rows | ok | 236 | 3 |
| CLI | T1 scrape+extract | ok | 9,735 | 15,619 |
| CLI | T2 crawl+count | ok | 281 | 2,128 |
| CLI | T3 export csv rows | **ok** | 104 | 64 |

Composites: **MCP 100.00, CLI 55.09** (cli/mcp = 0.551), up from
38.49 with the export leg fixed. Recomputed verdict, verbatim:
**"MCP advantage ≥20% measured"** — unchanged, because the remaining
gap is token volume and subprocess wall-clock, not task success.
The D9 conclusion therefore stands on both measurements; the
original 38.49 figure above is preserved unsoftened as the
pre-fix measurement.

## 3. Cross-surface contract test (exit criterion 3, technical legs)

Test: `crates/nyx-cli/tests/cross_surface.rs`
(`cross_surface_identical_outcomes`). Same fixture/spec driven via
CLI subprocess (embedded synchronous crawl), REST oneshot (axum
router in-process, agent API key), and MCP duplex (agent principal).
Run: [49675451579](https://github.com/20Youssef10/nyx/actions/runs/49675451579)
(Rust, HEAD `743d95d`).

All three legs: identical URL set `{base}/`, `{base}/a`,
`{base}/b`; terminal stats pages=3, dataset items=3; per-URL
snapshot payload SHA-256 identical across surfaces:

| URL (ephemeral port in that run) | SHA-256 of snapshot body |
|---|---|
| `http://127.0.0.1:46293/` | `6a864a48a980c9f3b05be72deec22093485fbecc33319e7a95b8b1f6112bf2b6` |
| `http://127.0.0.1:46293/a` | `73e9221124920391ebf7f364d21552a564899508232e7412ed89dbdedc214418` |
| `http://127.0.0.1:46293/b` | `7db6b8026c0da3927489c6437f2fabd38dd24bd447b08d1eeb80b443ef18ec80` |

REST and MCP legs assert `job.submit` audit rows attributed to their
agent principals (target = the crawl job id). SDK and Studio legs
are satisfied by doc-linked Batch 6/7 evidence, not re-run here:
Batch 6 live SDK contract
[49644582934](https://github.com/20Youssef10/nyx/actions/runs/49644582934)
(Python 15 checks, TS 14 checks against ephemeral `serve`), Batch 7
Studio build+serve smoke
[49653629793](https://github.com/20Youssef10/nyx/actions/runs/49653629793).

## 4. U11 (exit criterion 1)

Single dispatch at the Batch 9 code head
(`743d95d`): [49676318499](https://github.com/20Youssef10/nyx/actions/runs/49676318499)
— `ui e2e (U11 scripted smoke)` job success, Playwright
`u11-smoke.spec.ts` 1 passed (1.0m): schedule a crawl of the fixture
site from the Studio form, then export CSV. No rerun was needed.

This is scripted-smoke supporting evidence only. The U11 criterion —
completed by a **non-developer**, < 10 min, zero terminal — remains
**UNMET** pending a real non-developer run (owner decision D4).
Batch 7 developer rehearsal evidence:
[49655974492](https://github.com/20Youssef10/nyx/actions/runs/49655974492).

## 5. `--profile` residual (Batch 8 → Batch 9)

Implemented in this batch (≤1 push after assessment): global
`--profile <name>` (component `d7e0224`), `NYX_PROFILE` as the
default, config file `~/.nyx/profiles/<name>.toml` honoured by
`config get|set|profile`, db default `~/.nyx/profiles/<name>/nyx.db`;
invalid names exit 2. The Phase-3 session stub's old local
`--profile` was removed — the global flag is accepted and ignored
there, stub behaviour unchanged. Test
`profile_flag_and_env_honoured` (`crates/nyx-cli/tests/profile.rs`,
subprocess + temp HOME) green in run 49675451579.
