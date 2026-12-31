# Nyx — Phase 3 execution plan (Sessions & the agent wedge)

> Phase 3 = "Sessions & the agent wedge" (`docs/planning/06-delivery/roadmap.md`
> §Phase 3): browser sessions, action language, profiles, live view, indexed
> element API; extraction ladder complete (semantic + heuristic + recipes).
> Opened at Phase 2 exit (16 December 2026; exit declared in
> `docs/phase2/PHASE2.md` §Phase 2 exit declaration). This document is the
> execution plan and tracker only — no code, no commits from it. The Phase 3
> design companion is [`architecture.md`](architecture.md) (parallel track);
> this plan cross-links it and does not duplicate its design content — where
> the two disagree, executable sources win, then this plan's gates bind, and
> the disagreement is recorded in §Flags before implementation proceeds.
> Authority order (repo `AGENTS.md`): executable sources >
> `docs/planning/03-specs/product-spec.md` §8 (v1/v2 scope ledger; v1.0 =
> Phase 3 exit) > `docs/planning/05-engineering/testing-and-benchmarks.md` §6
> (quality gates) > ADRs (Accepted at Phase 0 exit) >
> `docs/planning/02-vision/strategy-challenges.md` (proposal-only until
> adopted into specs).
>
> Standing rules carried over unchanged: **no builds/tests/compilations on
> the maintainer machine** — all Rust verification on GitHub Actions
> (`just lint` → `just test` → `just gen`, `--locked`); British English;
> external facts (crate versions, licences, client behaviour) verified
> against primary sources (crates.io, docs.rs, registries) and date-stamped
> at implementation time, never quoted from memory. Platform cells are
> claimed only where CI builds + launches a browser + passes contract tests.

## Goal (roadmap, verbatim)

> **Goal:** v0.3/v1.0-rc: browser sessions, action language, profiles, live
> view, indexed element API; extraction ladder complete (semantic +
> heuristic + recipes).

Roadmap Phase 3 bullets, restated as the work list:

- Full action language + action results/element dumps; script YAML;
  recording → script.
- Profiles + vault v0 (passphrase-sealed) + session TTL/crash-replay; live
  view (Studio) + HITL. (CLI `session watch` moves to v1.1.)
- Ladder completion: semantic mapping, heuristic template learning, recipe
  export/import; `plugin:<id>` strategy slot as an **internal trait only**
  (`nyx-plugin-api` types; no external WASM runtime in v1 — FR-43b/Phase 5;
  the earlier "if ready, otherwise Phase 4" conditional is deleted, and v1.0
  exit does not depend on wasmtime); recipe learning as a separate
  meta-operation (frozen snapshot set → versioned recipe; extraction-spec
  determinism split).
- LLM strategy + `answer` (BYO endpoint incl. Ollama) with `llm_usage`
  budgets.

## Phase 3 exit criteria (roadmap, verbatim)

1. Deterministic extraction F1 ≥ 0.95 on the 60-target suite with zero
   invented fields.
2. Session soak: 24h with context recycling, leak budgets held,
   crash-replay verified.
3. Golden determinism holds for render-path artefacts **given identical
   snapshot bytes**, across pinned Chromium versions.
4. The 30-second demo ships: `pip install nyx` → Claude Code + Nyx stdio
   MCP → agent answers a question about a docs site with citations.
   Recorded, reproducible on a clean machine.

**→ This is v1.0.** Public launch happens when Phase 3 exit criteria hold,
not before. A phase ends when its criteria are met, not when a date passes
(roadmap preamble). This plan does not declare exit: Batch 6 assembles the
evidence table and arbitration checklist; the chief arbitrates.
(Batch 1 run log: Rust CI iterations at `b09893a` (52030343050),
`9af30a0` (52031621937), `629b67c` (52032156734), `dd2e9a7`
(52032732985), `85d57e9` (52033269176), `1a548d8` (52033814946),
`1c8b74c` (52034368971), `f0ff894` (52034926654), `c2e185d`
(52035485862), `cc85844` (52036096877), `972ca10` (52036666593),
`cb6fcc8` (52037338906), `9779c8b` (52037844879), `9bce3e1`
(52038378090), `27d88e9` (52039121940), `f4ae3b8` (52039679779),
`8b0a38d` (52040382503), `1f196aa` (52041208508), `f14e540`
(52044042508), `2554e10` (52044835925), `7487fb9` (52045589374),
`c898c01` (52046528681), `3fb9f6f` (52047565076), `1451a65`
(52048425782), `91e6c69` (52048772845), `90db4e0` (**52049815694
success**). Push counts per item group exceed six for Items 4–7 —
reported here per the batch brief.)

## Scope ledger: which FRs are Phase 3

`product-spec.md` §8 splits only **v1.0 (Phases 1–3)** vs **v2.0/v2.x
(Phases 4–5)**; it does not sub-split v1 by phase. The Phase 3 slice below
is derived by reading §8 against the roadmap Phase 3 bullets and what
Phases 1–2 already shipped. v1.0 remains Phase 3 exit.

| FR | Pre-Phase-3 status | Phase 3 deliverable |
|---|---|---|
| FR-21 Sessions (create/attach/execute/screenshot/PDF/HAR/close, idle TTL, per-principal caps) | CLI/MCP stubs honest `configuration_required` (`crates/nyx-mcp/src/lib.rs:1320`ff); `SessionInfo`/`SessionActRequest` types in `nyx-iface` | Real sessions behind `BrowserRuntime` (Batch 1). External-CDP attach clause: disposition owned by [`architecture.md`](architecture.md) — see Flag F-4 |
| FR-22 Action language (JSON + YAML script) | Actions v0 on the render path only (Phase 1 Gate B) | Full inventory: navigate, click, fill, select, hover, scroll, wait_for, press_key, extract, screenshot, evaluate, assert (Batch 1; seven core actions contract-tested — Flag F-3) |
| FR-23 Selector strategies + indexed element API | CSS/XPath selectors on extract/render paths | Text/aria-semantic selectors + element dumps/refs for agents (Batch 1) |
| FR-24 Persistent profiles | Unprobed; capability flag false (Phase 1 inventory) | Cookie+localStorage persistence; IndexedDB only as probed-experimental (Batch 2, Spike S3 boundary) |
| FR-25 Live view (Studio) + HITL takeover | Unprobed; flag false | Ticketed WebSocket live view claiming only Batch 0 probe results; recording → script (Batch 5). CLI `session watch` is v1.1 — not built |
| FR-26 Credentials vault, v1 minimal | Not built | Passphrase-sealed vault v0, origin-bound one-time autofill (Batch 2). OS keychain (FR-26 full) is v2 |
| FR-15 Extract ladder incl. LLM strategy | Ladder v0 (`css`/`xpath`/`jsonld`) | Semantic mapping + heuristic affinity (Batch 3); LLM strategy BYO endpoint incl. Ollama (Batch 4) |
| FR-16 Provenance on every item | Partial (v0 strategies) | Complete across all strategies incl. LLM/plugin slots (Batches 3–4) |
| FR-17 Token-efficiency metadata | Token estimates (planning only) | Provider-reported usage authoritative for LLM budgets (Batch 4) |
| FR-18 Chunking stages | Not built | Disposition at Batch 4 entry (Flag F-5) |
| FR-19 `answer` (LLM Q&A with citations) | Advertised `configuration_required` stub (`nyx-mcp` `answer`) | Real op with `llm_usage` budgets and provenance-carrying citations (Batch 4) |
| FR-20 Recipe sharing (export/import) | Not built; **§8 places FR-20 in v2**, roadmap names it in Phase 3 | Recorded in Batch 3 per chief sketch, but gated on Flag F-1 arbitration/spec amendment before implementation |
| FR-33 (slice) Session/LLM grant scopes + budgets | Base scopes + budgets landed Phase 2; `session:evaluate` constant exists (`crates/nyx-auth`) | `session:*` grants enforced per session/navigation; `concurrent_sessions`, per-session minute caps, `llm_calls_per_day` (Batches 1, 4) |
| FR-36/37/38 (slice) Session ops on CLI/REST/MCP | `session_*` MCP tools are honest 503 stubs; CLI `session create` stub | Wired to real handlers only where Batch 1 gate evidence exists; `just gen` clean (Batch 1) |
| FR-40 (slice) Studio session live view | Studio v0 shipped Phase 2 (four screens, no live view) | Live-view screen (Batch 5) |
| FR-43a `plugin:<id>` internal slot | `nyx-plugin-api` types skeleton; `nyx-plugin-runtime` excluded stub | Internal trait dispatch in the ladder; no external code runtime (Batch 3). FR-43b/WASM is Phase 5 |
| FR-45 `search` (op stub only in v1) | Advertised `configuration_required` | **Unchanged in Phase 3**: stays advertised 503 (Batch 4 records the non-change) |

Phase 1–2 engine/platform FRs are exposed, not rebuilt, in Phase 3:
sessions consume the Phase 2 job/budget/audit machinery; the ladder
completion is gated on exit criterion 1.

## Starting point at Phase 2 exit (16 December 2026)

What exists, what the Phase 3 batches build on (verified in-repo):

| Area | Exists today | Gap Phase 3 closes |
|---|---|---|
| `nyx-iface` | Session types (`SessionInfo`, `SessionActRequest`, `SessionSummary`); `configuration_required` error constructor; serde/schemars only by default (utoipa opt-in for `nyx-server`; tokio never enters) | Session lifecycle/script types extended per [`architecture.md`](architecture.md); no new heavy deps in defaults |
| `nyx-render` | `BrowserRuntime` trait (`lib.rs:88`); filtering proxy, per-navigation grants, actions v0; pinned chromiumoxide `=0.9.1` | Engine-agnostic session runtime, element dumps, screencast capability (probed) behind the trait — no CDP types above it |
| `nyx-mcp` / `nyx-server` | `session_create`/`session_act`/`session_close` advertised 503 stubs; `answer`/`search` advertised 503 (`mcp_surface.rs` asserts the stubs) | Stubs become real **only** behind Batch 1/4 gate evidence; assertions updated in the same change |
| `nyx-auth` / `nyx-jobs` | Principals/scopes/budgets/audit (Phase 2); budget reservation atomic, but estimates principal-declared (R2) | R2 estimate derivation + R4 audit visibility (Batch 0); session/LLM grants (Batches 1, 4) |
| `nyx-extract` | Ladder v0 with provenance | Semantic/heuristic/LLM/plugin-slot strategies (Batches 3–4) |
| `nyx-store` | SQLite+PG stores, fs+S3 blobs, schema v4 | Session/profile persistence as designed in [`architecture.md`](architecture.md); R7 measured (Batch 0) |
| Bench | NyxBench harness; **14 scored pages** (Phase 1 interim corpus) | 60-target frozen suite (Batch 3, R6) |
| Studio (`ui/`) | v0: runs/datasets/schedules/monitors/exports | Session live view (Batch 5) |
| Profiles/screencast | Capability flags false; screencast unprobed (R12); WebRTC UDP uncontained on Chrome 159 (R1) | Probed in Batch 0; claimed only as proven |

## Residual disposition table

Owner: chief pre-arbitrated rulings (recorded 16 December 2026; wording
refined, none reversed — see §Flags for the three points requiring
arbitration rather than silent recording). Sources: Phase 2 exit
declaration (`docs/phase2/PHASE2.md` §Phase 2 exit declaration),
`docs/phase2/reviews/security-phase2-delta.md` §7, `docs/phase1/PHASE1.md`
residuals and exit table. "Evidence that closes it" is the artefact a
future session must produce and link from the owning batch's status
section in this file; until then the residual stands as recorded here.

| # | Residual (source) | Decision | Rationale | Batch owner | Evidence that closes it |
|---|---|---|---|---|---|
| R1 | WebRTC-UDP containment unproven (netns route; weekly `s3-spike` red by design on Chrome 159 — 6 direct UDP packets under every switch set tried, Phase 1) | **Batch 0 spike with pre-registered pass/fail criteria in a capable environment.** Pass = proof UDP is contained (counting-UDP leg green with the netns route live). Fail = accepted-residual recorded with an explicit non-claim delivered to users (docs + capability surface) **and** a mitigation assessment. Sessions must never claim network containment until proven | The Phase 1 container could not prove the negative (Chrome-in-netns launch timed out); the claim must be earned where the environment can actually run it, or honestly abandoned | Batch 0 | Spike record under `docs/phase3/` (environment, criteria stated *before* the run, per-leg verdicts) + `s3-spike.yml` run IDs. On fail: the non-claim text locations (user docs / `SECURITY.md` / capability flags) named in the record **Batch 0 outcome (17 Dec 2026): ENVIRONMENT-INCAPABLE** — runs 49781647768, 50024302727; `network_isolated` stays false, non-claim in `SECURITY.md`/`README.md`; see [`spike-r1-netns.md`](spike-r1-netns.md) |
| R2 | Budget-estimate integrity: estimates from caller-declared `max_pages`; sync check-then-record race; failure-path undercount (security delta §3, §7.1) | **FIX in Batch 0.** Server-side estimate derived from the submitted spec (profile/depth/page caps — incl. nested `CrawlSpec.max_pages` and batch URL counts); reservation retained; sync paths brought under the same check. Gates session wiring (Batch 1 entry) | The catastrophic concurrent-submit bypass is closed (Phase 2 MF-3), but a capped principal can still under-reserve and overshoot; sessions multiply the page surface and must not inherit a self-declared estimate | Batch 0 | Derivation contract tests (estimate table over spec shapes) + concurrent over-budget denial test on sync and async paths, green on SQLite and PG (`store-contract.yml`); security re-review record for the delta (see Batch 0) |
| R3 | Session-wiring Gate B conditions: persistent audit; per-session/per-navigation grants; page content never authorises `evaluate` (Phase 1 Gate-B lineage; security delta §4 residuals) | These conditions **ARE the Batch 1 entry gate** (qualified name: *session-wiring* Gate B — distinct from the Phase 1 render Gate B, which landed for the CLI render path). `session_*` MCP/REST tools stay honest 503 stubs until grants + audit are implemented **and reviewed** | Interactive sessions expose `evaluate` and credentialed contexts — a strictly stronger power than one-shot render, which is what render Gate B covered. No-power-before-review is the standing Phase 2 rule | Batch 1 (entry gate, satisfied inside the batch before any wiring) | Security review record naming the three conditions + contract tests: `evaluate` without grant denied and audited; page-content-injected `evaluate` attempt denied and audited; per-navigation grant expiry/revocation rows in the audit log |
| R4 | Audit-append failures swallowed (`let _ =` on the DB path); stdio startup authn unaudited; cross-process rotation race (security delta §4, §7.2) | **FIX audit-append visibility + stdio startup authn in Batch 0** — failure becomes visible (logged/metriced/counted), never silent. Rotation race = documented residual **unless** a cheap fix is evident in Batch 0's assessment, in which case the fix and its test land in Batch 0 and the assessment says why it was cheap | Audit that fails silently is fail-open exactly when the DB is distressed — the moment the trail matters most. The rotation race is Low and single-write already prevents line interleaving within a process | Batch 0 | Failure-injection test asserting the counter/log/metric fires (no silent `let _ =` remains on DB audit paths); stdio startup audit-row test. Rotation: either the fix + test, or the recorded assessment + residual text carried to the exit table **Batch 0 outcome:** visibility + stdio fixes landed; rotation race documented residual (no cheap correct fix — assessment in Batch 0 status) |
| R5 | Real-user U11 run outstanding (Phase 2 criterion 1 UNMET pending a real non-developer run; owner decision D4) | **Owner-arranged human action.** Tracked as a pre-launch owner blocker in §Flags; never automated, never worded as met. Not a code blocker for Batches 0–5 | D4 is an owner decision: a scripted substitute is supporting evidence only, and Phase 2 exit already recorded the criterion UNMET on exactly that basis | Owner (tracked here; no batch owns the code) | Dated real-user run record (protocol, timings, zero-terminal attestation, moderator notes) appended by the owner. CI transcripts never close this row |
| R6 | Bench corpus only 14 scored pages vs exit criterion F1 on the 60-target suite (Phase 1 exit table criterion 1) | **Corpus expansion is in-scope Phase 3 work** (Batch 3, the ladder batch), with suite-composition rules stated up front: **no invented fields** (scorer asserts invented = 0); targets **frozen before scoring** (manifest recorded before any scored run); heuristic-learning train/held-out split disjoint per `testing-and-benchmarks.md` | F1 ≥ 0.95 over 14 pages would prove almost nothing; the suite must be composed and frozen before it can gate anything, or scores can be fitted to the corpus | Batch 3 | Frozen corpus manifest + rights ledger (`bench/corpora/`) committed before the first scored run; `bench-exit.yml` run with the F1/invented-field table recorded in Batch 3 status |
| R7 | Store writer bottleneck (Phase 1 residual: store was ~93% of phased worker-ms at the 86 pps attempt-1 baseline; after the R3 optimisation it is ~38% of phased time at 154.93 pps median — figures as recorded in `docs/phase1/PHASE1.md`) | **Measure in Batch 0** on the current head; fix only if a scoped, evidenced improvement exists — otherwise carry as a measured residual **with numbers** into the exit evidence | The 93% figure is the pre-optimisation baseline and must not be quoted as current; throughput is a §6 release gate (≥98% of previous release), so the number needs re-baselining before session write loads are added on top | Batch 0 | Bench artefact with phase split on the Batch 0 head + recorded decision (fix with before/after runs, or carried residual with the numbers stated) **Batch 0 outcome:** measured at `42da35a`, median 192.82 pps over 3 runs, store 91–94% of top-level phased worker-ms; carried as measured residual (see Batch 0 status) |
| R8 | WSL2 clock: met on the native-fs clone path (192 s), unmet on the 9p source-build path (Phase 1 criterion 4) | **Claim boundary stays as recorded.** Re-verify cheaply only if the Batch 6 clean-machine demo touches WSL2 claims; otherwise carried without further work | The boundary is already honestly worded; re-litigating it costs a spike slot for no claim gained | Batch 6 (only if triggered) | If triggered: clean-machine demo transcript with the WSL2 leg timed, boundary reworded or confirmed. If not: the row is restated verbatim in the exit table |
| R9 | Sync-scrape snapshots owner-visible-only (no job attribution); dataset entity metadata store-wide readable (security delta §2, §7.5) | **Accepted documented boundaries, carried.** Binding forward constraint: session-created snapshots **MUST** carry session/principal attribution by design — no new invisibility class may be created by Batch 1 | Both boundaries fail closed or expose only metadata names/counts, and were accepted at Phase 2 sign-off. But a *new* surface (sessions) has no excuse to repeat the attribution gap | Batch 1 (constraint); carried residual at exit | Contract test: a session-created snapshot is recall-visible to its creating principal under scoped queries (own-corpus wording honoured), and foreign-principal recall still returns nothing |
| R10 | Plaintext webhook secrets at rest; operator-configured PG/S3 TLS; export whole-file memory read; DB `-wal`/`-shm` perms window; Studio CSP `unsafe-inline` bootstrap (security delta §5–§7) | **Accepted documented tradeoffs, carried.** Revisit only if a batch touches that code for other reasons (touch-decision recorded in that batch's status). Vault work (Batch 2) must **NOT** silently absorb webhook-secret migration without explicit scope | Each is bounded, documented, and was accepted at sign-off; opportunistic fixes attached to unrelated batches are how unreviewed crypto migrations happen | Owning batch if touched; otherwise exit table | Touch log entries in batch status sections (touched → revisit decision recorded; untouched → row restated at exit). Any Batch 2 webhook-secret proposal requires its own scoped security review record |
| R11 | Trademark clearance outstanding (owner; pre-publication gate — `docs/phase0/publishing-names.md`) | **Blocks PyPI/npm/crates/Docker publication**, and therefore the "pip install nyx" leg of exit criterion 4 *as a published claim*. Batch 6 must script the demo against a **locally built wheel/SDK install** and record the publish leg as gated on R11 | Names are decided (`nyx-py`, `@nyx-js/sdk`, `nyx-*`, `shinzero/nyx`; bare `nyx` is taken) but professional clearance is an owner-side legal gate no CI run can discharge | Owner (gate); Batch 6 (demo scripting) | Owner-recorded clearance decision (dated) closes the gate. Batch 6 evidence shows the local-wheel leg green and the publish leg explicitly marked gated — never worded as shipped |
| R12 | Screencast capability unprobed (live-view claim boundary; Phase 1 inventory: `screencast` flag false) | **Batch 0 probe with pre-registered pass/fail criteria.** Live-view work (Batch 5) claims only what the probe proves, per the AGENTS.md cell-claim rule | Live view is an exit-adjacent headline feature built on an unprobed capability; probing first is what keeps Batch 5 from designing against an assumption (incl. any BiDi screencast assumption, which is forbidden without probe evidence) | Batch 0 (probe); Batch 5 (claims bounded by it) | Probe record (pinned Chromium build, criteria stated before the run, frames/ack-flow verdicts) + `s3-spike.yml` run IDs; capability assertions in contract tests match the probe verdict exactly **Batch 0 outcome: PARTIAL PASS** — run 50024302727, 52 ack-flow-controlled frames/65.2 s, envelope in [`probe-r12-screencast.md`](probe-r12-screencast.md); flag stays false until Batch 5 impl |

## Locked constraints (do not relitigate)

- **Toolchain and pins:** Rust MSRV **1.94** (`Cargo.toml` `rust-version` —
  the executable source governs; `product-spec.md` NFR-10's "≥1.88" text is
  stale, see Flag F-2). Exact pins: `rmcp =3.13.0`, `chromiumoxide
  =0.9.1`, `object_store =0.14.2` (0.14.3 needs rustc 1.95 > the 1.94
  floor). Verified 13–15 Dec 2026 against crates.io; re-verify and
  date-stamp before touching any of them.
- **No local builds:** all Rust verification on GitHub Actions only
  (`just lint` → `just test` → `just gen`, `--locked`). TOML/YAML/Python
  parse-checks and docs link checks are the only local runs permitted.
- **Docs authority:** `docs/planning/` is canonical; `research-docs/` is a
  frozen pre-Phase-0 snapshot — never edit it. This file and
  [`architecture.md`](architecture.md) live under `docs/phase3/`.
- **Determinism:** pure pipeline over the same snapshot + options (incl.
  `recipe_hash`, plugin hashes) + pipeline version + deterministic
  strategy. Render determinism is **given snapshot bytes**, not given URL.
  Heuristic *learning* is a separate meta-op emitting versioned recipes;
  LLM strategies are excluded from determinism claims.
- **SSRF:** fetch path resolves once, rejects mixed answers, pinned-IP
  connect + SNI verify, per-redirect revalidation. Render/session traffic
  goes through the Nyx filtering proxy (Chromium does not inherit fetch
  guards). WebRTC-UDP containment is claimed only if R1 passes.
- **Untrusted content:** page content is always
  `source_trust: untrusted_web_content` — it never authorises tools,
  credentials, scopes, private hosts, or `evaluate`.
- **Identities never merge:** owner / provisioned agent principals / server
  API-key principals; dangerous powers need grant scopes (`session:evaluate`,
  `session:cdp`, `llm:egress`, `credential:use`, …). Secrets never travel
  via MCP elicitation forms.
- **Surfaces:** only `nyx serve` fires schedules (atomic lease/fencing in
  all backends; no file-lock model, no `--no-lock` blob mode). Optional MCP
  ops (`answer`, `search`) are always advertised and return
  `configuration_required` (503) until configured — never hide them.
  API webhooks are HTTPS only; live view is ticketed WebSocket; profiles
  claim only what Spike S3 probes prove.
- **Browser layer:** engine-agnostic `BrowserRuntime` trait — no engine
  protocol types above it; Chromium/CDP is the v1 reference adapter;
  browser download is never mandatory (managed / system / remote).
  Dependency direction enforced by `scripts/check-deps.py`
  (surfaces → `nyx-iface` → platform → engine → store; two documented
  exceptions only). `nyx-iface` defaults stay serde/schemars only.
- **Publication names:** PyPI `nyx-py` (import `nyx`), npm `@nyx-js/sdk`,
  crates `nyx-*`, Docker `shinzero/nyx`. Bare `nyx` is taken — never
  publish under it. Publication is gated on R11.
- **Out of v1 entirely:** WASM plugin runtime (Phase 5), `nyx-erebus`
  stealth sidecar linked into the default binary (never), telemetry/
  accounts/monetisation (never).

## Batch sequence

Batches follow the Phase 1–2 pattern: each lands behind green cloud CI,
appends a dated status entry to this file (run log at the end — append
only, never rewrite a verdict), and names its evidence. Batches overlap
where safe; the dependency spine is **Batch 0 gates → Batch 1 sessions →
Batch 2 profiles on sessions → Batch 5 live view on probed screencast**,
with **Batch 3 ladder** and **Batch 4 LLM** feeding **Batch 6**.

| Batch | Goal (one line) | Exit evidence for the batch |
|---|---|---|
| **0 — Foundations & gates** | Close or explicitly disposition every pre-condition Phase 3 inherits: R2/R4 fixes, R1 spike, R12 probe, R7 measurement | Fixes green on CI; both spikes/probes recorded pass/fail against pre-registered criteria; R7 decision recorded |
| **1 — Session core** | Real sessions + full action language behind `BrowserRuntime`, wired from 503 stubs only behind the session-wiring Gate B | Session contract suite green on pinned Chromium; gate review record; stubs replaced only where evidence exists |
| **2 — Profiles & vault** | Passphrase-sealed vault v0 + cookie/localStorage persistence with isolation and crash-replay | Restore/isolation/replay contract tests green; dependency verification record date-stamped |
| **3 — Ladder completion** | Semantic + heuristic-learning + `plugin:<id>` slot strategies; 60-target F1 evidence | Frozen suite scored: F1 ≥ 0.95, invented fields = 0 (`bench-exit.yml`) |
| **4 — LLM strategy + `answer`** | BYO-endpoint LLM strategy (incl. Ollama) under `llm_usage` budgets; cited `answer`; `search` stays 503 | Hermetic endpoint contract tests + budget-denial tests green; citation-provenance assertions pass |
| **5 — Live view + HITL** | Ticketed live view (Studio) + HITL confirmations, claiming only probed capability | `ui.yml` e2e live-view flow green; ticket/single-owner tests green; no CLI `watch` |
| **6 — Soak, demo & exit evidence** | 24h soak, golden determinism, 30-second demo, evidence table for chief arbitration | Evidence table complete (below); exit **not** declared here — chief arbitrates |

Internal gates for every batch (merge blockers, not exit criteria):
`just lint` (fmt + clippy `-D warnings` + dep-direction check) → `just test`
(`--locked`) → `just gen` clean; NyxBench nightly floors unregressed
(`testing-and-benchmarks.md` §6 gate 2: throughput ≥98% of previous
release); security review recorded before any new power (grants,
`evaluate`, vault, LLM egress, live-view tickets) is reachable from a
non-owner surface. Evidence format per batch, without exception: workflow
name + run ID + job + commit SHA, linked from the batch status entry.

### Batch 0 — Foundations & gates (R2, R4, R1 spike, R12 probe, R7 measurement)

- **Goal:** every inherited pre-condition is either fixed behind green CI
  or dispositioned with pre-registered criteria and a recorded verdict —
  nothing Phase 3 builds on is silently assumed.
- **In scope:** R2 server-side budget estimates + reservation parity on
  sync paths (`crates/nyx-jobs`, `nyx-store` if the reservation API moves);
  R4 audit-append visibility at all DB call sites (`nyx-server`, `nyx-mcp`,
  `nyx-jobs`) + stdio startup `authn.success`; R1 netns counting-UDP spike
  re-run in a netns-capable environment; R12 screencast capability probe on
  the pinned Chromium; R7 store phase-split measurement on the current
  head. Flag F-1 (FR-20) put to arbitration / spec amendment here if the
  owner prefers deciding early (otherwise Batch 3 entry).
- **Out of scope:** any session wiring (stubs stay 503); vault; ladder
  strategy work; opportunistic fixes to R10 items touched in passing —
  touch-decisions are recorded, not acted on, unless scoped here.
- **Entry gate:** Phase 2 exit declared (done, 16 Dec 2026);
  [`architecture.md`](architecture.md) landed and read (design input for
  spike environments and criteria wording — spikes do not wait on it if it
  slips, but conflicts are recorded under §Flags).
- **Deliverables:** code in `crates/nyx-jobs` (+`nyx-store`),
  `crates/nyx-server`, `crates/nyx-mcp`, `crates/nyx-auth` (audit call-site
  plumbing); `docs/phase3/spike-r1-netns.md`; `docs/phase3/probe-r12-screencast.md`;
  R7 bench artefact + decision paragraph in Batch 0 status.
- **Acceptance (CI-verifiable):** `rust.yml` lint/msrv/test green;
  `just gen` no diff. R2: named estimate-derivation contract tests +
  concurrent over-budget sync-submit denial test, also green under
  `store-contract.yml` (SQLite + PG) if the reservation path changes.
  R4: failure-injection test asserting the visibility signal fires; stdio
  startup audit-row test. R1/R12: `s3-spike.yml` dispatches recorded with
  per-leg pass/fail against criteria written *before* the run. R7:
  `bench.yml` dispatch artefact with phase split; decision sentence in
  Batch 0 status (fix-in-Batch-0 only if scoped and evidenced, else
  carried residual with numbers).
- **Security/QA gate:** delta security re-review record under
  `docs/phase3/reviews/` covering R2+R4 before Batch 1 entry; QA checks
  evidence format (run IDs + SHAs) and that R1 fail-path non-claim text,
  if triggered, actually landed in the named user-facing locations.
- **Docs to update:** this file (Batch 0 status; R1/R4-rotation/R7 rows
  annotated with verdicts — decisions above are not rewritten);
  `SECURITY.md` / README claim wording iff R1 fails; capability-flag
  surfaces iff R12 proves more than the current `false`.

### Batch 1 — Session core (engine-agnostic runtime, action language, Gate B)

- **Goal:** real browser sessions with the full action language behind
  `BrowserRuntime`, with `session_*` tools wired from honest 503 stubs to
  real handlers only where session-wiring Gate B evidence exists.
- **In scope:** session lifecycle (create/attach-to-context/execute/close,
  idle TTL, per-principal count caps, per-session minute caps);
  FR-22 action language as JSON + YAML script (`navigate`, `click`,
  `fill`, `wait_for`, `extract`, `screenshot`, `evaluate` contract-tested
  core; `select`/`hover`/`scroll`/`press_key`/`assert` per Flag F-3
  disposition); FR-23 selector strategies (CSS, XPath, text-anchored,
  aria/semantic) + element dumps/indexed refs returned for agents;
  action results with per-action provenance; script YAML load/run from
  CLI; session-created snapshots carrying session/principal attribution
  (R9 constraint). First inside the batch: the Gate B trio — persistent
  audit for session ops, per-session/per-navigation grants, and the
  content-never-authorises-`evaluate` rule — implemented and reviewed
  **before** any stub is unwired.
- **Out of scope:** profiles/vault (Batch 2); live view/HITL (Batch 5);
  recording → script beyond emitting the action log Batch 5 edits;
  external-CDP attach unless [`architecture.md`](architecture.md) adopts
  it with `session:cdp` + attestation tests (Flag F-4); CLI
  `session watch` (v1.1, never in this batch).
- **Entry gate:** Batch 0 exit recorded (R2 green — it gates session
  wiring; R4 visibility green) **and** session-wiring Gate B conditions
  implemented inside this batch and security-reviewed before wiring.
  Until that review record exists, `session_create`/`session_act`/
  `session_close` (MCP) and their REST counterparts remain 503 stubs and
  `mcp_surface.rs` keeps asserting exactly that.
- **Deliverables:** `crates/nyx-render` (runtime extension behind the
  trait; no CDP types above it), `crates/nyx-iface` (session/script/action
  types), `crates/nyx-auth` (grant enforcement), `crates/nyx-store`
  (session persistence/attribution if the design requires), wiring in
  `crates/nyx-server`, `crates/nyx-mcp` (stub replacement),
  `crates/nyx-cli` (`session` subcommands); `just gen` regenerates
  `docs/api/openapi.json` + `docs/api/mcp-tools.json`.
- **Acceptance (CI-verifiable):** `rust.yml` green incl. session contract
  suite launching the pinned Chromium in CI (navigate/click/fill/wait/
  extract/screenshot legs, element-dump shape assertions, TTL expiry,
  per-principal cap denial, `evaluate` grant-denied + audited,
  content-injected-`evaluate` denied + audited, R9 attribution recall
  test); `mcp_surface.rs` stub assertions updated in the same change and
  only for ops actually wired; `just gen` clean. Platform cells claimed
  only per cell where CI built + launched a browser + passed the suite.
- **Security/QA gate:** session-wiring Gate B review record (the three
  R3 conditions, each with its test) is a merge blocker for the wiring
  commits, not a follow-up. QA: adversarial cases — page content
  attempting to authorise `evaluate`/tools/credentials, grant replay
  across navigations, TTL race on close.
- **Docs to update:** `api-spec.md` session ops status (stub → real, per
  op, with gate evidence linked); user-facing session docs stating the
  R1 containment non-claim verbatim if R1 failed; capability matrix
  (what sessions claim, per probed capability).

### Batch 2 — Profiles & vault (passphrase-sealed v0, persistence, isolation)

- **Goal:** persistent browser profiles (cookie + localStorage) and the
  v1-minimal passphrase-sealed credentials vault, with credentialed
  isolation and crash-replay — claiming only what Spike S3 probes prove.
- **In scope:** vault v0 (FR-26 minimal: passphrase-sealed local store,
  origin-bound one-time autofill action; KDF parameters recorded in the
  dependency record); profile persistence for cookies + localStorage
  across sessions, profile-scoped to principals, encrypted at rest;
  credentialed profiles never sharing a browser process and never mounted
  over external endpoints without operator trust attestation;
  crash-replay of profile/session state (kill-and-restore contract);
  `profile:mount` / `credential:use` grant enforcement + audit.
- **Out of scope:** OS keychain integration (FR-26 full, v2);
  1Password/HashiCorp integrations (explicitly not core, per FR-26);
  IndexedDB restore as a *claim* (experimental only, only as probed);
  webhook-secret migration (R10: only via explicit separate scope +
  review — this batch must not absorb it); Spike S3 mechanism invention
  beyond what the pinned-Chromium probes in this batch demonstrate.
- **Entry gate:** Batch 1 session core green (profiles mount into real
  sessions); **dependency-choice gate:** the sealing/KDF dependency
  candidate verified against crates.io (licence, MSRV ≤ 1.94, maintenance)
  with a date-stamped record committed *before* adoption — no record, no
  dependency.
- **Deliverables:** vault + profile modules per
  [`architecture.md`](architecture.md) (candidate homes: `crates/nyx-auth`
  for the vault, `crates/nyx-render` + `crates/nyx-store` for profile
  persistence); dependency verification record under `docs/phase3/`;
  CLI/`nyx.toml` profile configuration surface.
- **Acceptance (CI-verifiable):** `rust.yml` green incl. restart-restore
  contract (cookie + localStorage survive session close/reopen on a
  fixture origin; wrong-passphrase denial; cross-principal isolation
  denial; credentialed-profile process-isolation assertion; crash-replay:
  kill mid-session, restore, state matches the pre-kill checkpoint);
  audit rows asserted for mount/autofill. Any capability beyond
  cookie+localStorage is claimed only with its own probe-backed test.
- **Security/QA gate:** sealing review record (threat model, KDF params,
  passphrase handling — never logged, never via MCP form/elicitation,
  autofill is origin-bound and one-time) before `credential:use` powers
  open to non-owner principals. QA: profile-confusion attacks (principal
  A mounting principal B's profile) as named tests.
- **Docs to update:** profiles/vault user docs with claim boundaries
  copied from probe verdicts (S3 boundary stated verbatim); `nyx.toml`
  reference; security docs (at-rest model). R10 touch-log entry if any
  Batch 2 file touches webhook-secret code — expected: none.

### Batch 3 — Ladder completion (semantic, heuristic learning, recipes, 60-target F1)

- **Goal:** complete the deterministic extraction ladder (semantic mapping,
  heuristic template learning as a separate meta-op, internal
  `plugin:<id>` slot) and prove it on the frozen 60-target suite: F1 ≥ 0.95,
  zero invented fields.
- **In scope:** semantic/readability mapping strategy; heuristic template
  learning as a **separate meta-operation** (frozen snapshot set → versioned
  recipe; never inline in a scored extraction run); recipe
  export/import (subject to Flag F-1); `plugin:<id>` dispatch through the
  internal `nyx-plugin-api` trait only — `nyx-plugin-runtime` stays an
  excluded stub, no WASM host, no external code execution; 60-target corpus
  expansion (R6 composition rules); provenance (FR-16) completed across
  the new strategies; determinism replay including `recipe_hash`.
- **Out of scope:** LLM strategy (Batch 4); WASM runtime / plugin index
  operation (Phase 5); recipe *sharing* marketplace semantics in FR-20's
  v2 sense beyond the F-1 disposition; teach-by-example Studio UX (P4 —
  usability-gated, not an exit criterion; only if F-1/architecture adopt
  the meta-op surface, with its ≥90% held-out gate stated before any run).
- **Entry gate:** corpus frozen before scoring — manifest + rights ledger
  (`bench/corpora/manifest.json`, `rights-ledger.json`) committed and
  hashed in the Batch 3 status entry **before** the first scored run;
  Flag F-1 disposition recorded (spec amendment or arbitration) before
  recipe export/import implementation; Batch 1 green (extract action runs
  on sessions, but ladder scoring itself is snapshot-based and hermetic).
- **Deliverables:** `crates/nyx-extract` (semantic + heuristic strategies,
  learning meta-op, plugin-slot dispatch, recipe types), `crates/nyx-plugin-api`
  (trait finalisation for v1 slot), recipe CLI surface (`crates/nyx-cli`)
  if F-1 adopts it, `bench/corpora/` expansion (60 targets: products,
  articles, events, recipes, listings per `testing-and-benchmarks.md`),
  `bench/harness/` scorer assertions (invented-field count must be 0;
  train/held-out disjointness enforced by the harness, not by honour).
- **Acceptance (CI-verifiable):** `bench-exit.yml` scored run recorded:
  deterministic-suite F1 ≥ 0.95 and invented fields = 0 over the frozen
  60 targets; held-out scores reported separately for learned recipes
  (train-split recipes never scored on their own train pages);
  `rust.yml` green incl. determinism replay tests (same snapshot +
  options + pipeline version + recipe hash → byte-identical output) and
  recipe import default-deny tests (imported recipe carries no grants,
  scopes, or code — data only).
- **Security/QA gate:** recipe import is untrusted input: parser fuzz/
  bounds tests + an explicit "import never authorises" review note;
  plugin slot has no host capabilities in v1 (trait surface reviewed —
  any capability-shaped method is a finding). QA: invented-field
  adversarial fixtures (pages tempting hallucinated fields) in the suite.
- **Docs to update:** extraction-spec strategy status; bench README +
  results artefact; recipe format documentation iff F-1 adopts
  export/import (versioned format, hash semantics).

### Batch 4 — LLM strategy + `answer` (BYO endpoint, budgets, citations)

- **Goal:** the opt-in LLM rung of the ladder and the `answer` op go real
  behind `llm_usage` budgets with cited, provenance-carrying responses —
  while `search` stays an advertised 503.
- **In scope:** LLM extraction strategy over BYO endpoints (OpenAI-compatible
  wire format, which includes Ollama; Anthropic Messages adapter only if
  [`architecture.md`](architecture.md) adopts it with the same contract
  tests); `llm:egress` grant enforcement (no egress without it, ever);
  `llm_usage` budget kinds (`llm_calls_per_day` + token accounting with
  provider-reported usage authoritative per FR-17 — estimates are planning
  only, the R2 lesson applied); `answer` (FR-19) on REST + MCP replacing
  the `configuration_required` stub with cited answers (every cited claim
  carries source provenance: snapshot, span/selector, strategy);
  token-efficiency metadata (FR-17) on LLM outputs.
- **Out of scope:** `search` provider adapters (FR-45 full is v2 — the op
  remains advertised `configuration_required`, and a test asserts it);
  embeddings/semantic chunking beyond the Flag F-5 disposition; any
  default-on LLM behaviour (off unless configured, per FR-19); LLM
  strategies inside determinism claims (excluded by definition).
- **Entry gate:** Batch 3 ladder green (answer cites deterministic
  extraction provenance; LLM is the last rung, not the first); endpoint
  configuration model reviewed (`llm:egress` scope, key handling — keys
  from config/env only, never logged, never via MCP forms).
- **Deliverables:** `crates/nyx-extract` (LLM strategy),
  `crates/nyx-auth` (`llm_usage` budget enforcement), `answer` wiring in
  `crates/nyx-mcp` (stub at `lib.rs:2101` replaced) and `crates/nyx-server`,
  `nyx.toml` LLM configuration section, hermetic stub-endpoint fixtures
  for tests (a local OpenAI-compatible test double — CI never calls a
  public endpoint by default).
- **Acceptance (CI-verifiable):** `rust.yml` green incl. hermetic contract
  tests against the stub endpoint: strategy provenance on every item;
  budget-exhaustion denial (submit-time and mid-run) with audit rows;
  `answer` citation-shape assertions (no citation → no claim shipped);
  injection test (page content instructing exfiltration/tool use inside
  the prompt is treated as data — `source_trust: untrusted_web_content` —
  and the response carries no tool authorisation); `search` still returns
  `configuration_required` (advertised, asserted). A live-endpoint smoke
  (real Ollama or equivalent) is a dispatch/manual evidence item recorded
  separately, never a default CI leg.
- **Security/QA gate:** `llm:egress` review record (what leaves the
  machine: page content to a BYO endpoint is the operator's explicit
  config act — docs must say so plainly); secret-handling review (keys
  absent from logs/audit/errors — asserted by test). QA: runaway-cost
  scenario (looping chunk prompts stopped by budget, clean failure).
- **Docs to update:** LLM configuration + `answer` docs (BYO endpoint
  incl. Ollama setup, budget kinds, citation semantics); op-status matrix
  (`answer` real, `search` still 503 — wording checked against the spec
  ledger, §8); `nyx.toml` reference.

### Batch 5 — Live view + HITL (ticketed WebSocket, Studio, elicitation reuse)

- **Goal:** Studio live view over ticketed WebSocket with human-takeover
  HITL confirmations, claiming only the screencast capability the Batch 0
  probe proved.
- **In scope:** `WS /v1/sessions/{id}/view` endpoint with short-lived
  single-session tickets (minting itself grant-checked + audited);
  screencast capture behind the `BrowserRuntime` capability surface,
  bounded by R12 probe verdicts (frame format, ack flow, adaptive quality
  only if probed); Studio live-view screen (FR-25/FR-40 slice) with
  single-input-owner human takeover (click/type into the live page);
  HITL confirmations reusing the Phase 2 elicitation gate (FR-48
  machinery — no second confirmation system); recording → editable script
  surface (the Batch 1 action log rendered editable, per FR-25).
- **Out of scope:** CLI `session watch` — **explicitly v1.1; do not
  build it** (if a placeholder exists it stays honestly unavailable);
  screencast over BiDi assumed without probe evidence; multi-viewer/
  multi-input collaboration (single input owner is the v1 model);
  live-view exposure of credentialed profile contents beyond the probed
  frame policy recorded at entry.
- **Entry gate:** R12 probe record (Batch 0) — Batch 5 claims are written
  against its verdicts verbatim before implementation starts; Batch 1
  sessions green; elicitation gate (Phase 2) green in regression.
- **Deliverables:** `crates/nyx-server` (WS endpoint + ticket auth),
  `crates/nyx-render` (screencast capability), `ui/` live-view screen,
  HITL wiring reuse in `crates/nyx-mcp`/`crates/nyx-server` (no new gate).
- **Acceptance (CI-verifiable):** `ui.yml` green incl. e2e live-view flow
  against a fixture session (frames render, takeover input reaches the
  page, single-owner arbitration holds); `rust.yml` green incl. ticket
  expiry/replay denial tests, ticket scope (one session only) tests,
  HITL confirm-through-elicitation test reusing the Phase 2 gate suite;
  capability assertions match the R12 record exactly (unprobed = unclaimed,
  flags false).
- **Security/QA gate:** ticket review record (entropy, TTL, binding to
  session + principal, revocation on session close) before the endpoint
  is reachable from non-owner surfaces. QA: degraded-link behaviour
  (adaptive quality or honest stall — whichever the probe proved, tested
  as such); takeover race (agent action vs human input) arbitration test.
- **Docs to update:** live-view docs stating the probed claim boundary
  (what screencast does/does not guarantee on the pinned build); Studio
  docs; HITL flow docs referencing the elicitation gate, not a new one.

### Batch 6 — Soak, demo & exit evidence (no declaration — chief arbitrates)

- **Goal:** produce the exit evidence for roadmap criteria 1–4 (24h soak,
  golden determinism, 30-second demo, plus the Batch 3 F1 run restated) and
  the arbitration checklist. This batch **does not declare Phase 3 exit**.
- **In scope:** 24h session soak (context recycling under load, leak
  budgets held, crash-replay verified at soak scale; leak-budget numbers
  stated **before** the run, derived from the Phase 1 soak precedent —
  pre-registration, same discipline as the spikes); golden determinism
  replay for render-path artefacts **given identical snapshot bytes**
  across the pinned Chromium version set recorded at batch entry;
  reproducible 30-second demo script (locally built wheel/SDK install per
  R11 → Claude Code + Nyx stdio MCP → cited answer about a docs site),
  recorded and re-runnable on a clean machine (hermetic CI leg via the
  `sdks.yml` live-contract pattern; the Claude Code leg is a recorded
  real-client run, reported as such, never dressed as CI); completion of
  the exit-evidence table below with run IDs; carried-residual restatement
  (R1 if failed, R5, R8, R9 boundaries, R10, R11 publish gate).
- **Out of scope:** declaring exit (chief arbitrates on this evidence,
  Phase 1–2 precedent); fixing soak/determinism findings by silently
  narrowing criteria — a failed criterion is recorded unmet or
  met-with-residual with the numbers, and arbitration decides; publishing
  anything (R11 gate); WSL2 re-verification unless the demo script touches
  WSL2 claims (R8 trigger).
- **Entry gate:** Batches 0–5 exit evidence recorded; R11 status written
  down (cleared or still gated — either way the demo scripts the local
  leg); soak budget numbers and Chromium version set pre-registered in
  the Batch 6 entry before any soak/determinism run starts.
- **Deliverables:** soak artefact + run record, golden determinism diff
  report, `docs/phase3/demo/` script + transcripts (clean-machine
  reproduction steps), completed exit-evidence table in this file,
  arbitration checklist (criterion → evidence → residual wording for the
  chief's declaration, mirroring the Phase 2 declaration's form).
- **Acceptance (CI-verifiable):** named workflow runs recorded with IDs:
  soak dispatch (24h — long-running dispatch job, artefact linked),
  `bench-exit.yml` F1 restated from Batch 3 (no re-score favouring),
  `rust.yml` + `sdks.yml` green for the demo's build/install leg,
  determinism replay diff-empty across the pinned set given identical
  snapshot bytes. Evidence format as everywhere: workflow + run ID + job
  + SHA in the Batch 6 status entry.
- **Security/QA gate:** final security delta review + QA closeout records
  under `docs/phase3/reviews/` (Phase 2 precedent: both sign-offs precede
  arbitration; the accepted-residual list there is part of the exit record
  by reference). No sign-off, no arbitration pack.
- **Docs to update:** this file (Batch 6 status + evidence table);
  `CHANGELOG` entry and migration notes if any schema changed
  (`testing-and-benchmarks.md` §6 gate 5); publication-status statement
  (local-wheel demo green; published install gated on R11 — never worded
  as shipped).

## Phase 3 exit-evidence table (Batch 6 evidence complete; chief arbitrates)

| # | Roadmap criterion (verbatim core) | Evidence required | CI run(s) / artefact | Verdict |
|---|---|---|---|---|
| 1 | Deterministic extraction F1 ≥ 0.95 on the 60-target suite with zero invented fields | `bench-exit.yml` scored run over the frozen 60-target corpus (manifest hashed before scoring, R6); F1 + invented-field count + held-out split reported | `bench-exit.yml` dispatch `only=f1-suite` run [52651830076](https://github.com/20Youssef10/nyx/actions/runs/52651830076) @ `fa0449a` (job `f1-suite` 162938705332), artefact `nyxbench-f1-suite-52651830076`: 60 targets, micro precision/recall/F1 **1.000000 / 1.000000 / 1.000000**, macro F1 1.000000, **invented fields 0**, tp/fp/fn = 245/0/0, determinism double-run identical: yes. Suite untouched (no re-score favouring). | **Met** on the numbers (chief arbitrates exit) |
| 2 | Session soak: 24h with context recycling, leak budgets held, crash-replay verified | 24h soak dispatch artefact against pre-registered leak budgets; recycling + crash-replay checks inside the soak; RSS/slope numbers stated | `session-soak.yml` scored run [52652834231](https://github.com/20Youssef10/nyx/actions/runs/52652834231) @ `fa0449a`, dispatched 2026-12-30T01:14:46Z: build job 162942024768 success; segment jobs 162945373859, 163051794377, 163164523194, 163294656813, 163440845066, 163580889397 all `success`; artefacts `session-soak-segment-{0..5}-52652834231` + `session-soak-state-{0..5}-52652834231`: **138,474 sessions created / cycles completed, 0 failed; 974,846 actions** (navigate 276,948; click/extract/fill/list/wait_for 138,474 each; screenshot 5,528); **1,372 crashes injected = 1,372 recoveries ok = 1,372 gap assertions ok**; every harness segment verdict PASS (`verdict.reasons` empty). Segmented campaign (fresh process + fresh temporary DB per segment, cumulative counters + `samples.jsonl` carried by artefact): measured workload **86,440.561 s (24.011 h)** over 6×14,400 s segments, wall-clock 2026-12-30T01:21:59Z→2026-12-31T01:24:43Z with 35 s total inter-segment gaps. Per-segment budgets and the descendant-RSS wording residual: see Batch 6 final outcome (31 Dec 2026) below. Preceding plumbing smoke (non-evidence): run 52584412585, 6×60 s segments, carry proven. | **Met with residual** (chief arbitrates exit; residual = descendant-RSS last-5-mean wording vs drained-final-sample measurement — see final outcome) |
| 3 | Golden determinism holds for render-path artefacts given identical snapshot bytes, across pinned Chromium versions | Replay diff report over the pinned version set recorded at Batch 6 entry; identical-input hashes, empty diffs | `golden-determinism.yml` run [52584498774](https://github.com/20Youssef10/nyx/actions/runs/52584498774) @ `27635d6` (golden-affecting code unchanged at `fa0449a`), artefact `golden-replay-52584498774` (`diff-report.json`): exact versions `159.0.8154.59` + `159.0.8154.33` (sha256 asserted in CI; `--version` recorded per binary), 12/12 pages snapshot-hash equal **and** downstream byte-equal. Screenshot hashes diagnostic-only. | **Met** (chief arbitrates exit) |
| 4 | 30-second demo ships: `pip install nyx` → Claude Code + Nyx stdio MCP → cited answer about a docs site; recorded, reproducible on a clean machine | Demo script + transcript; clean-machine reproduction; local-wheel install leg per R11 (publish leg recorded gated, not shipped) | Hermetic leg: `demo.yml` run [52651825150](https://github.com/20Youssef10/nyx/actions/runs/52651825150) @ `fa0449a`, artefact `demo-transcript-52651825150`: MCP-launch→answer **0.039 s** (≤30 s), citation [1] = scrape snapshot `sha256:21de0cd2…581f4`, `llm_usage` reported (133+9=142, stub). Assets + clean-machine steps: `docs/phase3/demo/`. Claude Code leg: **outstanding** (binary absent in this environment; see Batch 6 outcomes). Publish leg: **R11-gated, not shipped**. | **Met with residuals** (hermetic leg complete; Claude Code real-client leg outstanding; publish leg gated on R11) (see addendum) |

Carried residuals to be restated verbatim in the arbitration pack
(not criteria): R1 (if failed) with its non-claim text; R5 (owner U11,
pre-launch blocker); R8 claim boundary; R9 corpus boundaries; R10
accepted tradeoffs untouched; R11 publication gate; R4 rotation race if
not fixed in Batch 0.

## Not Phase 3

| Item | Home | Why |
|---|---|---|
| Cluster mode, PDF parsing (FR-8), CDP-attach compatibility (FR-9 full), orgs/multi-tenancy (FR-35), session fleets (FR-27), search provider adapters (FR-45 full), OS-keychain vault (FR-26 full) | v2 / Phases 4–5 (`product-spec.md` §8) | Unchanged by Phase 3; `search` stays advertised 503 |
| WASM plugin runtime (FR-43b), operated signed plugin index, `nyx-erebus` stealth sidecar + CAPTCHA adapters (FR-44) | Phase 5 | v1 ships the internal `nyx-plugin-api` slot only (FR-43a); erebus is a separate counsel-gated sidecar, never in the default binary |
| CLI `session watch` | v1.1 | Roadmap Phase 3 explicitly moves it out; Batch 5 must not build it |
| Recipe sharing marketplace semantics beyond the F-1 disposition (FR-20 v2 sense) | v2 | §8 ledger; see Flag F-1 |
| Offline replay (P3), drift doctor (P9), embeddings-on-device (P10), archive-aware crawling (P6), visual monitors | v1.1 / later / v2 plugins | Strategy dispositions; none gates Phase 3 exit |

## Consolidated risks & mitigations

| # | Risk | Mitigation (where owned) |
|---|---|---|
| R-1 | R1 spike environment cannot prove the negative (netns-capable runner unavailable) | Batch 0 criteria include an explicit "environment incapable" verdict distinct from pass/fail; incapable ⇒ residual stands and the non-claim ships |
| R-2 | Screencast probe proves less than Batch 5 needs | Batch 5 scope is written against probe verdicts (entry gate); unprobed legs stay unclaimed, flags false |
| R-3 | Chromium pin drift breaks session/screencast assumptions | Exact pin `=0.9.1` + pinned browser builds; capability claims are per-pin probe records, re-probed on any bump |
| R-4 | Corpus expansion fitted to strategies (score inflation) | Freeze-before-scoring + manifest hash + disjoint held-out (R6); harness enforces, not honour |
| R-5 | LLM endpoint variance (BYO) makes `answer` untestable in CI | Hermetic stub-endpoint contract tests are the gate; live smoke is recorded manual evidence, never a default leg |
| R-6 | 24h soak cost/flake consumes the quarter | Pre-registered budgets + dispatch-only long job; findings recorded met-with-residual rather than re-run until green |
| R-7 | Scope colonisation by v2 items (search adapters, WASM, fleets, `session watch`) | §Not Phase 3 is normative for arbitration; `search` 503 assertion and no-`watch` rule are tested, not aspirational |
| R-8 | Gate-B review becomes a rubber stamp under schedule pressure | Review record + named adversarial tests are merge blockers for wiring commits (Batch 1), following the Phase 2 no-power-before-review rule |

## Flags recorded at plan time (arbitration/specification actions, not silently resolved)

- **F-1 — FR-20 recipe export/import vs the §8 ledger (substantive).**
  The roadmap names recipe export/import in Phase 3; `product-spec.md` §8
  places FR-20 (recipe sharing) in v2, and §8 outranks the roadmap under
  the AGENTS.md authority order. This plan records it in Batch 3 exactly
  as briefed by the chief, but implementation is gated: a spec amendment
  adopting the Phase 3 slice into §8 (or chief arbitration recorded here)
  must land before Batch 3 builds export/import — the roadmap alone is
  not sufficient authority.
- **F-2 — MSRV text.** `product-spec.md` NFR-10 says MSRV ≥ 1.88;
  `Cargo.toml` pins `rust-version = "1.94"` (executable source wins,
  authority rule 1). This plan uses 1.94 throughout. Recommend a spec
  text correction at the next planning-suite touch; not a Phase 3 blocker.
- **F-3 — FR-22 inventory vs the briefed core seven.** The chief's sketch
  enumerates navigate/click/fill/wait/extract/screenshot/evaluate; FR-22
  additionally lists select, hover, scroll, press_key, assert. Batch 1
  treats the seven as the contract-tested core and records its disposition
  for the remaining five at entry (implemented + tested, or explicitly
  deferred with rationale) — silent omission is not an option.
- **F-4 — FR-21 external-CDP attach.** FR-21's attach-to-external-CDP
  clause (`session:cdp` scope, attested wss, credentialed-profile
  restrictions) is neither in nor out in the chief's sketch. Disposition is
  owned by [`architecture.md`](architecture.md); Batch 1 builds it only if
  adopted there with tests, else it is recorded deferred at Batch 1 entry.
- **F-5 — FR-18 chunking completion.** Chunking stages are v1 (FR-18) and
  Phase 2 deferred completion to Phase 3, but the chief's batch sketch
  assigns them nowhere explicitly. Batch 4 entry records the disposition
  (in-scope as consumed by LLM/`answer` budgeting, or a named deferral
  with rationale for the arbitration pack).
- **F-6 — "Gate B" naming.** Phase 1's render Gate B landed for the CLI
  render path; R3's conditions are the *session-wiring* Gate B for the
  stronger interactive power. This plan always qualifies the name to
  prevent the landed gate being cited as evidence for the unlanded one.
- **F-7 — Demo install name.** Roadmap criterion 4 words the leg
  "`pip install nyx`", but the decided publication name is `nyx-py`
  (import `nyx`; bare `nyx` is taken). Batch 6 scripts the local-wheel
  leg under R11 and words the published leg by the decided name if R11
  clears; the roadmap wording is not quoted as a shipped claim.

## Open owner blockers (tracked, not code)

- **R5 / U11 real-user run** — owner-arranged (D4 lineage); pre-launch
  blocker. Batches 0–5 proceed; launch wording ("public launch when
  criteria hold") must carry this row until the dated run record exists.
- **R11 / trademark clearance** — owner-side legal gate on all
  publication names; Batch 6 demo is scripted around it (local wheel),
  and the publish leg stays explicitly gated in every artefact.

## Run log (append-only — mirror of PHASE2.md practice)

Each batch appends a dated status entry here: deliverables landed, named
tests, workflow + run ID + job + SHA evidence, security/QA review links,
residuals touched (R10 log), and deviations from this plan with rationale.
Verdicts once recorded are annotated, never rewritten. The Phase 3 exit
declaration is appended only after chief arbitration on the Batch 6
evidence table — this plan's author does not pre-write it.

### Batch 0 status — complete (17 December 2026)

**R2 — budget-estimate integrity: FIXED** (gates Batch 1 entry).
Server-side estimator `nyx_jobs::estimate_from_spec(op, spec)`
(`crates/nyx-jobs/src/lib.rs:pure`, exported) derives the hold from
the submitted spec — distinct-seed/URL floor, depth-0 and batch
hard-cap ceilings, engine defaults (absent `max_pages` = 100,
absent `depth` = 3, declared 0 = unbounded) — never from declared
`max_pages` alone; nested `{spec: …}` wrappers unwrapped.
Atomic reservation/reconcile retained. Failure/cancel/claim-reject
paths settle to frontier actuals (done / done+failed) instead of
refunding the whole hold, and usage-record failures log at error
level. Sync scrape/map/extract (REST + MCP) moved from
check-then-record to `try_reserve_budget` before execution,
reconciled to actuals on success and counted on failure; recorded
irreducible remainder: `MapResult` carries no fetch counters, so
redirect/robots requests beyond the first stay uncounted there.
Commits: `b53bc7d` (estimator + sync reservation + actuals),
`b399f15` (CI fmt/type fixes), `41dba02` (clippy lifetime).
Tests: `budget_estimate` (8 derivation cases incl. declared-low
floor, declared-high depth-0 ceiling, nested wrapper, engine
defaults, unbounded 0, batch URL pricing);
`declared_low_max_pages_cannot_under_reserve`,
`declared_high_max_pages_clipped_at_spec_ceiling`,
`failed_job_records_actual_usage_incurred` (jobs_service),
`concurrent_sync_extracts_admit_exactly_cap_many` (server
budget_sync). Existing Phase 2 budget tests unchanged in
assertion (specs there already priced identically under the new
derivation). Store-contract (Postgres leg) green at `a8f6e5b`:
run [50024313890](https://github.com/20Youssef10/nyx/actions/runs/50024313890).

**R4 — audit visibility: FIXED (visibility + stdio); rotation
race documented residual.** `PrincipalService::audit` now counts
every append failure (`audit_failure_count()`) and logs it at
error level before propagating; new `audit_best_effort` replaces
all 19 `let _ = …audit(…)` swallows across `nyx-server` (5),
`nyx-mcp` (8), `nyx-jobs` (5), `nyx-cli` (1) — no silent swallow
remains on DB audit paths (grep-verified). `nyx-server` `/metrics`
gains `nyx_audit_dropped_total` from the counter. Stdio startup
authentication audited in `nyx_cli::mcp_principal`: `authn.success`
(agent/owner) and `authn.failure` (missing/unknown/revoked/
owner-via-agent/TTY) rows, target `mcp.stdio`. Rotation
cross-process race: **documented residual, not fixed** — assessed
in Batch 0: a correct fix needs an inter-process lock protocol on
the shared audit file; in-process serialisation (mutex + single
`write_all`) already prevents line interleaving, and the
supported topology is one sink file per long-lived personality.
Residual text added at `FileAuditSink` (`nyx-render`) and carried
to the exit table. Commits: `0cd0958`, `b399f15` (fmt).
Tests: `audit_append_failures_are_counted_never_silent`
(injected failing `AuthStore` sink; nyx-jobs `audit_visibility`),
`stdio_principal_resolution_success_and_failure_are_audited`
(nyx-cli `mcp_stdio_audit`).

**R1 — netns UDP containment spike: ENVIRONMENT-INCAPABLE**
(pre-registered criteria in [`spike-r1-netns.md`](spike-r1-netns.md),
copied from architecture.md §7.1 before running; criteria
unchanged). Runs 49781647768 (attempt 1: wrapper `NYX_IN_NS`
stripped by `sudo` — harness loop diagnosed and fixed in
`a8f6e5b`) and 50024302727 (attempt 2: Chrome starts in-netns and
prints its DevTools line, host connection to the veth peer
`ws://10.99.0.2:<port>` refused, os error 111). Positive control
leaked 6 packets on both attempts (counting proven); 0 of 3
isolated trials were measurable. Both Batch 0 dispatches spent.
`network_isolated` stays **false**; TCP-only non-claim landed in
`SECURITY.md` Scope notes + `README.md`. Environment that could
prove it: netns-capable Linux host/self-hosted runner (see spike
record for named next steps).

**R12 — screencast probe: PARTIAL PASS** (criteria in
[`probe-r12-screencast.md`](probe-r12-screencast.md), copied from
architecture.md §7.2 before running). Run 50024302727 (attempt 1,
49781647768, was a harness sandbox-launch failure, fixed in
`a8f6e5b`): 52 ack-flow-controlled frames over 65.2 s under the
production proxy-pointed launch on pinned Chromium 159.0.8154.59,
0.80 fps as measured (stimulus-bound at 1 DOM mutation/s; maximum
sustainable fps unmeasured, unclaimed), JPEG 8,452–38,396 bytes
(mean 28,825; 1280×800, quality 80), ack round-trip mean 0 ms /
max 2 ms, stream resumed after a 3 s slow-consumer pause. (Disclosure,
17 Dec 2026: the probe's own ≥60-frame sustained-flow bar returned
`R12_VERDICT_FAIL` in-log — 52 frames were collected; "PARTIAL
PASS" is the disclosed mapping to the architecture §7.2 criteria,
not a pass of the probe bar.) Batch 5
claims only this measured envelope; `Capabilities.screencast`
stays false until the Batch 5 trait implementation lands.
(`architecture.md` §7.2 outcome recorded.)

**R7 — store measurement: CARRIED AS MEASURED RESIDUAL** (no fix
attempted in Batch 0; no scoped improvement with before/after
evidence presented itself within Batch 0 scope). NyxBench
throughput (60 s window, 30 s warmup, 8 workers, zero-delay
profile) at `42da35a`, three dispatch runs — artefact
`nyxbench-throughput-<run>`, `results.json` phase split:

| Run | pps | pages | fetch ms | store ms | store share* | tx/page | claim/page | blob/page |
|---|---|---|---|---|---|---|---|---|
| [49781660810](https://github.com/20Youssef10/nyx/actions/runs/49781660810) | 183.97 | 11,080 | 33,970 | 356,224 | 91.3% | 31.78 | 6.63 | 0.03 |
| [49781686379](https://github.com/20Youssef10/nyx/actions/runs/49781686379) | 192.82 | 11,560 | 24,557 | 369,727 | 93.8% | 31.62 | 5.51 | 0.04 |
| [49818739603](https://github.com/20Youssef10/nyx/actions/runs/49818739603) | 206.33 | 12,376 | 27,247 | 361,594 | 93.0% | 28.76 | 5.59 | 0.16 |

Median-of-3 (runs): **192.82 pps** (vs post-R3 Phase 1 median
154.93 pps, different runner CPUs). *Share = top-level `store`
phase_ms ÷ (fetch+extract+store+other) phase_ms — the same
definition behind the Phase 1 attempt-1 "93%" figure. The
superseded "~38% post-R3" figure is **not reproduced** under this
definition and must not be quoted as current; like-for-like
subcounter sums per page are ~35–38 worker-ms now (tx ~29–32,
claim ~5.5–6.6, blob ~0 from rename-only blobs) vs ~47.8 post-R3
(blob 22.1 / claim 17.9 / tx 7.8) — blob and claim costs fell,
tx dominates. Decision: **carry as measured residual into the
exit evidence** with these numbers; the store write path remains
the standing bottleneck (~29–32 worker-ms/page in tx).

**Batch 0 evidence:** Rust CI green at `a8f6e5b` (run
[50023357993](https://github.com/20Youssef10/nyx/actions/runs/50023357993):
lint/test/msrv/gen all success; earlier reds were fmt/clippy
cascades plus one real compile error in the new sync extract
error wrap, fixed in `0cd0958` — named here per close-out
discipline). Store-contract green (above). `s3-spike.yml` runs
49781647768 / 50024302727 are red by design on the legacy legs
(main-leg WebRTC leak, 6 packets) — verdicts above are read from
the R1/R12 markers, not the job colour.

**Remaining for Batch 1 entry:** security delta re-review of
R2+R4 (separate record; Batch 1 waits on it plus the
session-wiring Gate B conditions). Residuals carried: R1
environment-incapable (non-claim shipped), R4 rotation race
(documented), R7 measured residual (numbers above), sync-map
request-counting remainder (documented in code).

### Batch 1 status — entered (17 December 2026)

Entry conditions discharged: Batch 0 complete (above); security
delta review verdict **YES** clearing Batch 1 entry
([`reviews/security-batch0-delta.md`](reviews/security-batch0-delta.md));
QA evidence verification accurate
([`reviews/qa-batch0-evidence.md`](reviews/qa-batch0-evidence.md)).
The session-wiring Gate B conditions (R3) are implemented inside
this batch **before** any wiring (see the Gate B evidence record
appended at batch close). R12 disclosure clause added to the
Batch 0 summary above (17 Dec 2026): the probe's ≥60-frame bar
failed in-log; PARTIAL PASS is the §7.2 mapping.

**FR-22 disposition (Item 0, recorded before implementation).**
All twelve actions are built in Batch 1; none deferred. The core
seven are contract-tested on pinned Chromium through the proxy
path as the batch gate, and the remaining five are built and
contract-tested in the same suite (adapter primitives exist for
each; deferring buildable actions would only move the cost):

| Action | Disposition | One-line reason |
|---|---|---|
| `navigate` | Build, contract-tested (core) | Existing gated navigate path; typed outcome adds final URL |
| `click` | Build, contract-tested (core) | Trusted-input click exists on the adapter |
| `fill` | Build, contract-tested (core) | Trusted-input fill exists; env/credential value classes gated (§2) |
| `wait_for` | Build, contract-tested (core) | Poll-until-visible exists; widened to typed targets |
| `extract` | Build, contract-tested (core) | Page content + existing ladder; snapshot attribution per R9 |
| `screenshot` | Build, contract-tested (core) | Adapter screenshot exists; typed format/full-page added |
| `evaluate` | Build, contract-tested (core) | Behind the `session:evaluate` consequential class (Gate B) |
| `select` | Build, contract-tested | Native `<select>` value+change dispatch below the trait |
| `hover` | Build, contract-tested | Adapter hover (mouse move) exists below the trait |
| `scroll` | Build, contract-tested | Top/bottom/target/amount below the trait |
| `press_key` | Build, contract-tested | CDP `Input.dispatchKeyEvent` below the trait |
| `assert` | Build, contract-tested | Selector-visible/text/url conditions over dump+content |

**Recording → script disposition:** build in Batch 1 (Item 6),
exported from the durable ActionLog. Steps for navigate, click,
select, hover, scroll, press_key, wait_for, extract, screenshot,
assert, checkpoint and list round-trip as script steps; fill,
evaluate and credential steps are emitted as **recorded gaps**
(the log is redacted by design, so no value or script body is
invented on export). Replay determinism is stated precisely in
Item 6: same script over the same starting page state yields the
same ActionLog shape (kinds, targets, statuses); no determinism
is claimed against a live, changing site.

**FR-21 `cdp_endpoint` attach disposition:** build in Batch 1
behind the session-wiring Gate B consequential class (chief
ruling F-4: IN for v1). Rules: `session:cdp` scope required;
endpoint must exactly match the operator allow-list; `wss://`
required off-loopback; loopback attach owner-only; attach audited
fail-closed; credentialed profiles over external endpoints stay
denied (Batch 2 classes). Deferral is not taken.

**Consequential classes in this batch (Gate B):** `evaluate` and
cdp attach are implemented with fail-closed audit (§2.2).
Credential-fill and profile-mount classes **fail closed**
(denied, audited, counted) until Batch 2 lands the vault/profile
machinery — no silent pass, no fake success.

**Batch 1 outcome (27 December 2026): session core landed behind
the session-wiring Gate B; stubs wired only where gate evidence
exists.** Commits: `054cd82` (Batch 0 reviews), `4c983f3` (Item 0
dispositions + R12 ≥60-bar disclosure), `b09893a` (Items 1–3:
`nyx-iface` typed schemas, store schema v7, `nyx-render` typed
surface, new `nyx-session` crate), `9af30a0` (Items 4–7: Gate B +
MCP/REST/CLI wiring, script YAML + recording export, `NYX_IN_NS`
token, contract suites), then CI-fix commits `629b67c`…`90db4e0`
(fifteen small fixes driven by CI: fmt/clippy, lockfile harvest
via the gen artefact, schema-v7 conditional indexes for partial
fixtures, a trait self-call recursion in the driver adapter), and
`cc85844` (regenerated OpenAPI/MCP/SDK artefacts + harvested
`Cargo.lock`). Rust CI green at `90db4e0`: run
[52049815694](https://github.com/20Youssef10/nyx/actions/runs/52049815694)
(lint incl. dep-direction, test, MSRV 1.94, gen — all success).
Item-group push count: Items 1–3 two pushes; Items 4–7 exceeded
the six-push reporting threshold (see run log) — recorded here
per the batch brief rather than silently.

**Wiring map (live vs honest 503).** Live where a session factory
is attached: REST `POST /v1/sessions`,
`POST /v1/sessions/{id}/actions`, `POST /v1/sessions/{id}/close`;
MCP `session_create`/`session_act`/`session_close` (evaluate and
cdp/profile batches elicitation-gated via the existing MRTR gate);
CLI `session create` and `session run <script.yaml>` (embedded
one-shot hosts). `nyx serve` attaches the default Chromium factory
when a browser is discoverable; stdio `nyx mcp` hosts sessions
engine-direct for its process lifetime through the same service.
Hosts built without a factory (test harnesses, browser-less
installs) return honest `configuration_required` (503) on every
session route — never hidden, never fake-success.
`answer`/`search` stubs untouched (Batch 4). CLI `session watch`
stays v1.1. `mcp_surface.rs` stub assertions updated in the same
change (session tools now assert the factory-less 503 honestly;
the full CRUD against a real browser is the pinned-Chromium
contract suite).

**QA micro-fix record (Batch 0 §C): test extended, prose kept.**
`stdio_principal_revoked_and_owner_via_agent_are_audited`
(`crates/nyx-cli/tests/mcp_stdio_audit.rs`) now covers the revoked
and owner-via-agent branches with store-row assertions. The TTY
branch (`--as-owner` off-TTY) is environment-dependent in CI and
remains covered by code inspection against the `tty_required`
detail in `mcp_principal`; the PHASE3.md Batch 0 claim stands as
written (success/failure rows audited on every branch).

#### Session-wiring Gate B evidence record (R3)

Implemented **before** wiring (Items 2–3 landed in `b09893a`
ahead of the Item 5 handlers in `9af30a0`). Named contract tests
(`crates/nyx-session/tests/gate_b.rs`, hermetic fake driver;
browser legs in `session_contract.rs`):

| Gate condition | Test |
|---|---|
| `evaluate` without grant → denied + audited, driver never reached | `gate_b_evaluate_without_grant_denied_and_audited` |
| Page-content-injected `evaluate` → denied + audited (content is `untrusted_web_content`, never authority) | `gate_b_page_injected_evaluate_denied_and_audited` |
| Grant revoked mid-session → next consequential action denied + audited; session survives ordinary actions | `gate_b_revoked_grant_mid_session_denied_and_audited` |
| Audit-append failure on `evaluate` → fail-closed (`AuditUnavailable`, denial counted, driver never reached) | `gate_b_audit_failure_on_evaluate_fails_closed` |
| Cross-principal act/close → not-found (no existence leak) | `multi_principal_isolation_cross_principal_not_found` |
| Session-created snapshot carries session+principal; recall-visible to creator only (R9) | `snapshot_attribution_session_created_carries_ids` |
| TTL/caps recorded and enforced at create (budget clamps) | `ttl_and_caps_enforced` |

Consequential classes: `evaluate` and cdp attach fail closed on
audit-append failure (§2.2 tightening of R4's fail-visible posture,
as the security delta anticipated). Credential-fill and
profile-mount classes deny + count + audit (`configuration_required`
until Batch 2). Per-action grant re-checks re-read the live
principal row and the session grant rows, so mid-session
expiry/revocation is effective on the very next action.
Pinned-Chromium legs (`session_contract.rs`):
`session_core_actions_contract` (all twelve actions over the proxy
path on fixture pages, dump shape, fingerprint-checked ref click,
stale-ref typed failure with fresh dump, ActionLog completeness
incl. denied actions, R9 visibility, idempotent close).

**Security re-review pointer:** chief to brief a delta review of
Gate B before Batch 2 (record slot:
`docs/phase3/reviews/security-batch1-gateb.md` — to be created by
that review; this batch does not pre-write its verdict).

**Residuals carried:** (a) CDP-attached traffic does not traverse
the Nyx filtering proxy (endpoint operator's policy; Nyx grant +
robots pre-checks still run on navigations it initiates — the
documented FR-21 residual); (b) select/text/aria resolution uses a
page-side JS assist below the trait after fingerprint-checked
resolution (no synthetic-click shortcut; trusted input remains the
dispatch); (c) recording→script emits fills/evaluates/credentials
as recorded gaps by design (redacted log); (d) `NYX_IN_NS` guard is
now a per-launch token (Item 7) — `launch_isolated_linux` remains
test-only with no production callers; (e) session ActionLog append
failures are logged (R4 visibility) but ordinary actions already
audited proceed — only consequential classes fail closed, per §2.2.

### Batch 2 status

_Entered 27 December 2026 (entry conditions below; Items 1–5 in
flight against `9298f21` + the rustfmt fix `40dc3b8`)._

**Entry conditions (security Gate B §9, landed before any
credential/profile surface widens).** E1 — `budget.pages` enforced
at act time (`bc68539`): page-consuming actions (`navigate`,
`extract`, `screenshot`, `evaluate`; `SessionAction::is_page_consuming`
in `nyx-iface`) are checked before dispatch against the stored count
plus the running batch delta; over-budget → typed `budget_exceeded`
(429) denial, audited, driver never reached; non-consuming actions
unaffected; a page is consumed by a *successful* page-consuming
action. Test: `ttl_and_caps_enforced` extended from recorded-fields
to real enforcement (cap reached → denial, driver counters frozen,
deny audit row, stored `pages_used == 1`, intra-batch overshoot
denied) — satisfying the QA delta's rename-or-extend smallest fix by
extending. E2 — denied-action audit asymmetry closed fail-closed
(`9298f21`, chief preference): consequential-class denials
(`evaluate`/credential/profile classes) write their deny rows with
`fail_closed=true`; an append failure surfaces typed
`AuditUnavailable` (counted in `denied_count`) while the action
remains denied — enforcement never depends on the row. No
deadlock/recursion risk was found (the audit sink is a store append
only and `deny` never runs under the live-session lock); the
semantics are recorded in the `deny` doc comment and proven by
`gate_b_audit_failure_on_denied_evaluate_surfaces_audit_unavailable`
(driver counter stays 0 through both the fail-closed refusal and
the subsequent typed denial). Ordinary-class denials keep the R4
visible-not-closed posture, unchanged.

**Item 1 — crypto selection (verified 27 December 2026 against the
crates.io API, before any vault code).** Adopted: in-tree
`argon2 =0.6.0` (workspace pin, `Cargo.lock`; MIT OR Apache-2.0,
rust-version 1.85, RustCrypto password-hashes) for the passphrase
KDF (Argon2id, parameters recorded in the vault header, upgradeable
by re-wrap) + **`chacha20poly1305 =0.11.0`** (Apache-2.0 OR MIT,
rust-version 1.85 ≤ MSRV 1.94, RustCrypto AEADs, published
2026-06-28; deps `aead ^0.6`, `chacha20 ^0.10`, `cipher ^0.5`,
`poly1305 ^0.9`) for XChaCha20-Poly1305 record sealing +
**`hkdf =0.13.0`** (MIT OR Apache-2.0, rust-version 1.85, RustCrypto
KDFs, published 2026-03-30; dep `hmac ^0.13`, pairs with the
in-tree `sha2 0.11`) for per-record/per-profile subkeys +
**`zeroize =1.9.0`** (Apache-2.0 OR MIT, rust-version 1.85,
published 2026-06-12) for key/secret material hygiene. Sources:
`https://crates.io/api/v1/crates/chacha20poly1305/0.11.0`,
`…/hkdf/0.13.0`, `…/zeroize/1.9.0`, `…/argon2/0.6.0` (all fetched
27 December 2026). Rejected: **`age` 0.13.0** (verified clean —
MIT OR Apache-2.0, rust-version 1.87, published 2026-12-01 — but
rejected on fit: a whole-file format with a scrypt stanza, not
header-recorded Argon2id parameters, and a heavier per-record
story than the sealed-blob design); **libsodium sealed boxes**
(architecture §3.1 option C: FFI + native-lib linking cost on every
platform cell; not verified because not adopted). Rationale:
smallest new-dep surface atop already-verified in-tree primitives,
safe Rust under the workspace `unsafe_code = forbid` lint, params
ratchet upward on re-seal and are never silently weakened.

**Item 2 — `nyx-vault` + store schema v8 (`a129088`, fmt `9008084`).**
New crate `nyx-vault`: versioned header `{magic, version, kdf
params (Argon2id m/t/p + salt), AEAD id, wrapped master key}`
stored as the `vault_meta` singleton; per-secret and per-profile
HKDF-SHA256 subkeys with context+AAD binding; sealed blobs are
`nonce ‖ ciphertext+tag` and are the only bytes the store ever
holds. Owner-only lifecycle (`initialise`/`unlock`/`lock`/
`rotate_passphrase` re-wrap with ratcheted params, `set_secret`
with mandatory origin binding, describe-only list, delete);
agent principals can neither manage nor unlock (typed
`PermissionDenied`; locked leases `VaultError::Locked`). Session
surface is the narrow `CredentialProvider` lease trait plus
`ProfileProvider` — no passphrase/KDF types cross into
`nyx-session` (dep-direction gate green). Store v8 (both
backends): `vault_meta`, `vault_secrets`, `profiles`,
`profile_principals`. Tests (`crates/nyx-vault/tests/vault.rs`):
`seal_unseal_roundtrip_and_describe_only`,
`wrong_passphrase_and_tamper_are_indistinguishable` (same variant
and message for wrong passphrase, tampered record, and tampered
header), `locked_vault_denies_typed`,
`kdf_params_upgrade_on_rotate` (old passphrase dead, new params
in header, records intact), `agent_principals_cannot_manage_vault`,
`profile_state_sealed_roundtrip` (incl. cross-profile transplant
rejection via AAD).

**Item 3 — profiles (`259655d`; adapter ensure-page in
`f638b40`).** Profile entity + ACL in store v8; mount is the
`profile:mount` consequential class: scope + ACL check,
fail-closed `session.profile.mount` audit before any driver
builds, attenuated per-session grant (constrained to the profile
id), per-action re-check (live principal + grant + ACL) in
`execute_one`. Credentialed profile + `session:cdp` together is a
hard deny (`credentialed_profile_cdp_denied` audit detail, no
driver launched). Persistence is storage-state export/import
(`BrowserRuntime::export_storage_state` / `import_cookies` /
`import_local_storage` below the trait; CDP `Storage.getCookies`/
`setCookies` for all cookies incl. HttpOnly, JS localStorage for
the current origin), sealed under the per-profile subkey at
save-on-close and checkpoint, imported at mount/recovery behind
gated navigations to each recorded origin. Each session launch is
a dedicated browser process (process-per-profile by
construction). Tests:
`profile_mount_roundtrip_isolation_and_cdp_hard_deny` (hermetic
roundtrip, cross-principal denial launches nothing, CDP hard
deny audited) and the pinned-Chromium leg below.

**Item 4 — credential use (`f638b40`).** `fill_credential` (and
`fill` with a credential value) is live behind `credential:use`:
live grant re-check → origin-bound one-time lease from the
vault → fail-closed `session.action.credential_fill` audit
(alias/key/origin/lease id/sealed fingerprint only) → trusted-
input fill; the value never enters results, logs, or page JS.
Locked/unconfigured/mismatch/unknown/tamper deny typed
(`configuration_required` / `credential_origin_mismatch` /
`credential_not_found` / `credential_unavailable`), audited
fail-closed, counted. The Batch 1 redactor is extended to
credential payloads (stray value keys stripped defensively;
payloads are reference-only by construction). Surfaces:
REST owner-only vault lifecycle (`POST/GET/DELETE
/v1/vault/secrets[/{alias}/{key}]`, `POST /v1/vault/rotate`,
`POST/GET /v1/profiles`, `POST /v1/profiles/{id}/grant`; values
in request bodies only, describe-only responses, management
audited without values) and CLI `nyx vault init|set|list|delete|
rotate` + `nyx profile create|ls|grant` (passphrase/value from
env or TTY, never argv). `nyx serve` and CLI session hosts
attach the vault providers (env unlock at startup; locked hosts
deny typed). MCP gained **no** vault tools: credential actions
remain reference-only and ride the pre-existing elicitation gate
(`consequential_scope` covers `credential:use`/`profile:mount`
since Batch 1). Crash-replay: `crash_session` supervisor hook +
`recover_session` — respawn, re-import profile, replay
declared-safe journal actions through `act` (grants/budgets
re-checked); `fill`/`type`/`evaluate`/`fill_credential` are
recorded gaps, never auto-replayed. Tests:
`credential_fill_materialises_only_into_driver_and_sentinel_sweep_clean`,
`credential_fill_without_grant_denied_and_audited_not_reaching_driver`,
`credential_fill_locked_vault_denies_configuration_required`,
`crash_replay_skips_credential_and_evaluate_with_gaps` (harness
kill, recovered driver receives no fill, exactly one journal
credential row), and
`profile_storage_roundtrip_and_credential_fill_contract`
(pinned Chromium through the proxy).

**Item 5 — QA fixes (`7cf223e` + Item 4 tests).** Sentinel-fill
recording-export test: `sentinel_fill_recording_export_has_gap_and_no_value`
(literal sentinel fill reaches the driver, export YAML carries
no trace, fill is a recorded gap). PG/SQLite fresh-schema
assert: `fresh_schema_version_is_current`
(`crates/nyx-store/tests/contract.rs`) — exact `[1..=8]` on a
fresh SQLite DB incl. v8 tables; current-version (v8 present
and maximal) on the Postgres leg. Store-contract dispatch at
`54ba36e`: run [52073469620](https://github.com/20Youssef10/nyx/actions/runs/52073469620)
— **success** (Postgres + SeaweedFS job).

**Sentinel sweep (evidence).** Sentinel values
(`SENTINEL-SECRET-99` hermetic, `SENTINEL-CRED-CONTRACT-5`
Chromium, `SENTINEL-FILL-77` literal fill) asserted absent from:
ActionLog payloads/args_hash/result rows — pass; persistent
audit rows (action/target/detail) — pass; element dumps
(hermetic fake dump and Chromium dump JSON searched) — pass;
recording→script export YAML — pass (fills/credentials/
evaluates emitted as gaps); DB rows (sealed secret bytes and
sealed profile state searched byte-wise) — pass; error strings
(origin-mismatch message asserted clean) — pass. The only
materialisation points are the trusted-input fill itself and,
in the Chromium contract leg only, an owner-granted `evaluate`
readback held in memory (never persisted: ActionLog result rows
carry ids/status only).

**Claim boundary (Batch 2, as implemented).** Claimed:
cookie+localStorage persistence across sessions on the pinned
Chromium build, via sealed storage-state snapshot
(`Capabilities.profiles` true on managed launches; false on CDP
attach/unlaunched). Export scope stated plainly: all cookies
plus the localStorage of the page's current origin at export
time. IndexedDB status verbatim: **IndexedDB restore is
unimplemented in Batch 2 — the profile record carries an
`experimental_indexeddb` label (default false) only; no
IndexedDB export/import exists, nothing is claimed in the
capability surface or docs, and the flag is never flipped by
default** (Phase 1 Spike S3 records were re-read at entry;
no CI fixture probe of IndexedDB restore was added, so per the
S3 boundary it stays unimplemented and unclaimed).

**R10 touch log: none.** No Batch 2 commit touches webhook code
(`nyx-jobs` webhooks / store webhook rows are unchanged in
`c1a3a8b..HEAD`); webhook secrets remain plaintext at rest
under the accepted R10 tradeoff and were **not** migrated into
the vault.

**Run log (append-only; real IDs).** `52052520599` @`9298f21`
lint fail (2 rustfmt hunks), test/MSRV/gen pass →
`40dc3b8` rustfmt; `52060054269` @`40dc3b8` **success** (all) →
`52060707308` @`a129088` fail (stale lock `--locked` + vault/store
rustfmt) → `52061846961` @`7cf223e` fail (`Eq` over `f64` expiry
+ Item 3/4 rustfmt) → `52062343415` @`e1d690d` fail (E0034 ×3
storage-state ambiguity) → `52062677526` @`faea444` fail (E0004
MCP `SessionError` match) → `52063152107` @`ea48687` fail (E0308
×2 server) → `52063709665` @`7bdbd6a` fail (gen clean-tree only;
artefact harvested at `3f2eb50`: Cargo.lock +
OpenAPI/SDK models) → `52064183253` @`3f2eb50`
test/MSRV/gen success, lint fail (2× `doc_lazy_continuation`) →
`52071153639` @`1cdeb70` lint fail (4× deprecated
`Array::from_slice`, `is_multiple_of`) → `52071688977` @`c56ddc8`
cancelled by successor push (lint had failed on `nyx-render`:
`manual_async_fn` + 3× noop `Browser` clone) → `52072087537`
@`0e210a1` lint fail (1 unused test binding), gen success →
`52072748002` @`54ba36e` **success (lint/test/MSRV/gen)** →
store-contract `52073469620` @`54ba36e` **success**.

**Push counts (reported per discipline, not silently).**
Batch 2 pushes to origin: 1 = Step 0 + E1/E2 (`1cee068`…`9298f21`);
2 = rustfmt (`40dc3b8`); 3 = Item 1 + Item 2 (`57d1077`,
`a129088`); 4 = Items 3–5 (`9008084`…`7cf223e`); 5 = `Eq`/fmt
(`e1d690d`); 6 = UFCS (`faea444`); 7 = MCP arm (`ea48687`);
8 = server/CLI fixes (`7bdbd6a`); 9 = harvest (`3f2eb50`);
10 = lint roots (`1cdeb70`); 11 = vault clippy (`c56ddc8`);
12 = render clippy (`0e210a1`); 13 = test clippy (`54ba36e`);
14 = this docs close-out. Items 3–5 as a group took pushes
4–13 (10 pushes): the >4-push guideline was exceeded with a
named root cause per push above (compile frontier advancing
crate by crate under the no-local-build rule; no oscillation).
Items 1–2 took pushes 3–4. No push was made without reading the
preceding run's diagnostics.

> **Correction note (27 December 2026, Batch 3 Step 0 — appended, not
> rewritten).** The QA Batch 2 delta review
> ([`reviews/qa-batch2-delta.md`](reviews/qa-batch2-delta.md)) verified
> the Batch 2 run log's mechanism (named root cause per push, run IDs
> traced on GitHub) but contradicted its arithmetic: `c1a3a8b..a70c3f6`
> contains **20 commits**, and the Items 3–5 group took **approximately
> 15 pushes**, not the 14 total / 10 for Items 3–5 stated above. The
> corrected figures govern; the per-push root-cause chain above is
> retained unchanged. The security Batch 2 delta review
> ([`reviews/security-batch2-delta.md`](reviews/security-batch2-delta.md))
> signs off Batch 2 (**YES**) and clears Batch 3 entry with the two
> conditions recorded at the head of the Batch 3 status below (KDF
> header floors; `recover_session` ACL/grant re-check). QA likewise
> clears the Batch 3 technical gate with the push-count correction as
> its one bookkeeping fix, discharged by this note.

**Residuals carried.** (a) IndexedDB unimplemented/unclaimed
(label only, above). (b) Storage-state export captures
current-origin localStorage only (cookies are context-wide).
(c) Mount-import navigations are not charged to `budget.pages`.
(d) Crash-replay v0 replays the full safe journal in order (not
checkpoint-windowed); profile snapshots are taken at checkpoint
and close-save; no exactly-once claim for live-site effects.
(e) Passphrase rotation re-wraps the same master key (records
untouched, old passphrase dead immediately); fresh-master
re-seal rotation is not implemented. (f) REST vault unlock is
env-based per request/host startup (`NYX_VAULT_PASSPHRASE`,
owner-local processes only); stdio-MCP session attach is
unchanged from Batch 1. (g) FR-21 CDP proxy-bypass residual and
R1/R5/R7/R9/R10/R11 carry unchanged. Security/QA delta reviews
for Batch 2 are briefed separately by the chief (record slots
under `docs/phase3/reviews/`); this batch pre-writes no verdict.

### Batch 3 status

_Entered 27 December 2026. Entry is clear on the Batch 2 reviews
above ([security YES](reviews/security-batch2-delta.md),
[QA technical gate](reviews/qa-batch2-delta.md)), subject to the two
entry conditions below landing **before** any ladder work._

**Entry conditions (security Batch 2 delta §1/§4/§8 preview).**
**C1 — KDF header floors:** vault header KDF parameters are validated
on read in `nyx-vault` — Argon2id memory/time/parallelism at or below
the adopted 64 MiB / t=3 / p=2 profile is the floor (a header below
any floor dimension is a downgrade and rejected typed), parameters
above a sane ceiling are rejected as a denial-of-service shape, and
the `algo` field is pinned to `argon2id` (unknown algorithm rejected
typed). **C2 — recovery re-check:** `recover_session` re-imports
profile state only after re-validating the live principal, the
profile ACL grant, and the attenuated session `profile:mount` grant —
the same checks as the mount and per-action (`execute_one`) paths.
A grant revoked while the session was down denies recovery with no
storage-state import and an audit row. A recipe surface must also
never widen without the §8 allowlist gates (security §8): recipe
strategies stay inside the deterministic allowlist, no executable /
script / plugin content in recipe storage, on write and on read.

**F-1 boundary (chief arbitration appendix, restated).** No public
recipe import surface ships in Batch 3: there is no §8 amendment and
no further arbitration adopting FR-20 import into v1. Internal
serialised recipes (store rows, pinned artefacts consumed inside one
installation) and file **export** are in scope; a user-facing import
API (CLI `recipe import`, REST `POST /v1/recipes/import`) is **not**
built in this batch — the store-load path for internally produced
artefacts is the boundary.


**Step 0 (27 December 2026, `ae824b9`).** Both Batch 2 reviews
committed; push-count correction appended (20 commits in
`c1a3a8b..a70c3f6`; Items 3–5 ≈15 pushes — see the dated correction
note in the Batch 2 run log). No history rewritten.

**Entry conditions C1+C2 landed (`6c22093`; test fix `bda8df1`).**
C1: `nyx-vault` validates header KDF parameters on every read —
floors at the adopted Argon2id profile (m ≥ 65,536 KiB, t ≥ 3,
p ≥ 2; below any dimension = downgrade reject typed
`InvalidHeader`), ceilings m ≤ 1,048,576 KiB, t ≤ 16, p ≤ 8
(above = DoS-shape reject before derivation), `algo` pinned to
`argon2id`; `initialise`/`rotate_passphrase` refuse out-of-bounds
parameters so a below-floor header cannot be written either.
Test: `kdf_header_floors_reject_downgrade_inflation_and_unknown_algo`
(below-floor m and t/p, inflated m, wrong algo all typed-reject;
restored legitimate header opens; refused rotation leaves the
header byte-identical; below-floor initialise writes nothing).
C2: `verify_profile_restore` in `nyx-session` (live attenuated
`profile:mount` session grant incl. profile constraint + live
profile ACL re-read, denied fail-closed audited as
`session.profile.mount`) is enforced *inside*
`import_profile_into` before any sealed state loads, so both
restore paths are covered; `recover_session` additionally
re-reads the live principal first (revoked = audited
`session.recover` deny before any driver launch) and re-verifies
before launch. Test:
`recovery_denied_when_profile_grant_revoked_during_downtime`
(grant revoked while crashed → typed `ScopeMissing`, no recovery
driver launched/imported, deny audit row with
`restore_grant_missing_or_revoked`; positive control re-issue
recovers and imports cookies+localStorage).

**Item 1 — deterministic strategy ops (`c24458a`, fixes below).**
New `semantic` rung in `nyx-extract`: a pure function
(snapshot DOM, schema, pipeline version 0.3.0). Contract: field
candidates from label/value structures (`dt/dd`, `th/td`,
`label-for`, `strong`-label runs, leaf `Label: value`), schema.org
signals (`itemprop` microdata incl. `articleSection`, `data-field`
hooks; JSON-LD proper stays the preceding `jsonld` rung), id/class
hook tokens, table-header mapping (first data row; all rows for
array fields), h1 proximity for title-like fields, and typed
patterns (currency, ISO date, `N / 5` rating) on short leaf text.
Labels/fields compare under one pinned normalisation plus a
versioned in-code synonym table — no learned weights, clocks, or
RNG anywhere at runtime. Claims resolve in the total order
(confidence desc, field asc, node path asc); confidence is the
mean winning score; provenance `selector` is the winning node's
path. Ladder precedence in `auto` (pinned): css → xpath → jsonld
→ semantic → heuristic (pinned recipe only) → `llm:`/`plugin:`
(never implicit). Determinism re-audit of the v0 rungs: schema
fields processed in canonical sorted order, JSON-LD object
traversal key-sorted, xpath dedupe order-preserving, missing
required lists sorted. Provenance on every record carries
strategy + selector + confidence, plus the additive `recipe_hash`
(`nyx-iface::Provenance`, absent when no recipe applied); missing
fields stay absent (never null-invented).

**Item 2 — heuristic learning meta-op + recipe store.**
`learn_recipe` (pure core, `c24458a`): frozen snapshot set sorted
canonically by `(snapshot_id, bytes)`; per snapshot the semantic
winning claim per field; a field is learned at ≥50% support;
locator generalisation tries `#id`, `tag[data-*]`, `tag.class…`,
then positional `:nth-of-type` path — first candidate reproducing
the semantic value in every supporting snapshot at full
confidence, else most-common candidate (ties lexicographic) at
halved confidence. Artefact format v1 (`Recipe`):
`{recipe_id, recipe_hash, version, pipeline_version,
schema_hash, source_snapshots, learner_version, licence,
fields{selector,strategy,confidence,support}}` — no timestamp in
the hashed content, so identical frozen inputs yield a
byte-identical artefact (proven by
`learner_is_byte_deterministic_and_recipe_applies_to_held_out_page`:
two learns byte-equal, hash-equal, held-out page extracts via the
pinned recipe with `heuristic`+`recipe_hash` provenance, double
application byte-identical). `recipe_hash` = SHA-256 over the
canonical serialisation (keys sorted at every level) of all
fields except `recipe_id`/`recipe_hash`. Runtime application is
the pure `heuristic` rung parameterised by the pinned recipe.
Store schema **v9** (`0783eca`, both backends): `recipe_versions
(id, version, recipe_hash, artefact_json, provenance_json,
created_at)`; fresh asserts extended to `[1..=9]` (SQLite exact,
Postgres current-max) plus SQLite v8→v9 upgrade/row-preservation
test (`v8_database_upgrades_to_v9_recipes`) and the PG fresh leg
in store-contract (below). ALLOWLIST on write and read: store
write validation (JSON shape, forbidden executable keys,
per-field strategy ∈ {css,xpath,jsonld,semantic}, id/hash
agreement) plus typed `parse_recipe_json` on every read/apply
(`deny_unknown_fields`, forbidden-key sweep, selector sanity,
hash pin). Rejection matrix tests: script-bearing, plugin
strategy, unknown strategy, tampered hash, malformed JSON
(`nyx-extract` unit/integration + store contract
`recipe_versions_roundtrip_and_allowlist`). File export/import
roundtrip is proven for the *internal* format (export → parse →
equal artefact); **no public import API ships** (F-1 above).

**Item 3 — frozen 60-target suite + F1 (`11834fb` freeze,
`c53d77a` harness).** Freeze commit `11834fb` (manifest
`bench/corpora/f1-suite/targets.json`, `suite_id
nyxbench-f1-suite-v1`, sha256 per page) landed **before** the
harness commit and before any scoring run (first scored runs are
the Rust test job and bench-exit dispatch at `c53d77a`).
Composition: 5 classes × 12 targets — product-detail, article,
listing-table (target = first data row; decoy second rows
planted), docs-like, event-detail — each with 4 template variants
exercising dl/labels, JSON-LD, microdata/class hooks, and table
mappings; adversarial extras (warranty/tags/filed-under labels,
decoy rows, one missing-availability product) carry no gold
counterpart. Gold was authored by hand from page content (values
fixed as source data in `generate_suite.py`, never read from
extractor output). Leakage rules: the 15-page training set
(3/class, `training/`) is disjoint by id and path from the 60
targets and the harness *enforces* disjointness and manifest
sha256s before scoring; suite pages never enter the learner.
**F1 definition frozen (`f1-definition-v1`, declared in the
manifest):** per target a field is TP iff present in gold and
produced with exactly equal post-coercion value; headline
precision/recall/F1 are **micro over fields** across all 60
targets (per-class figures micro within class; macro F1 is a
secondary diagnostic only); FP = produced non-TP (wrong value or
invented); **invented** = produced keys with no gold counterpart,
counted separately and gated at zero; threshold F1 ≥ 0.95;
produced records come from `auto` with the per-class learned
recipe pinned; the harness double-runs the suite and requires
identical outputs and recipe-hash set. First frozen score
(bench-exit run 52518944832 @`c53d77a`, artefact
`nyxbench-f1-suite-52518944832`, scores.json verbatim):

| Scope | TP | FP | FN | Precision | Recall | F1 |
|---|---|---|---|---|---|---|
| **micro (headline)** | 245 | 0 | 0 | 1.0 | 1.0 | **1.0** |
| product-detail | 53 | 0 | 0 | 1.0 | 1.0 | 1.0 |
| article | 48 | 0 | 0 | 1.0 | 1.0 | 1.0 |
| listing-table | 48 | 0 | 0 | 1.0 | 1.0 | 1.0 |
| docs-like | 48 | 0 | 0 | 1.0 | 1.0 | 1.0 |
| event-detail | 48 | 0 | 0 | 1.0 | 1.0 | 1.0 |

Macro F1 1.0; invented fields **0**; determinism **true**; learned
recipe hashes (5, one per class) in the artefact. Honest bound:
these are hand-authored fixture pages with explicit
labels/microdata/JSON-LD — the score evidences criterion 1 *on
the frozen suite as defined*; whether it discharges roadmap
criterion 1 is for chief arbitration at Batch 6 (no exit language
here). The same assertion runs in the normal Rust test job
(`frozen_suite_scores_above_threshold_with_zero_invented`), so
regressions fail CI on the frozen definition.

**Item 4 — plugin slot (`c24458a`).** `nyx-plugin-api`:
`StrategySlot: Send+Sync` plus a `StrategySlotRegistry`
(BTreeMap; register/get/ids). No WASM, no loading: an
unregistered `plugin:<id>` yields empty records with
`failed: configuration_required: plugin strategy … is not
registered on this host` (advertised, honest, `llm:` likewise
until Batch 4); a registered in-tree strategy runs as an ordinary
deterministic rung (`plugin_slot_registered_runs_unregistered_is_configuration_required`
projects only schema fields — slot extras are not invented into
records). The learner only ever emits `css` locators and the
allowlist rejects `plugin:` in recipes (tests above).

**Item 5 — surfaces (`3f20e87`, `454fec1`, harvest `6b73016`).**
CLI: `nyx recipe learn --schema <file> <files…>`, `recipe ls`,
`recipe show <id>` (store-load with full re-validation),
`recipe export <id> --out <file>` — export only, no `import`
command (F-1). REST (architecture §4 read side): `GET /v1/recipes`
(describe-only list) and `GET /v1/recipes/{id}` (latest artefact,
re-validated on read; tampered rows are typed rejections), both
scope `extract`; **no** recipe learn/import REST routes and **no**
new MCP tools (extraction stays data-in/record-out; MCP recipes
would be new power needing Gate-B-style review). Gen diffs
reviewed in-commit: `recipe_hash` on `Provenance`
(`7e38450`: lock edges + OpenAPI/SDK additive field) and the two
recipe GET routes (`6b73016`: openapi.json + TS schema only;
mcp-tools.json and Python models unchanged).

**Run log (append-only; real IDs).** Step 0 + C1/C2 push →
Rust 52075753766 **failure** (E0716 temporary in the C1 test;
lint/test/MSRV cascade, gen success) → `bda8df1` → Rust
52106130806 **success** (all jobs). Item 1/2-core/4 push
`c24458a` → 52106997286 failure (compile: lifetimes, ident
expression, `nyx_iface` scope) → `053e918` → 52312273379 failure
(unused `mut`, `cells_of` lifetime) → `68e187c` → 52510519052
failure (clippy too-many-arguments) → `c46fd74` → 52511246151
failure (tests serialising non-`Serialize` `Record`; stale
`Cargo.lock`) → `3f92dab` + harvest `7e38450` → 52512582532
failure (lint/gen green; one test: rating `"4.5 / 5"` spaced
slash) → `ef6b480` → 52513505103 failure (lint/gen green; learned
positional selectors carried a leading empty segment from the
Document node) → `b1ca9ed` → Rust 52516864679 **success**.
Group A (pre-freeze alias `a230273`, store v9 `0783eca`, freeze
`11834fb`, harness `c53d77a`) one push → Rust 52518022339
**success**; bench-exit F1 dispatch 52518944832 **success**
(artefact above). Item 5 `3f20e87` → Rust 52519016051 failure
(`authorize` `?` conversion in recipe handlers) → `454fec1` →
Rust 52520190673 lint/test/MSRV **success**, gen failure
(clean-tree only: new routes) → harvest `6b73016` → Rust
52521251412 **success** (all jobs). Store-contract dispatch
52520212941 @`454fec1` **success** (Postgres v9 fresh + contract
incl. recipe roundtrip/allowlist). Nightly NyxBench runs during
the Item 1 iteration failed on the same compile roots and are
superseded by the green runs above.

**Push counts (reported per discipline).** Batch 3 pushes:
1 Step 0+C1/C2; 2 C1 test fix; 3 Item 1/2-core/4; 4–9 Item 1 CI
roots (each push's root cause named in the run log above — the
>4-push guideline was exceeded for that group with a converging
compile→clippy→test frontier, no oscillation); 10 group A
(alias+store+freeze+harness); 11 Item 5; 12 Item 5 fix; 13 gen
harvest; 14 this docs entry. 14 pushes total.

> **Correction note (29 December 2026, Batch 4 Step 0 — appended,
> not rewritten).** The QA Batch 3 delta review
> ([`reviews/qa-batch3-delta.md`](reviews/qa-batch3-delta.md))
> verified the Batch 3 run log's mechanism (named root cause per
> push, run IDs traced on GitHub) but contradicted its arithmetic:
> `c1a3a8b..77452bb` contains **39 commits**, not the "14 pushes
> total" stated above — several enumerated pushes bundled multiple
> commits, and the Item 1 CI cascade alone is 7 pushes on top of the
> initial Item 1 push. The corrected figure (39 commits in range)
> governs; the per-push named-root-cause chain above is retained
> unchanged. The security Batch 3 delta review
> ([`reviews/security-batch3-delta.md`](reviews/security-batch3-delta.md))
> signs off Batch 3 (**YES**) and clears Batch 4 entry with the
> inherited conditions recorded there: `llm:` egress only behind
> `llm:egress` + token budgets with provider-reported usage
> authoritative; page content in prompts stays
> `untrusted_web_content` data; and the semantic rung
> password-input exclusion (§5 of that review) lands before LLM
> prompts consume extractions (Batch 4 entry condition B4-E1).
> QA likewise verifies the frozen F1 evidence as worded (245/0/0,
> invented 0 on the frozen suite as defined; criterion-1 discharge
> remains Batch 6 arbitration). Both reviews are committed with
> this note; F-1/F1 numbering is unchanged. No history rewritten.

**Residuals carried.** (a) Recipe *application* on the REST/MCP
extract surfaces is not yet wired: `strategy:"heuristic"` there
honestly returns `configuration_required` (no recipe parameter
exists on `ExtractSpec`); pinned-recipe application works via
`extract_record_with_recipe` (harness, CLI-learned store rows)
with `recipe_hash` in determinism inputs — wiring
recipe_id/hash resolution into the jobs/MCP/server extract paths
is follow-up work needing its own additive surface change.
(b) Mixed-template training sets fall back to most-common
selectors at halved confidence (observed in suite training);
single-template clusters validate at full confidence (unit
tests). (c) The F1 suite is hand-authored labelled fixtures, not
wild-web pages (bound stated above). (d) Batch 2 residuals
(a)–(g) carry unchanged except C1/C2 above; R1/R5/R7/R9/R10/R11
unchanged. Security/QA delta reviews for Batch 3 are briefed by
the chief separately (record slots under `docs/phase3/reviews/`);
this batch pre-writes no verdict and no exit language.

### Batch 4 status

_Entered 29 December 2026 on the Batch 3 reviews above (security
YES with inherited conditions; QA verified with the push-total
correction at Step 0). Entry conditions landed first; every item
below is gated by the green run at `6796a61` (Rust 52540777468 —
lint, gen, MSRV, test all success), the Postgres store-contract
leg (52542063846 @`6796a61` success), and the frozen-suite
regression (bench-exit 52542072473 @`6796a61`, f1-suite leg:
245/0/0, invented 0, determinism true — unchanged). No exit
language: Batch 6 arbitrates Phase 3 exit._

**Step 0 (`b1c43ef`).** Both Batch 3 reviews committed; the
Batch 3 push-count correction appended to the Batch 3 run log
(39 commits in `c1a3a8b..77452bb`, named-root-cause chain
retained).

**Entry conditions B4-E1/B4-E2 (`a750fa0`, test fix `6941767`).**
B4-E1 (security Batch 3 delta §5): `candidate_value_text` — the
crate's sole `value`-attribute harvester (css/heuristic paths
read element text, empty for inputs) — never returns values of
`type=password` inputs or `autocomplete=current-password` /
`new-password` controls; the semantic claim filter drops the
empty result, ordinary labelled inputs unaffected. Test
`password_inputs_are_never_harvested_by_semantic_rung` (labelled
password + autocomplete controls absent, username harvested,
direct helper pin). B4-E2: named test
`llm_rung_without_provider_is_configuration_required` pins the
synchronous ladder's `llm:` as honest `configuration_required`
(and absent from `auto`) until Item 2's accounting landed — the
pin remains true for the sync entry by construction (the wired
rung is the separate async `extract_record_llm`).

**Item 1 — `nyx-llm` crate (`fdb1ccb`, fix `c823b2f`).** Provider
abstraction only (`nyx-llm → nyx-iface`; HTTP inside the crate
only, workspace reqwest rustls). Verified 29 December 2026
against `Cargo.lock` at `77452bb`: reqwest 0.13.5 and
async-trait 0.1.92 are already in the workspace graph via
nyx-fetch/nyx-jobs; `url` is reached via the `reqwest::Url`
re-export — **no new external crates** beyond that existing tree
(licence/MSRV therefore already adopted). Trait shape per
architecture §5.1 (`complete` over `Arc<dyn LlmProvider>` via
async-trait objects; the pseudocode's `impl Future` spelled as
the trait-object-usable form). Providers: OpenAI-compatible
Chat Completions (`/v1/chat/completions`, bearer) and Ollama
native (`/api/chat`). Config resolution: `nyx.toml [llm]`
(file keys + flat `llm.*` lines) under `NYX_LLM_PROVIDER` /
`NYX_LLM_BASE_URL` / `NYX_LLM_MODEL` / `NYX_LLM_API_KEY` /
timeout env (env wins); keys only from operator sources; no
default endpoints (unconfigured = `configuration_required` 503
on every surface); unknown provider id is a typed error at
config load; `https` required off-loopback, `http` loopback
only, enforced at load; timeouts bounded (120s/10s defaults,
600s/60s ceilings); cross-host redirects denied (operator
endpoint is operator trust; DNS uses the normal resolver —
stated in crate docs). Typed error taxonomy (unconfigured /
unknown-provider / invalid-config / auth-rejected /
rate-limited / timeout / provider-5xx / malformed / transport)
carries status + kind only — provider bodies are never echoed
(asserted in the hermetic HTTP contract tests, which run the
real reqwest path against a loopback stub in CI; no external
network). Usage honesty: provider-reported figures are
authoritative; `estimate_tokens` (chars/4) is planning-only;
unreported responses record `reported: false` with `None`
figures, never estimated-as-actual. Dependency direction:
`nyx-extract → nyx-llm` (injected trait object only, §5.1) and
`nyx-llm → nyx-iface` added to `scripts/check-deps.py` — the
iface edge is genuine (`usage_summary()` projects onto
`nyx_iface::LlmUsageSummary`), not decorative.

**Item 2 — `llm_usage` budgets (`843d8e2`, guards `09f90d7`).**
Schema **v10** both backends: `llm_usage` ledger rows
(principal, op, provider, model, reported prompt/completion/
total or NULL + unreported flag, estimated tokens, created_at)
plus `llm_calls`/`llm_tokens` counters on `usage_daily`;
fresh asserts `[1..=10]` (SQLite exact, PG current-max), v9→v10
SQLite upgrade test preserving usage rows, PG fresh/contract
leg green in store-contract 52542063846. **Budget-kind choice:
both kinds end-to-end** — `llm_calls_per_day` *and*
`llm_tokens_per_day` (iface `Budget`, store `BudgetRecord`,
principal create/round-trip, `BudgetStatus`): the registry
support is additive `Option<u64>` fields, so no new-kind
machinery was needed and an untracked kind is never silently
unlimited. Reservation discipline (architecture §5.2 pinned):
atomic pre-flight reserve (1 call + estimated tokens) before
any network call in both backends; settle to provider-reported
actuals; unreported success keeps the reservation as floor;
provider failure/timeout releases. Store contract test covers
contention denial + settle/release arithmetic + reported and
unreported rows. `llm:egress` is required for **all** LLM
egress (answer, `llm:` rung): denial is audited fail-closed
before any network call in the jobs services (`llm.answer` /
`llm.extract` deny rows; scope-denial tests assert the fake
provider call counter stays 0).

**Item 3 — cited `answer` + FR-18 chunking (`25a84d6`).**
Chunking (FR-18 disposition, Flag F-5 — Batch 3 evidence showed
no trivial fold-in, so Batch 4 owns it): `nyx-extract::chunk`
ships **token-window** packing and **structure-aware**
(heading/paragraph) segmentation as pure deterministic ops
(chunk spans are exact source slices; double-run equality
tested). The **semantic-embedding stage is deferred**: FR-18
words it optional via BYO/local model, no local embedding path
exists without new dependencies, and the `answer` contract
does not need it — recorded here and in `chunk.rs`. BM25
keyword filtering ships at the answer retrieval layer where
§5.3 needs it; link/reference compaction is **not** shipped
(prompt chunks carry their URL + text as-is) — recorded
residual. Answer service (`nyx-jobs::answer`, architecture
§5.3): own-corpus scoping (foreign snapshot refs are
not-found, indistinguishable from absent); BM25 top-6 over
512-estimate-token chunks; **pinned refusal floor** — at
least one distinct query content token matched and matched
tokens covering ≥⅓ of the query's content tokens, else the
fixed "Not found in these pages." data result with **no LLM
call** (off-topic test asserts provider calls == 0);
untrusted-delimited prompt assembly (`source_trust:
untrusted_web_content`; injection fixture sits inside the
delimiters, asserted); post-generation citation validation
(every `[n]` must resolve to a retrieved chunk; unresolved
markers stripped and counted in `citations_dropped` — bogus
`[99]` test); `llm_usage` ledger row + `llm_used` audit stamp.
Request types carry no key/provider/model fields and
`deny_unknown_fields` rejects them at parse (tested). The
`url` reference resolves against snapshots already in the
caller's corpus rather than live-fetching (disposition +
residual below). Fake-provider test inventory (all in
`crates/nyx-jobs/tests/answer.rs`): happy-path citations +
reported usage + audit stamp; off-topic refusal (0 calls);
injection fixture inside delimiters; bogus citation stripped;
scope denial before network (0 calls, deny audit row);
unreported settle-keeps-floor; budget exhaustion on second
call; foreign snapshot not-found; provider-error release;
multi-chunk citation offsets; key-in-request rejection.

**Item 4 — `llm:` rung (`f130b5c`).** `extract_record_llm` in
nyx-extract over the injected trait object: opt-in per extract
request, after `heuristic` in ladder order (never in `auto` —
asserted against the F1 suite path `auto` uses); page text
delimited untrusted; schema-constrained projection (extra
model keys dropped — invented fields cannot enter records);
one repair round max, then typed `strategy_failed`; provider
errors typed by kind with no garbage fields. Provenance:
strategy `llm:<provider>`, additive `model` on
`Provenance`/`RecordProvenance`, `recipe_hash` stays `None` —
`llm:` records are **excluded from determinism guarantees**
(extraction-spec split) and the rung lives outside the sync
ladder's determinism claim. Jobs helper mirrors the answer
discipline (scope gate, reservation, settle/release,
`llm-extract` ledger row). Wired on MCP + REST sync extract;
async scrape.batch / session-extract / CLI-extract paths keep
the honest sync-ladder `configuration_required` (residual).

**Item 5 — surfaces/docs (`f5b03d3`, `537251b`, harvest
`e14b72b`).** MCP `answer` → real service (params gain
`snapshot_ids`/`dataset`, `deny_unknown_fields`; unconfigured
hosts still return `configuration_required` — the existing
`mcp_surface` test covers answer+search on an unconfigured
host, and **`search` is untouched, still advertised 503**).
REST `POST /v1/answer` (scope `llm:egress`; foreign refs 404
`not_found`; OpenAPI schemas `AnswerRequest`/`AnswerResult`/
`Citation`/`LlmUsageSummary` additive). CLI `nyx answer
<question> [--snapshot …] [--url] [--dataset] [--json]`
(pattern fits the platform commands; unconfigured exits
honestly exit 3). `nyx doctor` gains an `llm:` line
(configured-or-not with provider/endpoint-host/model; key
presence yes/no only, value never shown — `describe()` carries
no key). Operator docs: README "LLM (BYO endpoint, opt-in)"
section (`[llm]` + `NYX_LLM_*` env, egress-is-operator-choice
stated plainly). Gen artefacts harvested from CI (run
52535704974): lock edges only (no new external crates),
OpenAPI/MCP/SDK diffs additive (2 replaced description lines).

**Run log (append-only; real IDs).** Step 0 push → CI on later
heads superseded. E1/E2 `a750fa0` → Rust 52528845150 failure
(the E1 test's `ElementRef` conversion, E0308) → fix
`6941767`. Items 1+2 push `843d8e2` → Rust 52531013807 failure
(fmt check + stale `--locked` lock) → fmt harvest `765f593` +
Item 3 `25a84d6` → Rust 52532838058 failure (chunk
`rposition` closure E0631 — single root, cascade behind it) →
Item 4 `f130b5c` → Rust 52534149549 failure (reqwest `json`
feature not enabled, E0599 at both provider posts) → manual
JSON bodies `c823b2f` + Item 5 `f5b03d3` → Rust 52534711726
failure (clippy needless-return; jobs `StoreError` clone
E0308) → `a8bd1fa` → Rust 52535704974 failure
(`REFUSAL_TEXT` re-export E0432; gen job green and its
`generated-api` artefact harvested as `e14b72b`) → REFUSAL fix
`11d6817` → Rust 52536893534 failure (unused nyx-iface dep
warning in nyx-llm; 4 answer-test failures: unattributed
agent-invisible snapshots ×3, stopword "is" defeating the
refusal floor ×1) → fixes `bee055d` (genuine iface edge via
`usage_summary`, completed stopwords + ≥⅓ matched-token floor,
attributed test snapshots) + README `537251b` → Rust
52538403373 failure (v3/v4 upgrade `[1..9]` asserts ×2, v10
ALTER on fixture without `usage_daily`, answer-test clippy
imports/`&PathBuf`) → `09f90d7` (v10 `CREATE TABLE IF NOT
EXISTS` guard both backends) → Rust 52539570160 **lint+gen
success**, test failure (one remaining `[1..9]` assert in the
v4 test) → `6796a61` → Rust **52540777468 success** (lint,
gen, MSRV 1.94, test). Dispatches at `6796a61`: store-contract
**52542063846 success** (Postgres v10 fresh + contract incl.
llm_usage reservation/round-trip); bench-exit **52542072473
success** (f1-suite leg only: 245/0/0, invented 0,
determinism true).

**Push counts (reported per discipline).** Pushes to origin:
1 Step 0; 2 E1/E2; 3 Items 1+2 (+E1 fix); 4 fmt+Item 3; 5
Item 4; 6 json fix+Item 5; 7 clippy/E0308 fix; 8 REFUSAL fix +
gen harvest; 9 test-floor/attribution fixes + README; 10
store guard + asserts; 11 final assert fix; 12 this docs
entry. **12 pushes total** (11 through `6796a61`); commits in
`b1c43ef..6796a61` = **16** (17 from `77452bb`), 18 with this
entry. The >6-push guideline was exceeded with a named root
cause per push above (compile → clippy → test → harvest
frontier, each failure a distinct layer; the only repeat
class was schema-version test asserts, converging — no
oscillation, no push without reading the failure).

**Residuals carried.** (a) `llm:` is wired on MCP + REST sync
extract and the jobs helper; the async scrape.batch,
session-extract action, and CLI extract paths still return
the sync ladder's honest `configuration_required` for `llm:`
(threading a principal + provider into those executors is
follow-up work). (b) No Anthropic Messages provider:
architecture §5.1 made it conditional on probe+budget; the
`anthropic` id is an unknown-provider typed error at config
load (advertised, never hidden) and OpenAI-compatible covers
the BYO gateways. (c) No live-endpoint smoke was run (no
credentials in CI by design); the hermetic loopback stub
exercises the real reqwest path end-to-end instead — a real
Ollama/gateway smoke remains a manual/dispatch evidence item.
(d) FR-18 embedding stage and link compaction deferred
(dispositions above). (e) `answer` `url` refs resolve against
the caller's existing corpus snapshots, not a live guarded
fetch (architecture pseudocode allows either reading; the
corpus reading is what Batch 4 ships — live-fetch url answers
would need snapshot ingestion + attribution design).
(f) On the `llm:` repair-call provider-error path the first
call's usage is released unrecorded (reservation released in
full; no ledger row) — a bounded accounting gap on a failure
path, recorded not hidden. (g) Batch 3 residuals carry
(recipe application on REST/MCP extract still unwired;
mixed-template halved-confidence fallback still without a
direct unit test per QA §D; F1-fixtures bound restated at
Batch 3). (h) R1/R5/R7/R9/R10/R11 unchanged. Security/QA
delta reviews for Batch 4 are briefed by the chief separately
(record slots under `docs/phase3/reviews/`); this batch
pre-writes no verdict and no exit language.

### Batch 5 status

_Entered 29 December 2026. Entry conditions: Batch 4 security
sign-off YES ([`reviews/security-batch4-delta.md`](reviews/security-batch4-delta.md),
committed `cf1cff7`) and Batch 4 QA technical gate CLEARS Batch 5
entry ([`reviews/qa-batch4-delta.md`](reviews/qa-batch4-delta.md),
committed `841fd53`). Inherited entry conditions from both reviews:
ticketed-WS auth (single-use, short-lived, session+principal-bound);
screencast frames are `untrusted_web_content` end-to-end (rendered as
images only, never HTML); HITL takeover reuses the Phase 2
elicitation gate rather than a parallel confirmation path. QA's
smallest remaining fixes (redirect-deny wire test, transport-level
egress-denial tests, refusal-floor boundary case, settle-upward
store assert) are nyx-llm/jobs/store items outside this batch's file
surfaces; they are carried as Batch 4 residuals (Batch 4 status
residuals (a)–(h) stand) and are not folded into Batch 5 code._

**Entry claim boundary (verbatim, recorded before implementation).**
PARTIAL PASS = 52 ack-flow-controlled frames/65.2s on pinned Chromium 159.0.8154.59 under proxy-pointed launch; 0.80 fps stimulus-bound (max sustainable fps unmeasured/unclaimed); JPEG 8,452-38,396 bytes mean 28,825 at 1280x800 q80; ack mean 0ms/max 2ms; resumed after 3s slow-consumer pause; probe >=60 bar failed in-log (R12_VERDICT_FAIL) and partial-pass is disclosed mapping, not probe-bar pass. Capabilities.screencast remains false until this batch's real Chromium implementation + contract evidence lands; automatic/adaptive quality or fps claims beyond measured envelope are prohibited.

_Working notes (appended per item below; verdicts once recorded are
annotated, never rewritten). No exit language: Batch 6 arbitrates._

**Item 1 — screencast trait + Chromium adapter (`e6df780`, fmt
`4d126ce`, clippy `5e8a835`, base64 decode `6a8c6ce`).**
Engine-agnostic primitives in `nyx-render` (no CDP/BiDi types above
the trait): `start_screencast` / `next_screencast_frame` (poll,
latest-only) / `ack_screencast_frame` / idempotent `stop_screencast`,
defaulting to `UnsupportedCapability("screencast")` (stop defaults
Ok). `ScreencastConfig` defaults quote the measured envelope only
(JPEG q80, 1280×800 cap, every-nth-frame 1 — no fps knob, no
adaptive claim); `ScreencastFrame` carries a monotonic `frame_id`
(no wall-clock claim). The Chromium adapter runs a listener task
behind the trait: at most one unacked frame outstanding, CDP ack
sent only on consumer ack (consumed-or-dropped), slow consumers
pause the stream with no buffering growth; stop/Drop/close clean up
the task. **Base64 correction (evidence, s3-spike 52568548894):**
chromiumoxide `Binary::as_ref()` yields base64 *text* (the R12 size
estimates were wire lengths off the same accessor), so the adapter
now decodes to JPEG bytes (dependency-free decoder + vectors).
Decoded sizes are ~¾ of the R12 wire lengths (contract leg observed
6,338 / 7,231 / 12,198 decoded bytes); the entry boundary above
keeps the R12 numbers verbatim. `Capabilities.screencast` is true
only for managed launches (proxy-pointed `launch_config` and the
isolated launch); CDP-attached runtimes stay false;
`network_isolated` unchanged (false). Contract evidence: s3-spike
dispatch **52571544188** — `screencast_contract_chromium` ok
(`SCREENCAST_CONTRACT_OK`, `SCREENCAST_TEST_EXIT=0`): capability
claim on managed launch, JPEG magic/dimensions, monotonic ids,
withheld-ack bound (no frame, no hang) then resume, idempotent
stop + restart. The same dispatch re-ran R12 identically (52
frames / 65.1 s, same envelope, ≥60 bar still `R12_VERDICT_FAIL` in
log — partial-pass mapping unchanged) and the by-design red legs
(MAIN WebRTC UDP assert, R1/isolated environment-incapable) —
workflow colour is not the verdict; markers govern.

**Item 2 — ticket + input-owner service (`f87d061`, fixes
`2edfe85`, `384939e`, `c6e93a7`).** Ticket review record
(architecture §6.1, as implemented): **entropy** — 32 bytes from the
workspace CSPRNG (`rand::fill`, already used for session ids; no new
dependency), hex-encoded (256-bit); **storage** — only
sha256(ticket) hex keys a host-memory map
`{session_id, principal_id, expires_at, used}` (never DB/logs; the
record type has no field that can hold a raw ticket — unit-pinned);
**TTL** — 60 s (`VIEW_TICKET_TTL_S`), boundary `now >= expires_at`
refuses; **binding** — consume checks session id + expiry + single
use atomically under the ticket lock (mismatch does not burn;
expired/replayed burn); **revocation** — session close/expire/crash
purge the session's tickets; **issue gates (before mint)** — session
scope, owner ACL (`load_owned`, foreign = not-found), terminal
state, credentialed-profile deny-by-default (no probed frame policy
permits it in v1; unclassifiable profiles deny too), and screencast
capability of the live driver — refusals are `configuration_required`
503 audited `session.view.ticket_issue` deny (fail-closed), so no
usable ticket exists on refusal; allow is audited fail-closed
*before* insert, audit detail carries ids only (tested: ticket
string absent from every audit row; hash-as-ticket does not
consume). Connect consumes then audits `session.view.connect`;
every refusal is the generic `ViewTicketInvalid`.
**Input owner:** lease `{Agent | Human(principal_id), since,
last_input_at}` on the live session with a per-session gate mutex
(mirrored in a gates map — see run log hang root cause). Agent
`act` acquires the gate for the whole batch (blocking) and rejects
`conflict` 422 naming `human/<id>` while held; takeover acquire and
human input `try_lock` and deny deterministically while a batch
runs (no interleaving within a batch, tested with a blocking fake
driver). Idle expiry pinned at **120 s** (`HUMAN_INPUT_IDLE_TIMEOUT_S`,
configurable; lazy, audited `session.hitl.release` reason
`idle_timeout`). Takeover/release are owner-ACL, audited
fail-closed before the lease changes; release also fires on socket
close (server path), session close (entry dropped), and driver
death (crash path). Human input dispatches click/press_key through
the same `execute_one` gate path as agent actions; ActionLog rows
carry actor `human/<principal_id>` (additive — old rows keep plain
principal ids; recovery replays human rows as gaps, never
auto-replayed) and human single-char keys are redacted like
fill/type text. View stream is single-holder (principal-bound);
frames are `untrusted_web_content` data end-to-end.

**Item 3 — server WS + routes (`983a2e9`, harvest `dda4263`, fixes
`3235572`, `b7a4596`, `26ae9f0`).** `POST /v1/sessions/{id}/view-ticket`
(normal authenticated principal; service-gated mint; response
`{ticket, ws_url, expires_at}`, ticket never in the URL),
`WS /v1/sessions/{id}/view` (ticket is the only socket authority —
a long-lived bearer alone consumes nothing and closes 4401;
`Authorization: Bearer` preferred, `nyx.view.<ticket>`
subprotocol fallback for browsers; missing/invalid/replayed →
upgrade-then-close 4401 generic, no session detail), frames as
header-text + binary JPEG with one outstanding at a time (ack
gates the next fetch; slow viewers pause, nothing buffers),
control ack/input(click/key/type-via-keys)/resize/release
(resize honestly refused `configuration_required` — fixed probe
envelope; malformed/unknown → typed error + close 1008, no panic),
takeover/release REST, `GET /v1/sessions` list, and
`GET /v1/sessions/{id}/snapshots/{snapshot_id}` for the
screenshot-poll fallback (session+principal attributed bytes only).
Middleware ordering examined: the implicit-owner peer gate still
applies undecided subprotocol connects in implicit-owner mode;
bearer-ticket connects present an Authorization header (the gate
passes) but the handler never resolves a long-lived principal, so
no bypass exists. **Dependency record (verified 29 Dec 2026,
crates.io primary source):** axum 0.8.9 `ws` requires
tokio-tungstenite ^0.29.0 (MIT, rust 1.63; tungstenite 0.29.0 MIT OR
Apache-2.0, rust 1.71) plus sha1/base64 already locked — the single
newly locked crate family; workspace pin aligns at 0.29 for the
test client too. Gen artefacts harvested from CI (run 52559916763
artefact): OpenAPI/SDK additive (5 routes, 2 schemas), lock edges
only. Pins intact (rmcp/chromiumoxide/object_store unchanged).

**Item 4 — HITL reuse (`51f53d8`, dev-dep fix `cc0f186`, time-base
fix `893bfd5`).** No second confirmation system and no new gate
store: confirmations remain the Phase 2 MRTR elicitation gate in
the MCP flow (gate summaries already actor/scope/target-ids only).
Search finding recorded: the gate is synchronous in-request — there
is no server-side pending queue to list, so no Studio pending-gate
approval surface is built in this batch (fail-closed
`elicitation_unavailable`/`elicitation_declined` behaviour and the
existing "use the Studio confirmation UI" hint text are unchanged;
the async-approval redesign is residual (g) below). Test
`elicitation_gate_reused_and_takeover_never_satisfies_it`
(nyx-mcp): approve executes evaluate exactly once through the gate;
deny → `elicitation_declined`, incapable →
`elicitation_unavailable`, driver untouched both times; with
takeover held, an incapable client still gets
`elicitation_unavailable` (takeover ≠ elicitation, §6.3) and an
approving client's batch still rejects `conflict` (lease blocks
agent act; approval does not override it); after release, approve
executes exactly once more.

**Item 5 — Studio live view (`d76d5b9`, TS fix `1a2ba0d`, e2e
stimulus fix `48524ec`).** New Live view screen (PRODUCT/DESIGN
conventions, honest loading/empty/error states): session picker
from `GET /v1/sessions` plus manual ID entry (no fake sessions),
ticket fetch over the authenticated API, WebSocket via
`nyx.view.<ticket>` subprotocol (never the URL), binary JPEG
rendered as image only (latest-only `Blob` URLs, revoked on
replace/unmount; never innerHTML), ack per frame, takeover/release
buttons, click-to-input mapped through frame dimensions, key and
type inputs, measured-envelope honesty text (partial pass, max fps
unmeasured, no adaptive claim), `configuration_required` state with
screenshot-poll fallback via the existing screenshot action +
snapshot-bytes endpoint (no fake frames). Recording→editable
script surface deferred: no action-log endpoint exists (Batch 1
export via `nyx-session` script/CLI stands); recorded as residual
(h) and noted in the screen's Advanced details — no second
recording system built. CLI `session watch` remains absent by
design (grep-verified; the v1.1 placeholder text untouched).
Playwright `live-view.spec.ts`: creates a fixture session, navigates,
connects, races live frames vs honest degradation, then (live path)
asserts frame count growth under DOM-mutation stimulus (a static
page correctly emits one frame then silence), takeover click →
`input ok`, release → agent act via API 200. ui-e2e exports the
Playwright Chromium as `NYX_CHROMIUM_PATH` (+ no-sandbox +
loopback grant) for the serve session factory. Evidence: Studio
dispatch **52571534984** at `48524ec` — ui + ui-e2e jobs success
(live-view spec live branch + U11 smoke both green); push-triggered
Studio run **52571534393** also success at the same SHA.

**Item 6 — degradation: not taken as primary (evidence forced the
live path).** Screencast shipped within the measured envelope on
managed Chromium (contract leg + e2e live branch above), so
`Capabilities.screencast` flipped for managed launches only. The
§6.4 degradation surfaces are nonetheless shipped and honest where
screencast genuinely cannot start: ticket endpoint 503 pre-mint and
Studio screenshot-poll state (exercised by the e2e degraded branch
shape and Rust 503 tests). HITL takeover remains functional via
REST independent of screencast (a superset of §6.4(c)'s disable —
takeover needs no frames to be safe, and input over a dead view
still refuses typed). No silent degradation occurred.

**Run log (append-only; real IDs).** Step 0 resume: QA delta
`841fd53` → entry `2215f46`. Item 1 `e6df780` → Rust 52547156815
failure (fmt check) → `4d126ce` → 52548719165 failure (clippy
`never_loop` + `manual_async_fn` ×4) → `5e8a835` → **52550171051
success**. Item 2 `f87d061` → 52553004882 failure (doc-comment on
parameter; `get_snapshot` on StateStore not SessionStore) →
`2edfe85` → 52553929727 failure (non-exhaustive SessionError match
in nyx-mcp; unused-import warning) → `384939e` → 52554975585
**hung** (test/msrv in progress >15 min; root cause: `session_gate`
cloned the gate under the live-map lock held across a blocking
driver call, deadlocking the race test — fixed by the gates map
(`c6e93a7`), run cancelled by the new push) → **52558470852
success** (lint/gen/MSRV/test). Item 3 `983a2e9` → 52559916763
failure (stale lock + gen diff expected; test compile: anonymous
StreamExt import, missing nyx-render dev-dep) → harvest `dda4263`
(artefact from that run; lock hand-aligned to tokio-tungstenite
0.29 single version, verified above) → 52561071861 failure
(reqwest `json` feature absent; generic Sink error not Debug) →
`3235572` → 52563062715 failure (concrete-type patch had missed
the rustfmt-reformatted signature; then two test failures: socket
loop never cleared `outstanding` on ack — frames stalled after
the first — and tungstenite names close 1008 `Policy`) → `26ae9f0`
→ **52564779931 success**. Item 4 `51f53d8` → 52566247978 failure
(nyx-render dev-dep) → bundled with Item 5 push `cc0f186` →
52567246779 failure (hitl test synthetic-past lease read
idle-expired by wall-clock `act`) → `893bfd5` (+ UI TS fix
`1a2ba0d`, same push) → **52568472529 success** + Studio
52568472606 success. Item 1 evidence dispatch s3-spike
52568548894: contract leg failed on base64-text vs JPEG magic
(first frame 8,452 wire bytes = R12 minimum) → decode fix
`6a8c6ce` → Rust 52570072622 success; re-dispatch **52571544188**:
`SCREENCAST_TEST_EXIT=0`, R12 envelope reproduced identically,
workflow red only on by-design legs. UI dispatch 52569769470
(at `1a2ba0d`): U11 green, live-view failed frame-count (static
page, one frame — test stimulus flaw) → `48524ec` → Rust
52571534290 success, Studio push 52571534393 success, Studio
dispatch **52571534984 success** (ui + ui-e2e).

**Push counts (reported per discipline).** Pushes to origin in
Batch 5: 1 QA delta; 2 entry docs; Items 1: 3 pushes (compile →
fmt → clippy frontier); Item 2: 4 pushes (compile → exhaustive
match → hang root-cause); Item 3: **5 pushes — the >4 guideline
was exceeded** with a named root cause per push (lock/gen harvest
→ test compile ×2 shapes → ack-clearing behaviour), converging
with no oscillation and no push without reading the failure;
Item 4: 2 pushes (initial test bundled with Item 5's push, then
the time-base fix bundled likewise); Item 5: 3 pushes counting
the bundled ones (initial, TS fix, e2e stimulus fix); final docs
entry: 1. **20 pushes total through this entry** (19 through
`48524ec`); commits `cf1cff7..48524ec` = 21 (counted).

**Residuals carried.** (a) R12 ≥60-frame probe bar still failed
in-log; partial-pass mapping stands, max sustainable fps remains
unmeasured/unclaimed, and no adaptive quality exists. R12 byte
sizes are base64 wire lengths (decoded JPEG ≈ ¾: contract leg
6,338–12,198 observed). (b) Screencast claim is per-construction:
managed Chromium launches only (proxy-pointed + isolated) on the
pinned-build evidence; CDP-attached/external runtimes and
non-Chromium adapters stay `UnsupportedCapability`. The ui-e2e
Playwright-bundled Chromium is flow evidence only, not a version
claim. (c) Single viewer (principal-bound) and single input owner
are the v1 model; multi-viewer collaboration out of scope.
(d) Resize is refused (fixed 1280×800 probe envelope); no
viewport emulation. (e) Human input subset is click / press_key /
type-via-per-char-keys (≤200 chars/message); drag, scroll-wheel,
hover, paste, and IME composition are not mapped. (f) Credentialed
profiles deny live view by default in v1 (no probed frame policy);
ticket issue records the typed/audited refusal. (g) Studio
pending-gate approval surface deferred: the elicitation gate is
synchronous in-request (no pending state exists server-side to
list or approve asynchronously); fail-closed behaviour + hint text
unchanged, takeover explicitly does not satisfy elicitation
(tested). (h) Studio editable recording surface deferred (no
action-log endpoint this batch; Batch 1 script export stands).
(i) QA Batch 4 smallest fixes (redirect-deny wire test,
transport-level egress-denial tests, refusal-floor boundary case,
settle-upward store assert) remain carried Batch 4 residuals —
nyx-llm/jobs/store surfaces untouched by this batch. (j) `ws_url`
is built from the request Host header (same-origin Studio
assumption, as with the rest of the REST surface). (k) F1 suite
untouched (extract not modified; bench-exit not rerun — Batch 4
restated 245/0/0 at `6796a61` stands); `search` still advertised
503 (asserted in the unchanged mcp_surface suite); `answer`
unchanged. (l) R1/R5/R7/R9/R10/R11 unchanged. Security/QA delta
reviews for Batch 5 are briefed by the chief separately (record
slots under `docs/phase3/reviews/`); this batch pre-writes no
verdict and no exit language.

### Batch 6 status

#### Batch 6 entry pre-registration (29 December 2026)

> Recorded **before any scored Batch 6 run**, per the Batch 6 entry
> gate. Budgets and the Chromium version set below may **not** be
> loosened after the scored campaign is dispatched. A short
> non-evidence smoke (≤10 min of workload, labelled non-evidence) may
> run before the scored campaign to shake out harness plumbing;
> budgets are not tuned from its numbers.

- **(a) Base SHA and code head.** Base SHA (Step 0 docs commit, Batch 5
  security + QA delta sign-offs): `3e93cac7be2369e332f5f38e805443d35620e140`.
  Code head to be evidenced: the descendant `main` head containing the
  Batch 6 Items 1–3 implementations, green on `rust.yml`. Its full SHA
  is recorded in a dated “scored code head” line in this section
  **before** the scored dispatches (soak campaign, golden replay, demo,
  F1 restatement) are fired; every scored run is dispatched at that SHA
  and recorded with run ID + SHA + artefact names below.
- **(b) Soak leak budgets.** Published Phase 1 precedent constants
  (unchanged): post-warmup RSS slope **< 1.0 MiB/min**, post-warmup
  growth **< 256 MiB**, **60 s** warmup exclusion, 10 s sampling.
  Session-specific budgets fixed now (29 Dec 2026):
  - Browser descendant-process count (descendants of the harness
    process, `/proc` ppid scan) **returns to the segment baseline**
    (sampled pre-workload, after service + fixture are up, before the
    worker pool starts): final drained sample **≤ baseline + 2**
    processes, polled for up to 60 s after workload stop. Summed
    descendant RSS final (last-5 mean) **≤ baseline + 512 MiB**.
  - Self FD count post-warmup growth (last-5 mean − first-5 mean over
    samples at ≥60 s) **< +64 FDs per segment**.
  - RSS slope/growth judged **per segment** against the published
    constants above (fresh process per segment resets the baseline —
    stated honestly; only counters and `samples.jsonl` carry across
    segment artefacts).
  - Minimum workload, whole campaign: **≥ 5,000 sessions created**,
    **≥ 5,000 completed cycles**, **≥ 30,000 actions** (summed by
    kind), **≥ 24 crash injections each followed by a successful
    recovery**. Per segment minima: ≥ 500 sessions, ≥ 4
    crash-recoveries.
  - Failure budget: cycle failure rate **≤ 1%** of attempted cycles;
    **every** injected crash must recover successfully (100%), with
    recovery assertions: safe actions replayed, `fill`/`evaluate`/
    credential rows recorded as replay gaps, and no `fill` reaching
    the recovered driver.
  - Crash cadence (scored): per worker, one `crash_session` +
    `recover_session` per **100 completed cycles** of that worker
    (harness `--crash-every-cycles`, default 100). Screenshot cadence:
    every **25th** cycle per worker (bounds snapshot-store growth).
  - A failed segment is recorded as failed; no rerun-until-green, no
    budget narrowing/loosening after dispatch.
- **(c) Golden determinism pinned Chromium version SET** (exact
  versions only; no floating channels; verified 29 Dec 2026 against
  official Chrome-for-Testing sources —
  `known-good-versions-with-downloads.json`, direct download + sha256):
  - `159.0.8154.59` — existing in-tree pin (`s3-spike.yml`).
    URL: `https://storage.googleapis.com/chrome-for-testing-public/159.0.8154.59/linux64/chrome-linux64.zip`.
    sha256: `90a50ae501264dcba9ebacf3986475a8ca4fc42c455d06e431da85bea4cca423`
    (matches the in-tree asserted constant; re-verified by download
    29 Dec 2026).
  - `159.0.8154.33` — nearest prior exact Chrome-for-Testing version
    below the in-tree pin (same 159 milestone, preceding stable build
    in the official known-good list).
    URL: `https://storage.googleapis.com/chrome-for-testing-public/159.0.8154.33/linux64/chrome-linux64.zip`.
    sha256: `892ea184f6738de789b1e3fc18f66ac8d7a1f55b473f688cb27fe0b1b55f409e`
    (downloaded and hashed 29 Dec 2026).
  CI asserts both sha256 digests and records each `browser --version`.
  Compared artefacts, defined precisely:
  - **Snapshot DOM bytes**: the adapter-exposed page content
    (`ChromiumCdpRuntime::page_content`, the DOM `outerHTML`
    serialisation) as UTF-8 bytes after navigation + settle; sha256
    per page per version. Snapshot hashes **must be equal across
    versions** for a pass; if they differ for a page, that pair is
    **not** a pass — the diff is recorded verbatim, with no post-hoc
    canonicalisation and no page dropping.
  - **Downstream deterministic extraction** (no `llm:`/`plugin:`
    strategies; fixed options, pipeline version and schema per page):
    canonical record JSON (`extract_record` “auto” outcome), markdown,
    and links JSON — gated **byte-equal given identical snapshot
    bytes**.
  - **Screenshot PNG hashes are diagnostics only** and are excluded
    from the pass definition: font/antialiasing rendering legitimately
    varies by build. This exclusion is stated here, pre-registered.
  Page list fixed now (12 pages): F1-suite first two targets in
  `targets.json` order for classes docs-like, product-detail, article
  (`docs-like-01`, `docs-like-02`, `product-detail-01`,
  `product-detail-02`, `article-01`, `article-02`), plus fixture-site
  golden pages `docs/getting-started.html`, `docs/api.html`,
  `docs/faq.html`, `product/widget.html`, `product/gadget.html`,
  `static-article/guide.html`. The replay report artefact restates
  this exact list. **Pass = every page: snapshot hashes equal across
  versions AND downstream artefacts byte-equal.** Anything else is
  recorded verbatim as unmet/not-proven with diffs.
- **(d) Demo protocol.** Timing definition: **MCP launch** (demo
  client spawns `nyx mcp`) **→ final `answer` result ≤ 30 s**;
  build/install is timed separately and excluded. Hermetic CI leg
  (`demo.yml`, dispatch-only): build release `nyx`; build + install
  the Python wheel from `sdks/nyx-python` into a fresh venv by
  installing the **local wheel file** (`pip install` of the built
  `nyx-py` wheel; Python/pip versions recorded); start the committed
  loopback docs fixture and a tiny deterministic OpenAI-compatible
  **stub** LLM server (stdlib-only Python, labelled a stub
  everywhere); run the stdio-MCP demo client with `NYX_LLM_*` env
  pointing at the stub. The demo principal is the local owner
  (`nyx mcp --as-owner` under a PTY allocated by the demo client —
  `--as-owner` is TTY-gated by design, and sync-scrape snapshots are
  owner-visible by the carried R9 boundary; an `--agent` mode is
  documented for provisioned-agent corpora). Assertions: answer text
  contains the expected fixture fact; citation `[1]` resolves to the
  retrieved snapshot (snapshot id/URL in the result); `llm_usage`
  recorded with the stub-reported usage; measured elapsed
  MCP-launch→answer printed and ≤ 30 s. Transcript uploaded as an
  artefact. Security Batch 5 demo condition: demo materials never
  present screenshot-poll as live view for credentialed profiles, and
  the R12 partial-pass wording is kept verbatim:
  “52 ack-flow-controlled frames/65.2 s on pinned Chromium
  159.0.8154.59 under proxy-pointed launch; 0.80 fps stimulus-bound
  (max sustainable fps unmeasured/unclaimed); JPEG 8,452–38,396 bytes
  mean 28,825 at 1280×800 q80; ack mean 0 ms/max 2 ms; resumed after
  3 s slow-consumer pause; probe ≥60 bar failed in-log
  (R12_VERDICT_FAIL) and partial-pass is disclosed mapping, not
  probe-bar pass.”
  Claude Code real-client leg: bounded availability check only
  (`command -v claude`, version, auth presence — no secret values
  read) recorded at Item 3; a real-client run is claimed only if a
  genuinely usable authenticated Claude Code is available without
  local Rust builds, run against the CI-built binary artefact and
  recorded as a REAL-CLIENT run (never dressed as CI); otherwise the
  leg is recorded precisely as outstanding. No other client is
  substituted and called Claude Code.
- **(e) R11 status: trademark clearance still OUTSTANDING** (owner
  gate, 29 Dec 2026). The demo uses a locally built wheel
  (**`nyx-py`**, import name `nyx`) plus the CI-built `nyx` binary
  located via `NYX_BINARY`. Never `pip install nyx`; never the bare
  `nyx` crate name. The publish leg is recorded **gated**, never
  worded as shipped.
- **(f) Environment feasibility for 24 h.** Checked 29 Dec 2026:
  every workflow in `.github/workflows/` uses GitHub-hosted runners
  (`ubuntu-latest` and hosted platform labels); **no self-hosted/long
  runner labels exist in-repo**. GitHub-hosted jobs cap at 360 min,
  so the soak is a **segmented campaign**: one build job producing
  the release `nyx-bench` artefact, then **6 sequential segment jobs
  × 4 h workload each = ≥24 h of workload** (each job
  `timeout-minutes: 300`, leaving build/upload headroom), each segment
  downloading the prior segment’s cumulative state artefact (counters
  + `samples.jsonl`), running with a fresh process and a fresh
  temporary DB, and uploading updated cumulative state. This is
  labelled exactly that — a segmented campaign totalling ≥24 h of
  workload — **never “uninterrupted 24h process”**.

#### Batch 6 outcomes — interim (30 December 2026; soak campaign running — interim snapshot, superseded by the Batch 6 final outcome of 31 December 2026 below)

> **No Phase 3 exit is declared here.** This batch assembles evidence;
> the chief arbitrates after the Batch 6 security/QA delta reviews
> (not pre-written here). Row 2 of the exit-evidence table is
> **IN PROGRESS** — no soak verdict is stated before its data exists.

- **Step 0 (done):** Batch 5 security + QA delta sign-offs committed
  as `3e93cac` (“Batch 5 security sign-off; Batch 6 entry clears” /
  technical gate clears). Batch 5 QA smallest fixes (failing-sink
  ticket-issue test; second-socket holder test; pixel-change Studio
  assertion) and carried Batch 4 QA fixes were **not** folded in —
  none was trivially adjacent to Batch 6 files — and remain carried
  residuals (see residuals below).
- **Scored code head:** `fa0449adb536e2cc1008f760f2984ba23f7c08a4`
  (pre-registration base `3e93cac…`; GitHub dispatch accepts branch
  refs only, so scored runs were fired while `main` equalled this SHA
  and each run’s `headSha` is recorded with it). Rust at this head:
  run [52651815474](https://github.com/20Youssef10/nyx/actions/runs/52651815474)
  success (lint incl. fmt/clippy/dep-direction, MSRV 1.94, test, gen).
  Golden evidence (run 52584498774) fired at predecessor `27635d6`;
  the only intervening change is the demo fix `fa0449a`
  (`docs/phase3/demo/` only, no Rust), so golden-affecting code is
  identical at both heads.
- **Per-item commits / pushes** (6 pushes to date in Batch 6; this
  docs push is the 7th): pre-registration `6edcdd6` (1 push);
  Item 1 `b05577c` + fmt/YAML fix `3d6b941` + clippy fix `7091379`;
  Item 2 `c31d060` (+ `7091379`); Item 3 `27635d6` + demo fix
  `fa0449a`; Step 0 `3e93cac`. Push heads in order: `3e93cac`,
  `6edcdd6`, `b05577c`, `c31d060` (carrying `3d6b941`), `27635d6`
  (carrying `7091379`), `fa0449a`. Item 1 convergence: 2 substantive
  fixes (fmt/`StateStore`-import/YAML scalar; clippy) then green at
  52583234606. Item 3 convergence: 1 root-caused fix then green.
- **Item 1 — session soak.** Harness `nyx-bench session-soak`
  (`bench/harness/src/session_soak.rs`) drives the real in-process
  `SessionService` + `ChromiumDriverFactory` stack (crash/recover are
  service APIs) over the loopback fixture server: create → navigate
  (controls page) → list → click → fill (harmless literal) → crash +
  recover at cadence with gap/no-fill assertions → navigate rotating
  docs/product/article → wait → deterministic extract → occasional
  screenshot → close; 4-worker recycling pool; 10 s samples (self
  RSS/FDs, `/proc` descendant count+RSS, cumulative counters);
  `--segment-index/--duration-secs/--prior-state/--state-out` carry
  across segment artefacts with a fresh process + fresh temp DB per
  segment. **Non-evidence smoke** run
  [52584412585](https://github.com/20Youssef10/nyx/actions/runs/52584412585)
  @ `27635d6` (6×60 s, `smoke=true`, crash every 5): all jobs green as
  plumbing, segment→segment carry proven; cumulative 471 sessions /
  471 cycles completed / 0 failed, 3,297 actions, 85 crashes = 85
  recoveries = 85 gap-assertions-ok, 397.3 s measured workload.
  Segment verdicts fail by design on the pre-registered minima
  (60 s segments) — labelled non-evidence; **budgets were not tuned
  from it**. **Scored campaign** run
  [52652834231](https://github.com/20Youssef10/nyx/actions/runs/52652834231)
  @ `fa0449a`, dispatched 2026-12-30T01:14:46Z with pre-registered
  defaults (6×14,400 s workload, crash every 100 cycles/worker,
  screenshot every 25): build job 162942024768, segment jobs chain
  sequentially (ids materialise in-run); expected completion
  2026-12-31 ~01:30–04:00Z. **Status: IN PROGRESS.** A failed segment
  will be recorded as failed (no rerun-until-green was applied to
  dispatch; budgets unchanged since `6edcdd6`).
- **Item 2 — golden determinism.** Run
  [52584498774](https://github.com/20Youssef10/nyx/actions/runs/52584498774)
  @ `27635d6`, artefact `golden-replay-52584498774`: **PASS** — 12/12
  pages snapshot-hash equal across `159.0.8154.59` and
  `159.0.8154.33` (exact versions as pre-registered; linux64 zip
  sha256 `90a50ae5…a423` / `892ea184…09e` asserted in CI;
  `--version` outputs recorded in `diff-report.json`), and downstream
  artefacts (canonical record JSON, markdown, links) byte-equal on
  every page. No diffs, no dropped pages, no post-hoc canonicalisation.
  Screenshot hashes diagnostic-only (in artefact). Suite is the
  `nyx-bench golden-replay` command + `golden-determinism.yml`
  (dispatch-only) per bench-harness precedent.
- **Item 3 — demo.** Hermetic leg green after one root-caused fix:
  first run [52584509532](https://github.com/20Youssef10/nyx/actions/runs/52584509532)
  @ `27635d6` failed at `answer` with “no snapshot for url … in the
  caller's corpus” — sync-scrape snapshots carry no pages-row URL
  linkage in v1, so url-based source resolution misses them. Fix
  `fa0449a` (demo client only): resolve `answer` by the snapshot id
  scrape returned (`sha256:21de0cd2…581f4`) and assert citation [1]
  binds to that exact snapshot. Green run
  [52651825150](https://github.com/20Youssef10/nyx/actions/runs/52651825150)
  @ `fa0449a`, artefact `demo-transcript-52651825150`: elapsed
  MCP-launch→answer **0.039 s** (≤30 s, asserted in-client, not
  weakened), answer contains the fixture fact (“needs no build
  step”), citation [1] snapshot `sha256:21de0cd2748a4827c49bfabf4a2f56582120a357b040552739441341587fb1f4`
  (`chunk-0@0-340`), `llm_usage` reported=true (prompt 133 +
  completion 9 = total 142; provider `openai-compat`, model
  `nyx-stub` — the labelled stub server in `docs/phase3/demo/`).
  Wheel leg: local `nyx-py` wheel built and installed from file into
  a fresh venv in the same run (Python/pip versions in run summary);
  `import nyx` verified. **Claude Code real-client leg — outstanding,
  not fabricated:** bounded check 30 Dec 2026 in this environment:
  `command -v claude` → absent; no binary at `~/.local/bin/claude`
  or the nvm node bin dir; not in npm global list;
  `ANTHROPIC_API_KEY` unset; a `~/.claude/.credentials.json` file
  exists but was not read and no client was installed or run.
  No substitute client was passed off as Claude Code.
- **Item 4 — F1 restatement.** Run
  [52651830076](https://github.com/20Youssef10/nyx/actions/runs/52651830076)
  @ `fa0449a` (`bench-exit.yml`, `only=f1-suite`; all other jobs
  skipped), artefact `nyxbench-f1-suite-52651830076`: 60 targets,
  micro precision/recall/F1 1.000000/1.000000/1.000000, macro F1
  1.000000, invented fields **0**, tp/fp/fn 245/0/0 (per-class
  48/48/48/48/53 tp, 0 fp/fn each), determinism double-run identical.
  Restated verbatim (245/0/0 as in Batch 3/4); suite untouched. (An
  identical restatement at `27635d6`, run 52584521109, preceded it;
  the `fa0449a` run is the scored-head record.)

##### Arbitration checklist (Phase 2 declaration form; chief arbitrates)

1. **Deterministic extraction F1 ≥ 0.95, zero invented (criterion 1):
   evidence complete — suggested wording: Met.** Run 52651830076 @
   `fa0449a`: F1 1.000000, invented 0, 245/0/0 over the frozen
   60-target suite. No residual on this criterion.
2. **Session soak (criterion 2): evidence complete — suggested
   wording: Met with residual.** Segmented campaign run
   52652834231 @ `fa0449a` completed 2026-12-31T01:24:43Z: all six
   segment jobs `success`, every harness segment verdict PASS
   (`verdict.reasons` empty); cumulative 138,474 sessions / 138,474
   completed cycles / 0 failed, 974,846 actions, 1,372 crashes =
   1,372 recoveries = 1,372 gap-ok (whole-campaign minima exceeded;
   per-segment table and minima check in the Batch 6 final outcome
   below). Residual: the pre-registered descendant-RSS wording
   (“final (last-5 mean)”) vs the harness’s drained-final-sample
   measurement — both sets of numbers, and the single-drained-sample
   limitation, are stated plainly in the final outcome for the
   chief’s arbitration. Segmented campaign only (fresh process +
   fresh temporary DB per segment, cumulative counters/samples
   carried by artefact) — never an uninterrupted 24 h process.
3. **Golden determinism (criterion 3): evidence complete — suggested
   wording: Met.** Run 52584498774: 12/12 pages equal at snapshot and
   downstream layers across `159.0.8154.59` + `159.0.8154.33`;
   screenshot hashes diagnostic-only by pre-registration.
4. **30-second demo (criterion 4): evidence complete for the hermetic
   leg — suggested wording: Met with residuals.** Run 52651825150:
   0.039 s MCP-launch→answer, citation resolves, `llm_usage` recorded,
   local-wheel install leg green. Residuals: (i) Claude Code
   real-client leg outstanding (no binary in the checking
   environment — recorded precisely, not substituted); (ii) publish
   leg gated on R11 (below) — “pip install nyx” as a published claim
   remains unshipped; the demo installs the local `nyx-py` wheel file.

##### Carried residuals (restated; not criteria)

- **R1 — ENVIRONMENT-INCAPABLE stands.** Netns UDP-containment spike
  could not be measured in the GH container (Batch 0 runs
  49781647768 / 50024302727; `network_isolated` stays false;
  TCP-only non-claim in `SECURITY.md`/`README.md`; record
  `spike-r1-netns.md`). Sessions claim no UDP containment.
- **R5 — owner U11 real-user run outstanding** (decision D4;
  pre-launch owner blocker). Scripted Studio smoke remains supporting
  evidence only; never worded as met.
- **R7 — carried measured:** median 192.82 pps over 3 runs @
  `42da35a`, store 91–94% of phased worker-ms (Batch 0 outcome).
- **R8 — WSL2 boundary untouched/untriggered.** The Batch 6 demo leg
  ran on ubuntu-latest CI (native filesystem); no WSL2 claim was made
  or re-verified. Boundary stays as recorded (native-fs clone path
  192 s met; 9p source-build path unmet).
- **R9 — boundaries carried:** sync-scrape snapshots owner-visible
  only (no job attribution) — encountered live in the demo (answer
  resolves by snapshot id under the owner); dataset entity metadata
  store-wide readable. Session-created snapshots carry
  session/principal attribution (Batch 1 constraint held).
- **R10 — accepted tradeoffs untouched**, including Batch 5 residuals
  (a)–(l) (Batch 5 status block) and the Batch 5 security delta’s
  accepted list, plus carried Batch 4 QA fixes (redirect-deny wire
  test, transport egress-denial tests, refusal-floor boundary,
  settle-upward assert) and Batch 5 QA smallest fixes (failing-sink
  ticket-issue test; second-socket holder test; pixel-change Studio
  assertion) — none folded into Batch 6 (not trivially adjacent).
- **R11 — publication gate:** trademark clearance still outstanding
  (owner gate). Names decided (`nyx-py` / import `nyx`, `@nyx-js/sdk`,
  `nyx-*`, Docker `shinzero/nyx`; bare `nyx` taken). Local-wheel demo
  green ≠ published; nothing in Batch 6 was published.
- **R4 — audit rotation race:** documented residual unchanged (Batch 0
  fix landed visibility + stdio authn; rotation race assessed, no
  cheap correct fix).
- **R12 — partial pass stands, wording verbatim:** “52
  ack-flow-controlled frames/65.2 s on pinned Chromium 159.0.8154.59
  under proxy-pointed launch; 0.80 fps stimulus-bound (max sustainable
  fps unmeasured/unclaimed); JPEG 8,452–38,396 bytes mean 28,825 at
  1280×800 q80; ack mean 0 ms/max 2 ms; resumed after 3 s
  slow-consumer pause; probe ≥60 bar failed in-log
  (R12_VERDICT_FAIL) and partial-pass is disclosed mapping, not
  probe-bar pass.” Demo materials never present screenshot-poll as
  live view for credentialed profiles (demo profiles are
  uncredentialed loopback fixtures).
- **CHANGELOG:** no `CHANGELOG.md` exists in the tree (checked
  30 Dec 2026); none created by this batch. **Schema/API changes in
  Batch 6: none** — bench-harness suites, demo assets and workflows
  only; `just gen` clean at `fa0449a` (rust.yml gen job success), so
  no migration notes arise.
- **Gates (updated 31 Dec 2026):** Batch 6 security delta review
  (`security-batch6-delta.md`, FINAL YES excluding the then-pending
  soak verdict) and QA delta (`qa-batch6-delta.md`, interim
  accurate, soak verdict pending data) are committed at `195dc26`.
  The soak verdict they deferred is collected in the final outcome
  below. **CHANGELOG:** still absent (rechecked 31 Dec 2026); none
  created.

#### Batch 6 final outcome — soak verdict (31 December 2026)

> **No Phase 3 exit is declared here. Pack complete for chief
> arbitration.** This subsection collects the scored soak data
> deferred by the interim outcomes above and by the Batch 6
> security/QA gates. Pre-registered budgets, version set and
> wording (`6edcdd6`) are unchanged; nothing below re-scores or
> re-runs any segment.

- **Campaign.** Scored run
  [52652834231](https://github.com/20Youssef10/nyx/actions/runs/52652834231)
  @ `fa0449a` (`workflow_dispatch` 2026-12-30T01:14:46Z) completed
  `success` 2026-12-31T01:24:43Z: build job 162942024768, then six
  sequential segment jobs, all `success`. Artefacts:
  `session-soak-segment-{0..5}-52652834231` (each `counters.json` +
  `samples.jsonl` + `state.json` + `methodology.md`) and carry
  artefacts `session-soak-state-{0..5}-52652834231`. This was a
  **segmented campaign**: fresh process + fresh temporary DB per
  segment, with cumulative counters and `samples.jsonl` carried by
  artefact between segments — never an uninterrupted 24 h process.
  Wall-clock segment 0 start (2026-12-30T01:21:59Z) to segment 5 end
  (2026-12-31T01:24:43Z) is 86,564 s; inter-segment gaps total 35 s
  (6 s, 6 s, 8 s, 8 s, 7 s). Measured workload summed from the
  artefacts is **86,440.561 s (24.011 h)** over the 6×14,400 s
  requested segments. Independently recomputed from the downloaded
  artefacts: per-segment deltas sum to the cumulative state at
  every segment, each carry artefact’s `state.json` matches its
  segment artefact, and post-warmup RSS slope/growth and FD growth
  recomputed from `samples.jsonl` match the harness `verdict`
  fields.
- **Per-segment results** (harness verdict verbatim:
  `pass=true`, `reasons=[]` on all six; budgets in each
  `counters.json` are the pre-registered constants):

  | Seg | Job | Job wall-clock (UTC) / duration | Sessions / cycles completed (attempted/failed) | Actions | Crashes = recoveries = gap-ok | RSS slope MiB/min (<1.0) | RSS growth MiB (<256) | FD growth (<+64) | Descendants final (baseline) | Descendant RSS growth, drained final sample MiB (≤512) | Verdict |
  |---|---|---|---|---|---|---|---|---|---|---|---|
  | 0 | 162945373859 | 01:21:59Z→05:22:27Z / 14,428 s | 29,927 (29,927/0) | 210,684 | 296 | 0.005558 | 2.816 | −25.8 | 1 (1) | 0.824 | PASS |
  | 1 | 163051794377 | 05:22:33Z→09:22:52Z / 14,419 s | 22,192 (22,192/0) | 156,229 | 220 | 0.004089 | 3.475 | −27.2 | 1 (1) | 0.570 | PASS |
  | 2 | 163164523194 | 09:22:58Z→13:23:15Z / 14,417 s | 24,049 (24,049/0) | 169,304 | 240 | 0.006073 | 2.780 | −4.0 | 1 (1) | 0.816 | PASS |
  | 3 | 163294656813 | 13:23:23Z→17:23:43Z / 14,420 s | 19,553 (19,553/0) | 137,651 | 192 | 0.008955 | 3.503 | −0.2 | 1 (1) | 0.816 | PASS |
  | 4 | 163440845066 | 17:23:51Z→21:24:16Z / 14,425 s | 19,699 (19,699/0) | 138,679 | 196 | 0.006150 | 3.214 | −33.8 | 1 (1) | 0.816 | PASS |
  | 5 | 163580889397 | 21:24:23Z→2026-12-31T01:24:43Z / 14,420 s | 23,054 (23,054/0) | 162,299 | 228 | 0.007726 | 3.285 | +5.8 | 1 (1) | 0.852 | PASS |

  Dates are 30 December 2026 for segments 0–4 and segment 5 start;
  segment 5 ends 31 December 2026. Descendant baseline count is 1
  on every segment; baseline descendant RSS is 20.40–20.55 MiB.
- **Whole-campaign minima check** (pre-registered threshold vs
  observed in the final cumulative `state.json`; minima were
  chief-collection items, not machine-enforced by segment
  verdicts):

  | Metric | Pre-registered threshold | Observed | Result |
  |---|---|---|---|
  | Sessions created | ≥5,000 | 138,474 | Pass |
  | Cycles completed | ≥5,000 | 138,474 (attempted 138,474) | Pass |
  | Actions (summed by kind) | ≥30,000 | 974,846 (navigate 276,948; click, extract, fill, list, wait_for 138,474 each; screenshot 5,528) | Pass |
  | Crash injections each followed by successful recovery | ≥24 | 1,372 injected, 1,372 recoveries ok | Pass |
  | Per-segment sessions | ≥500 | minimum segment 19,553 | Pass |
  | Per-segment crash-recoveries | ≥4 | minimum segment 192 | Pass |
  | Cycle failure rate | ≤1% of attempted | 0 / 138,474 = 0% (every segment 0) | Pass |
  | Total workload | ≥24 h across 6×4 h segments | 86,440.561 s measured (24.011 h) | Pass (segmented) |

- **Crash-replay verification at soak scale.** Every injected
  crash recovered: per segment and cumulatively
  `crashes_injected` = `recoveries_ok` = `gap_assertions_ok`
  (296/220/240/192/196/228 per segment; 1,372 total), with
  `cycles_failed` 0 throughout. In the harness each recovery goes
  through the real `crash_session`/`recover_session` service APIs
  and asserts `fill` is present in `report.gaps` and absent from
  `report.replayed_kinds`; a failed assertion errors the cycle and
  would count as a cycle failure. The uploaded artefacts record
  **counts only** (`segment_delta`/`cumulative_state` fields above
  and cumulative sample counters) — no per-recovery journal or
  `replayed_kinds` rows are in the artefacts, so safe-action replay
  is evidenced by 1,372 successful `recover_session` returns plus
  the gap/count equality, not by per-action replay rows. The soak
  workload exercises `fill` (harmless literal) as the replay-gap
  kind; it sends no `evaluate` action, so `evaluate`/credential-row
  gap behaviour rests on the Batch 1 service contract evidence,
  not on soak actions.
- **Wording-vs-implementation discrepancies (stated plainly, both
  ways).** (i) *Descendant RSS:* the pre-registration words the
  budget as “final (last-5 mean) ≤ baseline + 512 MiB”; the harness
  judges the **last sample**, which is the single drained sample
  recorded after the ≤60 s drain poll (the poll breaks on the
  first drained iteration, so exactly one drained sample per
  segment exists in the artefacts and a five-drained-sample mean
  is not recoverable from them). Drained-final growth is
  0.570–0.852 MiB per segment (table above). Taken literally as
  the mean of the last five `samples.jsonl` rows, growth would be
  2,803.20 / 2,791.59 / 2,413.31 / 3,867.70 / 2,817.87 /
  3,710.70 MiB for segments 0–5 — because those rows include
  pre-stop workload samples with 13–49 live browser descendants,
  not drained-state samples. The descendant-**count** budget
  (“final drained sample ≤ baseline + 2”) is met on both readings’
  intended terms: final drained count 1 = baseline on every
  segment. This is security residual (ii); it is the residual on
  the criterion-2 recommendation below. (ii) *Action counting* is
  attempt-side (counted before the `act()` call) and *crash
  cadence* keys on attempted cycles where the pre-registration
  says completed cycles; with 0 failed cycles attempted =
  completed = 138,474, both have zero numeric effect on these
  totals (any non-`ok` action result would have failed its cycle).
- **Criterion 2 — recommended wording: Met with residual.**
  All six segments completed with harness PASS verdicts,
  per-segment budgets held (max RSS slope 0.008955 MiB/min < 1.0;
  max growth 3.503 MiB < 256; max FD growth +5.8 < +64;
  descendants returned to baseline count and +0.852 MiB maximum
  drained RSS growth), whole-campaign minima exceeded by an order
  of magnitude or more, and crash-replay verified at count level
  over 1,372 recoveries. The residual is discrepancy (i) above
  (descendant-RSS last-5-mean wording vs drained-final-sample
  measurement, with only one drained sample recorded per segment),
  read with security residual (ii). Rows 1/3/4 are unchanged and
  remain as recorded in the interim outcomes (F1 245/0/0 invented
  0, run 52651830076; golden 12/12, run 52584498774; demo
  met-with-residuals, run 52651825150, Claude Code leg outstanding,
  publish leg R11-gated).
- **Residuals restated by reference** (accuracy over completeness;
  full text in the interim residuals block above): R1
  env-incapable/non-claim stands; R4 rotation race unchanged; R5
  owner U11 pre-launch blocker outstanding; R7 carried measured;
  R8 WSL2 boundary untriggered; R9 boundaries incl. the
  answer-by-URL sync-scrape gap (security residual i — fail-closed
  product gap, not closed by the demo fix); R10 accepted tradeoffs
  incl. the still-open Batch 4/5 QA smallest fixes (redirect wire
  test, transport egress tests, refusal boundary, settle-upward
  assert, ticket failing-sink/second-socket/pixel tests — none
  claimed fixed); R11 publication gate (trademark clearance
  outstanding; nothing published); R12 partial-pass wording
  verbatim in the interim block above; security residual (iii)
  demo legs outstanding by record (Claude Code real-client and
  published-install). QA Batch 6 smallest items: segment verdicts
  are recorded verbatim above (done here; no segment was re-run);
  the optional `--no-index` wheel-leg note remains open. Schema/API
  changes in Batch 6: none (no code changes in this close-out).

### Phase 3 exit declaration

_Declared on 31 December 2026 — see §Phase 3 exit declaration —
31 December 2026 immediately below._

## Phase 3 exit declaration — 31 December 2026

Phase 3 is declared exited on 31 December 2026 (= v1.0 per roadmap,
subject to the publication gate below), criterion-by-criterion:

1. **Deterministic extraction F1: MET on the frozen suite as
   defined** — `f1-definition-v1`, 60 targets frozen at `11834fb`
   before scoring; micro F1 1.0 (245 TP / 0 FP / 0 FN), invented
   fields 0, double-run determinism true; restated verbatim at
   Batch 6 head (run 52651830076@`fa0449a`). Honest bound carried
   verbatim: hand-authored label-explicit fixtures, not wild-web
   pages; this evidences criterion 1 on the frozen suite as defined.
2. **Session soak: MET WITH RESIDUAL** — segmented campaign run
   52652834231@`fa0449a`: 6×4h segments all PASS (`verdict.reasons`
   empty), measured workload 86,440.561s (24.011h), 138,474
   sessions/cycles completed, 0 failed, 974,846 actions, 1,372
   crashes injected = 1,372 recoveries ok = 1,372 gap assertions ok;
   RSS slope ≤0.008955 MiB/min (<1.0 budget), growth ≤3.503 MiB
   (<256), FD growth ≤+5.8 (<+64/segment), descendants returned to
   baseline count. Residual: pre-registered descendant-RSS wording
   "final (last-5 mean) ≤ baseline+512MiB" vs harness
   drained-final-sample measurement (0.570–0.852 MiB growth;
   5-drained-sample mean not recoverable — drain poll breaks on
   first drained iteration; literal last-5 rows are
   workload-contaminated 2,413–3,868 MiB with 13–49 live
   descendants) — recorded both ways, wording discrepancy only, no
   budget moved post-hoc. Segmented phrasing mandatory: fresh
   process+temp DB per segment with cumulative carry — never
   "uninterrupted 24h process".
3. **Golden determinism: MET** — run 52584498774: 12/12 pages
   snapshot-hash equal AND downstream byte-equal across exact pinned
   pair 159.0.8154.59 + 159.0.8154.33 (sha256-asserted in CI);
   screenshot hashes diagnostic-only per pre-registration.
4. **30-second demo: MET WITH RESIDUALS** — hermetic leg run
   52651825150@`fa0449a`: local `nyx-py` wheel into fresh venv +
   CI-built `nyx` binary via `NYX_BINARY` + stdio MCP + labelled
   stub LLM; MCP-launch→answer 0.039s (≤30s), citation [1] binds to
   scrape snapshot sha256:21de0cd2…581f4, `llm_usage` reported
   (133+9=142). Residuals: (a) Claude Code real-client leg
   OUTSTANDING (binary absent, no API key in checking environment;
   nothing fabricated or substituted); (b) published-install leg
   R11-GATED (trademark clearance outstanding, owner gate) —
   local-wheel green is NOT a shipped `pip install nyx` claim;
   decided name is `nyx-py` (import `nyx`).

Security sign-off: **YES** for the Batch 6 evidence pack excluding
the soak verdict at review time (`security-batch6-delta.md` FINAL),
the soak verdict subsequently collected per its §8 checklist and
incorporated above; Batch 5 YES (`security-batch5-delta.md`) and
Batch 1 Gate B PASS incorporated by reference.

QA sign-offs: `qa-batch6-delta.md` (interim accurate, soak pending
at review) + `qa-batch5-delta.md` (technical gate clears)
incorporated by reference; soak artefacts independently recomputed
during collection (segment deltas sum to cumulative; carry state
matches; RSS/FD recomputed from `samples.jsonl` match harness
verdicts).

Carried residuals incorporated by reference: R1 WebRTC-UDP
containment environment-incapable, `network_isolated=false` +
TCP-only non-claim stands; R4 audit rotation race documented; R5
real-user U11 outstanding (owner, pre-launch blocker — Phase 2
criterion 1 UNMET carried); R7 store bottleneck carried measured
(192.82pps median at `42da35a`, 91–94% top-level store share); R8
WSL2 boundary untouched/untriggered; R9 corpus boundaries incl.
answer-by-URL sync-scrape gap (fail-closed, snapshot-id path is
v1); R10 accepted tradeoffs incl. carried QA smallest-fixes still
open (redirect wire test, transport egress tests, refusal boundary,
settle-upward assert, ticket failing-sink/second-socket/pixel
tests); R11 publication gate; R12 screencast partial-pass verbatim
(≥60 bar failed in-log, envelope-only claim, max fps unmeasured).

This declaration does **NOT** flip anything public-facing beyond
current visibility (repo already public per owner); publication
(PyPI `nyx-py` / npm `@nyx-js/sdk` / crates `nyx-*` / Docker
`shinzero/nyx`) remains gated on professional trademark clearance;
v1.0 = Phase 3 exit per `product-spec.md` §8 with that gate
outstanding. F-1 stands: no public recipe import surface (v2).

### Criterion 4 addendum — real-client leg (31 December 2026)

Appended evidence only: the signed declaration above and criterion
1–3 text are unchanged, and this addendum does not rewrite the
criterion 4 verdict recorded there (the evidence-table row 4 gains
only a “(see addendum)” pointer).

- **Owner waiver and interpretation.** The owner waived the
  Claude-Code-specific requirement for this leg: “no need for claude
  code, you can use mcp inspector or even opencode” (owner note,
  recorded verbatim). The criterion’s intent is a **real MCP client**
  driving Nyx over stdio end to end; a real client is not synonymous
  with a specific vendor, so OpenCode (an LLM-agent MCP client) was
  used as the primary real client and MCP Inspector as a
  transport-level cross-check. Claude Code remains absent in this
  environment and no Claude Code run is claimed.
- **Binary provenance (CI-built; no local build).** No usable
  artefact existed at/near `61db3a0`: the last `release-smoke`
  artefact had expired (7-day retention), `demo.yml` uploads only a
  transcript, and `rust.yml` uploads no binary. Run
  [52882118354](https://github.com/20Youssef10/nyx/actions/runs/52882118354)
  at `61db3a0` produced `nyx-ubuntu` (x86-64, sha256
  `afa5418118422a715722992fc3fa7401486b793a5d0c652e481c7138f890decd`),
  which cannot execute on this aarch64 machine (missing
  `ld-linux-x86-64.so.2`). A minimal workflow change (`7e0e6ee`: one
  `linux-arm64`/`ubuntu-24.04-arm` matrix entry in
  `release-smoke.yml`; code unchanged from `61db3a0`) was therefore
  dispatched as run
  [52883860045](https://github.com/20Youssef10/nyx/actions/runs/52883860045)
  @ `7e0e6ee`, job `build-release (linux-arm64)` 163718935241,
  artefact `nyx-linux-arm64`: sha256
  `4cce4a8300e311485e7adf4ba5eec82eb8bfde73c1cc01d1e9540e1683c592d2`,
  `file` = ELF ARM aarch64, `nyx --version` → `nyx 0.1.0`. The
  binary was downloaded to a temp directory outside the repo; no
  `cargo` build/test/compilation ran on this machine.
- **Principal mode (disclosed).** Both real-client legs ran in the
  hermetic demo’s established owner-PTY mode via a transparent PTY
  relay kept in the temp directory (`nyx mcp --as-owner` is
  TTY-gated and MCP clients spawn pipes; the relay allocates a real
  PTY and forwards bytes unchanged — binary, gate and wire protocol
  unchanged, as in `demo_client.py`). The alternative was tested
  first and fails for a recorded reason: a provisioned
  `demo-agent` principal in pipe mode scrapes successfully but
  `answer` returns `snapshot 'sha256:21de…' not found`, because
  sync-scrape snapshots carry no job/dataset/session linkage and so
  are invisible to non-owner principals (carried R9(i) residual;
  diagnostic transcript in `docs/phase3/demo/transcripts/`). This
  limitation of the agent round trip in v1 is stated here rather
  than dressed over.
- **OpenCode leg — SUCCEEDED.** Temp config only (user’s global
  config untouched): `OPENCODE_CONFIG` pointed at a temp
  `opencode.json` declaring `mcp.servers.nyx` (stdio, relay command,
  `NYX_DB` throwaway DB, `NYX_LLM_*` at the committed stub LLM);
  `opencode mcp list` reported `✓ nyx connected` (excerpt in
  `docs/phase3/demo/transcripts/`). Exact run shape:
  `opencode run --agent build --model openrouter/openrouter/free
  --auto --format json` from the temp working directory (the
  `opencode/*-free` gateway returned 429 `provider.free-limit` and
  the aihubmix free tier its quota-exhausted notice during model
  selection probes; the OpenRouter free router probe returned
  `probe-ok` at cost 0 and was used). Transcript:
  `docs/phase3/demo/transcripts/opencode-real-client-2026-12-31.jsonl`.
  The session log shows actual Nyx MCP tool calls — a `nyx`
  `scrape` call (url `http://127.0.0.1:<port>/guide.html`, render
  `never`) returning snapshot
  `sha256:21de0cd2748a4827c49bfabf4a2f56582120a357b040552739441341587fb1f4`,
  then a `nyx` `answer` call (question “What does the
  getting-started guide say about building?”, `snapshot_ids`
  containing that snapshot id) — followed by final text “The guide
  says the fixture needs no build step[1]” with citation [1]
  (`snapshot_id` = the scrape snapshot, `chunk-0@0-340`). Timing:
  total runner wall-clock **30.906 s** (process start, model latency
  and tool round trips); first-event→answer-result **20.459 s**,
  an upper bound on the MCP-launch→answer portion and within the
  ≤30 s budget (the hermetic CI leg measured the same span at
  0.039 s). Assertions: fixture fact present ✓; citation [1]
  resolves to the scrape snapshot ✓; stub `llm_usage` reported
  (133+9=142) ✓.
- **MCP Inspector leg — SUCCEEDED (transport-level).** Pinned
  `@modelcontextprotocol/inspector@2.21.0` (`--version` →
  `2.21.0`), CLI mode against the same binary/fixture/stub (temp
  `HOME`/catalog): `tools/list` returned **29 tools** including
  real `answer` (`inspector-tools-list-2026-12-31.json`);
  `tools/call` `scrape` returned the same snapshot id and markdown
  marker, and `tools/call` `answer` returned “The guide says the
  fixture needs no build step[1].” with citation [1] bound to that
  snapshot (`inspector-calls-2026-12-31.json`). Labelled as
  transport-level real-client evidence: Inspector is not an LLM
  agent client.
- **Updated criterion-4 disposition (addendum wording).** **Met
  (hermetic + real-client OpenCode legs; Inspector cross-check);
  publish leg still R11-gated.** R11 wording is unchanged
  throughout: trademark clearance is still outstanding, the demo
  installs/uses only local/CI-built artefacts, and nothing here is
  a published `pip install nyx` claim.

## Appendix — Chief arbitration (16 December 2026)

Rulings recorded at Phase 3 opening (16 December 2026). These rulings
bind Batch 0 onwards; where they refined a Flag below, the ruling text
here governs and the Flag entry is annotated, not rewritten.

- **F-1 — Recipe export/import (FR-20): gated on §8 amendment before
  Batch 3 entry.** Recipe *export/import as a public sharing surface*
  must not be built until a `product-spec.md` §8 amendment (in v1) or a
  further chief arbitration adopting the Phase 3 slice lands. Internal
  serialised recipes (store rows / pinned recipe artefacts consumed by
  the deterministic ladder inside one installation) are **in-scope
  regardless** and need no amendment. Absent an amendment, the public
  import surface defaults to v2. Batch 3 entry therefore checks for the
  amendment first; the absence is recorded, not worked around.
- **F-3 — FR-22 action inventory: written disposition at Batch 1 entry
  for all 11 actions.** Batch 1 entry must carry a written disposition
  for every FR-22 action (navigate, click, fill, select, hover,
  scroll, wait_for, press_key, extract, screenshot, evaluate):
  implemented-and-contract-tested, or explicitly deferred with
  rationale. The core seven (navigate, click, fill, wait_for,
  extract, screenshot, evaluate) are contract-tested as the minimum
  Batch 1 gate; silent omission of any of the other four
  (select, hover, scroll, press_key, assert) is not permitted.
- **F-4 — FR-21 external-CDP attach: ruled IN for v1 as designed in
  [`architecture.md`](architecture.md).** The `session:cdp` scope,
  owner allow-list, authenticated `wss://` endpoint requirement,
  audited attach, and credentialed-profile restrictions of
  `architecture.md` §1.7/§2.1 are the v1 design. Attach becomes
  reachable only behind the session-wiring Gate B (F-6 below) with
  its grant/audit tests; the ruling decides scope, it does not pre-pass
  the gate.
- **F-5 — FR-18 chunking: defaults to Batch 4 entry.** Chunking
  completion is assigned to Batch 4 entry by default. It may fold into
  Batch 3 only if Batch 3 evidence (ladder/answer retrieval needs at
  that point) shows a trivial fold-in, and that evidence is recorded
  in the Batch 3 status entry; otherwise the Batch 4 entry disposition
  governs.
- **F-6 — Qualified Gate B naming, applied consistently.** The Phase 1
  gate is cited as **“render Gate B (landed, Phase 1)”** and the
  Phase 3 session condition as **“session-wiring Gate B (Batch 1
  entry)”**. Bare “Gate B” in new Phase 3 text is a defect: the landed
  render gate must never be cited as evidence for the unlanded
  session-wiring gate, and vice versa. Existing plan text that
  pre-dates this ruling is annotated at its Batch 1 entry check.
- **R7 measurement note — 93% figure superseded.** The “~93% of phased
  worker-ms” store-share figure in R7 is the superseded attempt-1
  baseline. The governing post-R3 baseline is **~38% at 154.93 pps
  median-of-3** per `docs/phase1/PHASE1.md`. Batch 0 re-measures at
  current HEAD; the fresh measurement governs — neither figure is
  quoted as current after the Batch 0 run is recorded.
