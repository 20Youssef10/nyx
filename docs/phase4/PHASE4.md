# Nyx — Phase 4 execution plan (Scale & operations)

> Phase 4 = "Scale & operations (the 'team server' phase)"
> (`docs/planning/06-delivery/roadmap.md` §Phase 4): cluster mode
> (Postgres/S3 backends already landed in Phase 2), PDF parsing (FR-8),
> observability polish, admin features, CDP attach-endpoint compatibility
> (FR-9, spike-gated), SDK release cadence and a docs site.
> Opened at Phase 3 exit (declared 31 December 2026 in
> `docs/phase3/PHASE3.md` §Phase 3 exit declaration = v1.0, subject to
> the still-outstanding publication gate R11/P4R-7 below). This document
> is the execution plan and tracker only — no code from it. The Phase 4
> design companion is [`architecture.md`](architecture.md) (parallel
> track); this plan cross-links it and does not duplicate its design
> content — placement and mechanism decisions owned there are sequenced
> here, not re-decided. Where the two disagree, executable sources win,
> then this plan's gates bind, and the disagreement is recorded under
> §Flags before implementation proceeds.
> Authority order (repo `AGENTS.md`): executable sources >
> `docs/planning/03-specs/product-spec.md` §8 (v1/v2 scope ledger;
> v1.0 = Phase 3 exit, so every Phase 4 item below is a v2 item) >
> `docs/planning/05-engineering/testing-and-benchmarks.md` §6 (quality
> gates) > ADRs > `docs/planning/02-vision/strategy-challenges.md`
> (proposal-only until adopted into specs).
>
> Standing rules carried over unchanged: **no builds/tests/compilations
> on the maintainer machine** — all Rust verification on GitHub Actions
> (`just lint` → `just test` → `just gen`, `--locked`); British English;
> external facts (crate versions, licences, client behaviour) verified
> against primary sources (crates.io, docs.rs, registries) and
> date-stamped at implementation time, never quoted from memory.
> Platform cells are claimed only where CI builds + launches a browser
> + passes contract tests. `gh` is unauthenticated in the maintainer
> environment here, so work lands via commits + push and run results
> are read from the runner side (workflow URLs / chief-collected run
> IDs), never from a local build.

## Goal (roadmap, verbatim core)

> **Goal:** v2.0: cluster mode (Postgres/S3 backends already landed in
> Phase 2), PDF parsing (FR-8), observability polish, admin features.

Roadmap Phase 4 bullets, restated as the work list:

- Cluster design first (frontier table, batch leases, heartbeats,
  fencing — currently undesigned), then implementation with migration
  tooling; PDF parsing (FR-8); cluster (`--mode cluster/worker`, PG
  leases); compose reference deployment (official quickstart; Helm
  chart community-maintained unless enterprise demand justifies
  official support).
- Principals UI (Studio admin), audit export, retention policies UI;
  Prometheus dashboards; `nyx studio` multi-instance profiles.
- CDP attach-endpoint compatibility (FR-9 reframed):
  Playwright/Puppeteer `connectOverCDP` against Nyx sessions,
  lower-fidelity subset documented via a 10-script corpus spike
  (contexts/popups/downloads) before any "drop-in" language is used.
- SDK releases cadence + docs site GA (self-hosting guide, plugin
  authoring guide).

Roadmap order is normative where stated — in particular "Cluster
design first … then implementation" (Batch 1 gates Batch 2) and the
FR-9 spike rule (Batch 4's spike gates its implementation claims).

## Phase 4 exit criteria (roadmap, verbatim)

> **Exit criteria:** 3-worker cluster crawl on 1M-page fixture corpus,
> linear-ish scaling, zero double-processing (lease/idempotency
> proofs); ops runbook exercised end-to-end (backup, restore, upgrade,
> rollback).

A phase ends when its criteria are met, not when a date passes
(roadmap preamble). This plan does not declare exit: Batch 6 assembles
the evidence table and arbitration checklist; the chief arbitrates.

## Scope ledger: which FRs are Phase 4

`product-spec.md` §8 places FR-8, 9, 14, 20, 26 (full), 27, 35, 43b,
44, 45 (provider adapters) in v2.0/v2.x (Phases 4–5) without
sub-splitting v2 by phase; the Phase 4 slice below is derived by
reading §8 against the roadmap Phase 4 bullets. Items §8 assigns to
v2 but the roadmap assigns to Phase 5, or that no Phase 4 batch owns,
are listed under §Not Phase 4 — never silently dropped.

| FR | Pre-Phase-4 status | Phase 4 deliverable |
|---|---|---|
| FR-14 Distributed cluster crawl (PG frontier, worker pool, same API) | Undesigned (roadmap's own words); Phase 2 landed PG/S3 backends, job lease/fencing columns and a single-node frontier hot path; `nyx worker` is an honest stub (`crates/nyx-cli/src/main.rs:385,2776`); `deploy/docker-compose.yml` is a single-server + Postgres 17 quickstart with no workers, coordinator mode or S3 service | Design in Batch 1 (gated), implementation in Batch 2: `--mode cluster/worker`, PG frontier + batch leases, heartbeats/fencing, migration tooling, compose reference deployment, 3-worker × 1M-page harness |
| FR-8 PDF parsing (text + layout-aware, txt outputs) | Not built (fetch/render paths produce HTML/markdown/screenshots; PDFs are stored blobs, not parsed) | Batch 3: deterministic extraction over existing snapshots (no fetch), txt output, fixture corpus + fidelity scoring; surface placement per [`architecture.md`](architecture.md) |
| FR-9 CDP attach compatibility for Playwright/Puppeteer `connectOverCDP` (documented lower-fidelity subset; no Playwright wire-protocol clone) | FR-21 external-CDP attach family shipped in Phase 3 behind `session:cdp`; `connectOverCDP`-against-Nyx-sessions not built or probed | Batch 4: 10-script spike FIRST, capability matrix from spike evidence only, then the proven lower-fidelity subset |
| FR-26 (full) OS keychain integration for the credentials vault | v1 minimal passphrase-sealed vault shipped (Phase 3 Batch 2); §8 places full FR-26 in v2 | **Dispositioned OUT of Phase 4** (see §Not Phase 4): no roadmap Phase 4 bullet names it, and the Batch 5 admin surface (principals/audit/retention) is not the vault surface. Re-entry only via a recorded Flag + chief arbitration at Batch 5 entry |
| FR-34 (slice) Prometheus `/metrics` + structured logs | `/metrics` live since Phase 2 (`crates/nyx-server/src/lib.rs:2710`ff): request count, `nyx_audit_dropped_total`, and `Metrics::render()` series (`nyx_jobs_submitted_total`, `nyx_jobs_completed_total`, `nyx_jobs_failed_total`, `nyx_pages_fetched_total`, `nyx_requests_total`, `lib.rs:395-439`); no cluster series (frontier depth, lease claims, worker heartbeats), no shipped dashboards | Batch 5: inventory what exists, add the missing cluster/admin series, ship dashboard artefacts; Batch 2 adds cluster series its design requires |
| FR-41 (slice) `--profile` for multi-instance operators | Global `--profile` exists (`nyx-cli`: named config `~/.nyx/profiles/<name>.toml`, default store `~/.nyx/profiles/<name>/nyx.db`, `NYX_PROFILE`); `nyx studio` itself takes only `--no-open`/`--port` and always spawns a serve on a free loopback port (`main.rs:374-384,2766`ff) — profile selection for Studio is not wired | Batch 5: `nyx studio --profile` behaviours, extended honestly (unbuilt multi-instance supervision stays honestly unavailable) |
| FR-33 (slice) Principals/scopes/budgets admin surfaces | Principals, scopes, budgets, audit log landed Phase 2 (API/CLI/MCP); Studio shows runs/datasets/schedules/monitors/exports/live view, no principals, audit-export or retention-policy screens | Batch 5: Studio principals UI, audit export, retention policies UI over the existing powers (no new power widened by the UI) |
| FR-19/FR-47 (repair slice) `answer`/`recall` corpus visibility | Phase 3 shipped `answer` by snapshot-id; answer-by-URL misses sync-scrape snapshots for non-owner principals (R9(i), P4R-1) | Batch 0 fix: sync-scrape snapshots visible to their creating principal in answer/recall paths, foreign principals still indistinguishable not-found |
| FR-27 Session fleets, FR-35 orgs/multi-tenancy (full), FR-20 recipe sharing (public) | v2 per §8; no Phase 4 roadmap bullet | **Not Phase 4** (§Not Phase 4) |
| FR-43b WASM GA, FR-44 `nyx-erebus`, FR-45 search adapters (full), operated signed plugin index | v2, roadmap-assigned to Phase 5 | **Not Phase 4** (§Not Phase 4); FR-45 stays advertised `configuration_required` |

## Starting point at Phase 3 exit (31 December 2026)

What exists, what the Phase 4 batches build on (verified in-repo):

| Area | Exists today | Gap Phase 4 closes |
|---|---|---|
| `nyx-store` | SQLite + PG store, fs + S3 blobs (Phase 2); job lease/fencing/idempotency columns, scheduler lease, single-node frontier enqueue/claim/complete in all backends; schema migrations run at connect | Cluster frontier table + batch leases + heartbeats/fencing over PG (Batches 1–2); migration tooling with up/down semantics (Batch 1 design, Batch 2 build); store throughput re-baselined on the cluster path (P4R-5) |
| Personalities | `nyx serve` (REST+Studio+scheduler-lease firing, `--addr` only), `nyx mcp`, `nyx worker` honest stub; only `serve` fires schedules (Spike-S1 model) | `serve --mode cluster` coordinator + real `worker --mode worker`; the cluster schedule-firing analogue is **designed** in Batch 1, never assumed to be "workers fire too" |
| Compose | `deploy/docker-compose.yml`: one `nyx` service + `postgres:17-alpine`, `NYX_DATABASE_URL` env; no S3, no workers | Compose reference deployment for the cluster topology (Batch 2); exercised end-to-end in Batch 6 |
| `nyx-server` metrics | `/metrics` (authenticated) with the five `Metrics` series + audit-dropped counter listed above | Cluster/admin series + dashboards (Batches 2, 5) |
| Studio (`ui/`) | Runs, datasets, schedules, monitors, exports, session live view (Phase 3) | Principals UI, audit export, retention UI, `--profile` multi-instance behaviours (Batch 5) |
| Answer/recall corpus (`nyx-jobs`) | Snapshot-id answer path visibility-checked and fail-closed; by-URL resolution cannot match sync-scrape snapshots (no job attribution) for agent principals | P4R-1 corpus visibility fix (Batch 0) |
| Session soak harness | Scored Phase 3 campaign complete; descendant-RSS judged on the drained final sample vs pre-registered "last-5 mean" wording (P4R-2) | Harness/wording alignment for future soaks (Batch 0); scored soak **not** re-run |
| `nyx-render` / sessions | `BrowserRuntime` trait, pinned chromiumoxide `=0.9.1`; external-CDP attach behind `session:cdp` (Phase 3) | `connectOverCDP` compatibility proven or bounded by spike (Batch 4); no CDP types above the trait |
| Vault | Passphrase-sealed v1 vault (`nyx-vault`); OS keychain not built | Unchanged in Phase 4 (FR-26 full dispositioned out, above) |
| PDF | PDFs stored as blobs; no parsing strategy | Batch 3 |
| SDKs / docs site | `nyx-py` + `@nyx-js/sdk` in-repo, CI-built artefacts only; publication gated (R11/P4R-7); no docs site | Batch 6: release-cadence build green + in-repo docs site GA build; publication only if the owner gate clears |

## Residual disposition into Phase 4 (chief rulings)

Owner: chief pre-arbitrated rulings for Phase 4 opening (31 December
2026). Sources: Phase 3 exit declaration and carried residuals
(`docs/phase3/PHASE3.md` §Phase 3 exit declaration, residuals block at
lines 2304–2360, R9(i) at `docs/phase3/reviews/security-batch6-delta.md`
§5/§Accepted residuals (i)–(iii)), Batch 4/5 QA deltas. "Closing
evidence" is the artefact the owning batch must produce and link from
its status section in this file; until then the residual stands as
recorded here. R4 (audit rotation race) and R8 (WSL2 boundary) are
**not** renumbered into P4R items: both carry unchanged (R4: documented
residual, touch-decision recorded if Batch 5's audit-export work
touches rotation; R8: re-verify only if a Phase 4 batch touches WSL2
claims — none is planned to), restated at exit by reference.

| # | Residual (source) | Decision | Rationale | Batch owner | Closing evidence |
|---|---|---|---|---|---|
| P4R-1 | R9(i): answer-by-URL misses sync-scrape snapshots in session/agent mode (snapshot-id path works; the demo workaround by id was never the gap closing — security-batch6-delta §5) | **FIX early in Phase 4, Batch 0.** Corpus visibility for sync-scrape snapshots in the answer/recall paths so the creating principal can resolve them (by URL and by id) with **owner/agent semantics preserved** — visibility is per-principal as today (`snapshot_visible_to` before body fetch), never widened to cross-principal readability | Scraping then asking about it by URL is the natural agent flow; leaving it broken through the scale-out phase would bake a fail-closed-but-useless shape into every cluster worker's corpus. The fix is a visibility/attribution correction in existing paths, not a new surface | Batch 0 | Agent-principal answer-by-URL succeeds on a sync-scrape fixture (contract test) **and** a foreign principal still gets indistinguishable not-found on the same snapshot/URL; recall agreement asserted for the creating principal; security delta review recorded for the visibility change; **Batch 0: FIXED `63329dc` (schema v11 origins, both backends) — see Batch 0 completion record** |
| P4R-2 | Descendant-RSS wording discrepancy (Batch 6 soak residual; security-batch6-delta §2, residual (ii)) | **Fix harness wording/measurement alignment in Batch 0 — cheap docs+harness fix, no re-run of the scored soak.** The harness collects **five drained samples** during the drain poll and judges the mean of drained samples only; pre-registration wording for any future soak is aligned to that measurement (or, if the drain poll cannot reliably retain five drained samples, the wording is reworded honestly to "final drained sample" — one of the two, recorded at Batch 0 entry, not both quietly) | The Phase 3 verdict stands exactly as arbitrated (recorded both ways, no budget moved post-hoc). What must not recur is a future soak pre-registering a statistic the harness cannot compute — literal last-5 rows are workload-contaminated (2,413–3,868 MiB with live descendants) and prove nothing about drained state | Batch 0 | Harness change + wording change in the same batch, with a plumbing smoke (non-evidence, labelled) showing five drained samples (or the reworded criterion) computed from artefacts; statement in Batch 0 status that the scored 2026-12-30 campaign is untouched and not re-run; **Batch 0: FIXED `4850b01` (five-drained mean; smoke 52889274653 non-evidence) — see Batch 0 completion record** |
| P4R-3 | Carried QA smallest-fixes, still open at Phase 3 exit (Batch 4: redirect wire test, transport egress tests, refusal-floor boundary, settle-upward assert; Batch 5: ticket failing-sink, second-socket holder, Studio pixel-change; Batch 3: mixed-template halved-confidence; Batch 4 residual (f): `llm:` repair-failure usage accounting) | **Dispositioned per item below — folded into the nearest batch touching that surface, swept in Batch 0 where the fix is test-only, or carried with a recorded reason. No silent drops, and no item is claimed fixed without its named test green in CI.** Batch 0 sweep items are test-only pins (plus the one authorised accounting fix, item 9): if any proves to need product change beyond its pin, Batch 0 stops on that item, records a Flag, and the chief re-dispositions before scope grows | These are coverage gaps around behaviours already code-verified at Phase 3 sign-off, not known defects — except item 9, which is a bounded accounting gap on a failure path. Pinning them in Batch 0 (or the nearest touching batch) is cheap insurance taken before cluster scale multiplies the call volume through the same paths | Batch 0 / Batch 5 per item (table below) | Per-item named tests (or, for item 9, the fix + test) green on CI with run IDs linked from the owning batch's status; any item not closed by its owning batch is restated at Phase 4 exit with its reason, verbatim |
| P4R-4 | R1: WebRTC-UDP containment environment-incapable (`network_isolated=false`, TCP-only non-claim; Phase 3 Batch 0 spike runs 49781647768/50024302727) | **Stays a non-claim; NO Phase 4 work** unless a netns-capable environment appears. Recorded re-entry trigger: a runner/environment that can actually launch Chrome-in-netns and run the counting-UDP leg, at which point the pre-registered spike protocol from Phase 3 is re-run before any claim changes | The Phase 1/3 environments could not prove the negative; repeating the spike in the same class of environment buys nothing. Cluster workers must not claim network isolation either — a worker is a browser host with the same boundary, and docs/capability surfaces say so | None (tracked here; Batch 1 design must not assume UDP containment for worker networking) | No closing artefact in Phase 4. Exit table restates the non-claim verbatim; trigger recorded here is the evidence that re-opens it |
| P4R-5 | R7: store bottleneck carried measured (192.82 pps median at `42da35a`, 91–94% top-level store share) | **Cluster batch re-baselines throughput on the cluster path** (Batch 2, against the Batch 0 single-node comparator). Optimisation only with before/after evidence on the same fixture + head; otherwise carried measured with fresh numbers. Neither `42da35a` figure is quoted as current after Batch 2 records its baseline | The governing question for Phase 4 is not single-node store share but whether the PG frontier/lease path becomes the scaling ceiling at 3 workers; that can only be answered by measuring the cluster path, and any fix must beat evidence, not anecdote | Batch 2 (re-baseline + any evidenced optimisation); Batch 6 restates | Bench artefacts: Batch 0 single-node comparator + Batch 2 cluster-path phase split (1/2/3 workers), recorded decision (fix with before/after runs, or carried measured with numbers) |
| P4R-6 | R5: real-user U11 outstanding (owner-arranged) | **Pre-launch blocker for any PUBLIC launch claim; not a Phase 4 code blocker.** Tracked here, never automated, never worded as met. Studio work in Batch 5 must not present scripted smoke as the U11 run | D4 is an owner decision: a scripted substitute is supporting evidence only, and Phase 2/3 exits already recorded the criterion UNMET on exactly that basis. Nothing in Phase 4 changes that ownership | Owner (tracked; no batch owns code) | Dated real-user run record appended by the owner closes it. CI transcripts never close this row; Batch 6 restates it if still outstanding |
| P4R-7 | R11: trademark clearance outstanding (owner legal gate) | **Publication still gated.** Phase 4 releases remain local/CI artefacts unless cleared. The Batch 6 SDK-cadence/docs-site work is worded accordingly: the docs site can exist and build green in-repo (and in preview) without publishing packages; no artefact may say or imply `pip install nyx-py` / npm / crates / Docker publication happened | Names are decided (`nyx-py` import `nyx`, `@nyx-js/sdk`, `nyx-*`, `shinzero/nyx`; bare `nyx` taken) but clearance is an owner-side legal gate no CI run can discharge — identical basis to the Phase 3 demo leg | Owner (gate); Batch 6 (wording + build) | Owner-recorded clearance decision (dated) closes the gate if it clears. Otherwise Batch 6 evidence shows in-repo builds green and the publish leg explicitly marked gated — never worded as shipped |
| P4R-8 | R12: screencast limits (partial-pass envelope, no resize, credentialed-profile live-view deny) | **Carry as-is.** Phase 4 live-view work only if cluster sessions need it (default: unchanged, capability flags and Studio wording honest). Batch 4's CDP-attach spike must not silently widen live-view claims, and Batch 5's Studio work keeps the partial-pass disclosure text verbatim where it appears | R12 was arbitrated at Phase 3 exit with its wording verbatim (52 frames/65.2 s, ≥60 bar failed in-log, max fps unmeasured, no resize, credentialed deny-by-default). Phase 4 has no roadmap live-view criterion; re-litigating the envelope costs a probe slot for no claim gained | None unless triggered (Batch 4 spike / Batch 5 Studio, if they touch the surface — touch-decision recorded) | Exit restatement verbatim if unchanged. If a batch does touch it: probe-backed evidence recorded before any wording moves |

### P4R-3 per-item dispositions (normative)

| # | Item (source) | Disposition | Owning batch | Closing evidence |
|---|---|---|---|---|
| 1 | Redirect-deny wire test — cross-host redirect denial in the `nyx-llm` HTTP client is code-verified, no stub serves a redirect (qa-batch4-delta §C) | **Batch 0 sweep (test-only).** Loopback stub serves a cross-host redirect; assert the typed denial on the wire and zero second request | Batch 0 | Named wire test green in `rust.yml` (e.g. `llm_http_cross_host_redirect_denied_on_wire`) |
| 2 | Transport-level `llm:egress` denial tests — service-layer denial proven for `answer` and `llm:` extract; no test drives an egress-denied call through axum (REST) or rmcp (MCP) (qa-batch4-delta §D) | **Batch 0 sweep (test-only), folded with P4R-1** — the same answer surface is touched, so the transport legs land in the same batch | Batch 0 | REST + MCP transport tests: egress-denied `answer` returns the typed scope denial, provider call counter stays 0, deny audit row attributed to the agent principal; green in `rust.yml` |
| 3 | Refusal-floor boundary (exact 1/3) — the ≥⅓ matched-query-token floor in `answer` is proven only at its extremes (qa-batch4-delta §E) | **Batch 0, folded with P4R-1** (same `answer` surface) | Batch 0 | Constructed cases: exactly-⅓ overlap answers, just-below refuses with `REFUSAL_TEXT` and zero provider calls; named tests green |
| 4 | Settle-upward store assert — settle-above-estimate has no exact-over-reserve store assert; settle-below is exact (qa-batch4-delta §D) | **Batch 0 sweep (test-only).** Store-contract case asserting exact counters/ledger after an upward settle, on both backends | Batch 0 | Named contract test green under `store-contract.yml` (SQLite + PG) |
| 5 | Ticket failing-sink issue test — audit-fail-closed on view-ticket issue is code-traced; no test arms a failing sink on the issue path (qa-batch5-delta §D) | **Batch 0 sweep (test-only).** Reuse the existing failing-sink harness shape from the evaluate gate tests on the issue path: append failure ⇒ `AuditUnavailable`, no ticket exists | Batch 0 | Named test green in `rust.yml`; no product change expected — if the pin fails, stop ⇒ Flag (sweep rule above) |
| 6 | Second-socket holder test — holder binding proven at service layer; no test opens a second socket with a second principal's ticket simultaneously (qa-batch5-delta §F) | **Batch 0 sweep (test-only)** | Batch 0 | Real-listener WS test with two simultaneous sockets/tickets asserting single-holder enforcement at the transport layer; green in `rust.yml` |
| 7 | Studio pixel-change assertion — live-view e2e asserts frame counter + visibility, not image content change (qa-batch5-delta §H) | **Fold into Batch 5** (nearest batch touching the Studio surface; Batch 0 does not touch `ui/`). Named required deliverable of Batch 5, not optional: if Batch 5 entry finds the live-view spec untouched by its screens, extending that one spec is still in scope | Batch 5 | `ui.yml` live-view spec asserts decoded-pixel change between frames (fixture stimulus), green; if genuinely not landable, Batch 5 status records the carried-residual reason verbatim for exit restatement |
| 8 | Mixed-template learner halved-confidence test — the ×0.5 mixed-template fallback is implemented and documented, without a direct unit test (qa-batch3-delta §D) | **Batch 0 sweep (test-only).** Construct a mixed-template set; assert the halved confidence value and most-common-candidate selection | Batch 0 | Named unit test in the ladder suite green in `rust.yml` |
| 9 | `llm:` repair-failure first-call usage accounting — on the repair-call provider-error path, call 1's usage is released unrecorded (Phase 3 Batch 4 residual (f); security-batch4-delta §4/§7) | **FIX in Batch 0** (authorised product fix, the one non-test item besides P4R-1/P4R-2): on repair failure, call 1's provider-reported usage is **settled/recorded** (ledger row + reservation settle consistent with the existing unreported-usage semantics when the provider reports none) — never released silently to zero, never double-counting the errored repair call. Semantics pinned by test before the fix is shaped | Batch 0 | Fake-provider repair-failure test asserting call-1 usage recorded/settled exactly (counters + ledger), repair call contributes none; budget-exhaustion interaction asserted; green in `rust.yml` + `store-contract.yml` if the settle path moves |

## Locked constraints (do not relitigate)

- **Toolchain and pins:** Rust MSRV **1.94** (`Cargo.toml` `rust-version`
  — the executable source governs). Exact pins: `rmcp =3.13.0`,
  `chromiumoxide =0.9.1`, `object_store =0.14.2` (0.14.3 needs rustc
  1.95 > the 1.94 floor). Verified 13–15 Dec 2026 against crates.io;
  re-verify and date-stamp before touching any of them. New
  dependencies (PDF parser, CDP-attach test clients, dashboard
  tooling) follow the Phase 3 dependency-record rule: licence, MSRV ≤
  1.94, maintenance — verified against primary sources and committed
  **before** adoption. No record, no dependency.
- **No local builds:** all Rust verification on GitHub Actions only
  (`just lint` → `just test` → `just gen`, `--locked`). TOML/YAML/Python
  parse-checks and docs link checks are the only local runs permitted.
  `gh` is unauthenticated in this environment: land work via
  commits + push, read run results from the runner side, and record
  workflow + run ID + job + SHA in every batch status entry.
- **Docs authority:** `docs/planning/` is canonical; `research-docs/`
  is a frozen pre-Phase-0 snapshot — never edit it. This file and
  [`architecture.md`](architecture.md) live under `docs/phase4/`.
- **Determinism:** pure pipeline over the same snapshot + options
  (incl. `recipe_hash`, plugin hashes) + pipeline version +
  deterministic strategy. Render determinism is **given snapshot
  bytes**, not given URL. Heuristic *learning* is a separate meta-op
  emitting versioned recipes; LLM strategies are excluded from
  determinism claims. The Batch 3 PDF strategy is deterministic by
  design and inside the claim; nothing in Batch 4 widens it.
- **SSRF:** fetch path resolves once, rejects mixed answers,
  pinned-IP connect + SNI verify, per-redirect revalidation.
  Render/session traffic goes through the Nyx filtering proxy
  (Chromium does not inherit fetch guards). WebRTC-UDP containment is
  claimed only if P4R-4's trigger ever fires and passes — cluster
  workers included.
- **Untrusted content:** page content is always
  `source_trust: untrusted_web_content` — it never authorises tools,
  credentials, scopes, private hosts, or `evaluate`. Cluster workers
  commit results only under a valid fencing token; a worker's page
  content never authorises its own lease renewal or grant widening.
  PDF internals (embedded links/forms/JS) are likewise data, never
  instructions.
- **Identities never merge:** owner / provisioned agent principals /
  server API-key principals; dangerous powers need grant scopes
  (`session:evaluate`, `session:cdp`, `llm:egress`, `credential:use`,
  `net:private`, …). Secrets never travel via MCP elicitation forms.
  Worker identity is a fourth, distinct principal class designed in
  Batch 1 — it must not be conflated with any of the three above, and
  a worker principal holds no schedule-firing, principal-admin or
  grant power unless Batch 1 designs, scopes and tests it explicitly.
- **Schedules:** in single-node mode only `nyx serve` fires schedules
  (atomic lease/fencing in all backends; no file-lock model, no
  `--no-lock` blob mode). The cluster analogue — which personality
  fires schedules, under what lease, with what takeover semantics —
  is a Batch 1 design output with proof obligations, **not** an
  assumption this plan makes. Workers executing frontier batches is
  the roadmap's model (`architecture.md` §4.3 of the planning suite);
  schedule firing by workers is out unless Batch 1 designs and proves
  it (Flag F-7).
- **Surfaces:** optional MCP ops (`answer`, `search`) are always
  advertised and return `configuration_required` (503) until
  configured — never hide them (`search` stays 503 all Phase 4).
  API webhooks are HTTPS only; live view is ticketed WebSocket;
  profiles claim only what Spike S3 probes proved.
- **Browser layer:** engine-agnostic `BrowserRuntime` trait — no
  engine protocol types above it; Chromium/CDP is the v1 reference
  adapter; browser download is never mandatory (managed / system /
  remote), including on cluster workers. Dependency direction
  enforced by `scripts/check-deps.py` (surfaces → `nyx-iface` →
  platform → engine → store; two documented exceptions only).
  `nyx-iface` defaults stay serde/schemars only (utoipa opt-in for
  `nyx-server`; tokio never enters it).
- **Publication names:** PyPI `nyx-py` (import `nyx`), npm
  `@nyx-js/sdk`, crates `nyx-*`, Docker `shinzero/nyx`. Bare `nyx` is
  taken — never publish under it. Publication is gated on P4R-7.
- **Security/release (NFR-9):** no network calls to any nyx-project
  host, ever; SBOM on every release; platform code-signing from
  Phase 4 (signed checksums until then). Batch 6 records which level
  actually shipped — signed checksums at minimum — and must not word
  unsigned artefacts as signed.
- **Out of Phase 4 entirely:** WASM plugin runtime GA (Phase 5),
  `nyx-erebus` stealth sidecar linked into the default binary
  (never), search provider adapters (Phase 5; stub stays 503),
  operated signed plugin index (Phase 5), telemetry/accounts/
  monetisation (never). See §Not Phase 4.

## Batch sequence

Batches follow the Phase 1–3 pattern: each lands behind green cloud
CI, appends a dated status entry to this file (run log at the end —
append only, never rewrite a verdict), and names its evidence.
Batches overlap where safe; the dependency spine is **Batch 0
foundations → Batch 1 cluster design → Batch 2 cluster implementation
→ Batch 6 exit evidence**, with **Batch 3 (PDF)**, **Batch 4 (CDP
spike→subset)** and **Batch 5 (admin/observability)** independent of
the spine except where their entry gates say otherwise. Batch 1's
design gate and Batch 4's spike gate are hard gates: no implementation
claims before the recorded evidence exists.

| Batch | Goal (one line) | Exit evidence for the batch |
|---|---|---|
| **0 — Foundations & quick wins** | P4R-1 visibility fix, P4R-2 harness alignment, P4R-3 sweep dispositions, and the re-baselines later batches need | Named tests green (incl. foreign-principal not-found and both-backs settle assert); security delta for the visibility change; single-node comparator recorded; scored soak untouched |
| **1 — Cluster design** | Frontier table, batch leases, heartbeats, fencing, worker identity, PG schema deltas, migration design, failure semantics, scaling model — reviewed and signed off **before** any cluster code | Design + ADR record(s) in [`architecture.md`](architecture.md); security **and** architecture sign-off records committed; proof obligations for Batch 2 stated |
| **2 — Cluster implementation** | `--mode cluster/worker`, PG leases incl. frontier, migration tooling, compose reference deployment, 3-worker × 1M-page harness, zero-double-processing proofs | `store-contract.yml` PG lease suite + cluster harness run (1/2/3 workers, pre-registered scaling bound); stale-fencing and duplicate-claim proofs green |
| **3 — PDF parsing (FR-8)** | Deterministic text+layout extraction over snapshots, txt output, provenance/determinism contract, fixture corpus + fidelity scoring | Determinism replay byte-identical; fidelity score vs pre-registered bar recorded; malformed/encrypted PDF typed failures green |
| **4 — CDP attach compatibility (FR-9)** | 10-script spike first (Playwright + Puppeteer `connectOverCDP`), capability matrix from evidence only, lower-fidelity subset implemented and documented | Spike record with per-script verdicts + run IDs **before** implementation claims; matrix traceable leg-by-leg; "drop-in" language absent unless a class proved it |
| **5 — Admin & observability** | Studio principals UI, audit export, retention UI; Prometheus dashboards over verified `/metrics`; `nyx studio --profile` behaviours | `ui.yml` e2e (admin flows, authz denials, pixel-change assert per P4R-3.7); metrics contract + dashboard artefacts validated in CI |
| **6 — Ops runbook & exit evidence** | Backup/restore/upgrade/rollback exercised on compose (PG+S3); 3-worker 1M-page exit run restated; SDK cadence + docs site GA (in-repo); evidence table for chief arbitration | Ops exercise record + run IDs; exit table complete (below); exit **not** declared here — chief arbitrates |

Internal gates for every batch (merge blockers, not exit criteria):
`just lint` (fmt + clippy `-D warnings` + dep-direction check) →
`just test` (`--locked`) → `just gen` clean;
NyxBench nightly floors unregressed (`testing-and-benchmarks.md` §6
gate 2: throughput ≥98% of previous release); security review recorded
before any new power (worker claims, CDP exposure, admin surfaces,
exports) is reachable from a non-owner surface. Evidence format per
batch, without exception: workflow name + run ID + job + commit SHA,
linked from the batch status entry. **Pre-registration discipline**
(Phase 3 precedent): any threshold that will gate a scored run —
scaling bound, PDF fidelity bar, soak-style budgets — is written down
and committed **before** the scored dispatch, and may not be loosened
after it.

### Batch 0 — Foundations & quick wins (P4R-1, P4R-2, P4R-3 sweep, re-baselines)

- **Goal:** the inherited product gap (answer-by-URL), the soak-harness
  wording fault, and the carried QA pins are closed or dispositioned
  behind green CI, and later batches get honest baselines — before any
  Phase 4 feature work starts.
- **In scope:** P4R-1 corpus visibility for sync-scrape snapshots in
  answer/recall by URL and by id, per creating principal
  (`crates/nyx-jobs` answer/recall paths; `crates/nyx-store` visibility
  query/attribution if the design requires; MCP/REST wiring only as
  needed); P4R-2 drained-sample collection (five drained samples in
  the drain poll, mean over drained only) **or** the honest rewording,
  chosen and recorded at entry, in `bench/harness/` soak code +
  methodology wording; P4R-3 items 1–6, 8 (test-only sweep) and item 9
  (the authorised `llm:` repair-failure accounting fix, in
  `crates/nyx-extract`/`crates/nyx-jobs` settle path); re-baselines:
  single-node crawl throughput + store phase split on the Batch 0 head
  over the existing bench fixture (the comparator Batch 2 scales
  against), recorded with numbers.
- **Out of scope:** cluster design or code (Batch 1–2); PDF, CDP attach,
  Studio admin (Batches 3–5 — the Studio pixel-change pin is item 7,
  owned by Batch 5); re-running or re-scoring the Phase 3 soak (P4R-2
  is future-soak hygiene only); any P4R-3 product change beyond item
  9's accounting fix without a recorded Flag + chief re-disposition.
- **Entry gate:** Phase 3 exit declared (done, 31 Dec 2026);
  [`architecture.md`](architecture.md) landed and read for any
  visibility-mechanism placement it dictates (P4R-1/P4R-2/P4R-3 do not
  wait on it if it slips, but conflicts are recorded under §Flags).
- **Deliverables:** code in `crates/nyx-jobs` (+ `nyx-store`,
  `nyx-extract`, `nyx-llm` tests, session/WS tests in `nyx-session`/
  `nyx-server`); harness change in `bench/harness/`; Batch 0 status
  entry with the re-baseline artefacts and the P4R-2 choice recorded.
- **Acceptance (CI-verifiable):** `rust.yml` green incl. — P4R-1:
  agent-principal answer-by-URL succeeds on a sync-scrape fixture,
  foreign principal indistinguishable not-found, recall agrees for the
  creator; P4R-3.1 wire redirect-denial test; P4R-3.2 REST + MCP
  transport egress-denial tests (provider counter 0, audit row);
  P4R-3.3 exact-⅓ answers / just-below refuses; P4R-3.5 failing-sink
  ticket-issue test; P4R-3.6 second-socket holder test; P4R-3.8
  halved-confidence learner test; P4R-3.9 repair-failure usage test
  (call-1 settled/recorded, no double count). `store-contract.yml`
  green incl. P4R-3.4 settle-upward exact assert on SQLite **and** PG.
  P4R-2: labelled non-evidence plumbing smoke showing the drained
  statistic (or reworded criterion) computed from artefacts. Bench
  dispatch artefact with the single-node comparator + phase split.
  `just gen` clean (no API change expected; any diff is explained).
- **Security/QA gate:** delta security review under
  `docs/phase4/reviews/` covering the P4R-1 visibility change and the
  P4R-3.9 accounting fix **before** Batch 1 entry — the visibility
  change widens *who can resolve what*, so its foreign-principal
  not-found test is a merge blocker, not a follow-up. QA: P4R-3 pins
  checked against their source delta wording (no weakened assertions).
- **Docs to update:** this file (Batch 0 status; P4R-1/2/3 rows
  annotated with verdicts — decisions above are not rewritten);
  `answer`/recall user docs (by-URL semantics for the creating
  principal); soak methodology wording in the harness.

### Batch 1 — Cluster design (docs/ADR-gated; no cluster code)

- **Goal:** a reviewed, signed-off cluster design — frontier table,
  batch leases, heartbeats, fencing tokens, worker identity/auth, PG
  schema deltas, migration tooling design, failure semantics and a
  scaling model — **before** Batch 2 writes cluster code. Roadmap:
  "Cluster design first … then implementation."
- **In scope:** design content owned by
  [`architecture.md`](architecture.md) (parallel track) — this batch
  reviews, arbitrates and gate-records it; specific obligations the
  design must answer: frontier schema + claim-batch query pattern
  under PG contention (batch size, fairness across jobs/hosts);
  lease grant/renew/expiry + heartbeat cadence and clocks; fencing
  token minting and the commit-time check that stale workers cannot
  commit; worker identity/auth (principal class, credential issuance,
  revocation, coordinator↔worker transport trust); PG schema deltas
  over the Phase 2 schema (up/down, backup-aware migration tooling
  design); failure semantics with proof obligations — worker death
  mid-batch, lease expiry race, duplicate-claim impossibility, stale
  commit rejection, coordinator death/takeover, schedule-firing
  analogue (§Locked constraints; Flag F-7); cross-worker politeness
  (the planning-suite per-host governor is process-local — the design
  states the distributed mechanism and its proof); blob/S3 consistency
  (snapshot commit vs object visibility ordering); scaling model +
  **pre-registered linear-ish bound and 1M-page fixture definition**
  (Flag F-5); compose topology (extending `deploy/docker-compose.yml`)
  and the Helm decision record (roadmap default: community chart,
  official only on enterprise demand — Flag F-2); observability series
  Batch 2 must emit. ADR record(s) drafted and linked (promotion into
  `docs/planning/04-adrs/` only on chief acceptance; no silent
  promotion).
- **Out of scope:** cluster implementation in any crate (throwaway
  spikes/prototypes only, explicitly labelled as such and never cited
  as evidence); Redis as a required component (optional accelerator,
  never required — planning ADR-0005); multi-coordinator active-active
  unless the design adopts it with proofs; official Helm chart
  (Flag F-2 decision otherwise).
- **Entry gate:** Batch 0 exit recorded (P4R-1 fix green — cluster
  workers inherit the corpus-visibility semantics, so they must not be
  built on the broken shape); [`architecture.md`](architecture.md)
  landed in a reviewable state.
- **Deliverables:** design sections in `docs/phase4/architecture.md`;
  ADR record(s) under `docs/phase4/` (promoted only as above); any
  labelled throwaway spike records under `docs/phase4/`; Batch 1
  status entry carrying the pre-registered scaling bound + fixture
  definition and the Helm decision.
- **Acceptance (CI-verifiable):** this is a docs gate — acceptance is
  the recorded reviews, checked mechanically where possible: security
  sign-off record **and** architecture sign-off record under
  `docs/phase4/reviews/` (separate records, separate verdicts, each
  naming the design sections it judged); a design-obligations checklist
  in the Batch 1 status entry with every item above marked
  decided-with-rationale or explicitly deferred-with-owner (silent
  omission is a gate failure); docs link/fence checks clean. **No
  Batch 2 commit lands before both sign-off records are committed** —
  that ordering, verifiable in git history, is the gate.
- **Security/QA gate:** the security record covers worker authn/z,
  coordinator trust boundary, PG credential handling (env/config,
  never logged, never committed), SSRF/politeness across workers,
  untrusted-content handling by workers, and lease/fencing abuse
  cases (stale worker, revived worker, double claim). Architecture
  record covers contention, backpressure, version skew (worker ≠
  coordinator), and operability (upgrade/rollback hooks Batch 6
  exercises). QA reviews the proof obligations as testable statements.
- **Docs to update:** [`architecture.md`](architecture.md) (design);
  planning-suite specs (`data-model.md`, `api-spec.md`) **only** via
  recorded amendments where the design contradicts them — contradictions
  are Flags, not silent edits.

### Batch 2 — Cluster implementation (FR-14)

- **Goal:** the designed cluster runs: coordinator + workers over PG
  leases with frontier batches, fencing, heartbeats; migration tooling;
  compose reference deployment; and a 3-worker × 1M-page fixture crawl
  proving linear-ish scaling with zero double-processing.
- **In scope:** `--mode cluster` on `nyx serve` (coordinator) and the
  real `nyx worker --mode worker` personality (replacing the honest
  stub at `nyx-cli/src/main.rs:385,2776`), mechanisms and surfaces
  exactly as Batch 1 designed; PG frontier table + batch claim/
  heartbeat/complete with fencing-token commit checks; worker
  principal issuance/revocation per design; PG schema deltas +
  migration tooling (up/down, backup-aware — command surface as
  designed); schedule firing by the designed personality only
  (Batch 1 analogue, with its lease proof); cross-worker politeness
  mechanism as designed; compose reference deployment extending
  `deploy/docker-compose.yml` (coordinator + worker services, PG,
  S3-compatible blob endpoint via env; a local object-store test
  service only if Batch 1 adopted one for the exercise harness,
  labelled as a test double); cluster metrics series (frontier depth,
  lease claims/expiries, fencing rejections, worker heartbeats);
  3-worker × 1M-page fixture harness (fixture defined in Batch 1)
  with 1/2/3-worker scaling measurement; P4R-5 cluster-path store
  re-baseline (+ optimisation only with before/after evidence).
- **Out of scope:** official Helm chart (Flag F-2; community pointer
  in docs only unless the recorded decision says otherwise); Redis
  required path; new browser engines or worker-side protocol types
  above `BrowserRuntime`; multi-tenancy/fleets (FR-27/35);
  optimising without before/after evidence (P4R-5).
- **Entry gate:** Batch 1 exit recorded — **both sign-off records
  committed** (hard gate); Batch 0 single-node comparator recorded
  (P4R-5 denominator); scaling bound + fixture pre-registered in
  Batch 1 (not loosened after the harness's first scored dispatch).
- **Deliverables:** `crates/nyx-store` (frontier/lease schema,
  migrations, claim/complete with fencing), `crates/nyx-crawl` /
  `crates/nyx-jobs` (batch execution), `crates/nyx-cli` (`serve
  --mode`, `worker`), `crates/nyx-auth` (worker principals),
  `crates/nyx-server` (coordinator surface + metrics) / `nyx-mcp` only
  if the design touches them, `crates/nyx-iface` types iff designed
  (→ `just gen`); `deploy/docker-compose.yml` cluster extension;
  bench/harness cluster fixture + a dispatch workflow for scored runs
  (name recorded at entry, e.g. `cluster-scale.yml`); Batch 2 status
  with the P4R-5 decision.
- **Acceptance (CI-verifiable):** `rust.yml` green; `store-contract.yml`
  green on PG incl. named proofs: two workers never claim the same
  frontier row/batch; expired lease reclaimable by exactly one worker;
  stale fencing token commit rejected (and audited/counted); duplicate
  page-key completion idempotent (zero double-processing at store
  level); migration up/down round-trip on a populated DB.
  Cluster-scale dispatch run recorded: 1M-page fixture, 3 workers,
  scaling vs the pre-registered bound, per-page-key completion count
  exactly-once asserted in the harness artefact, worker-kill-mid-batch
  leg recovered via lease expiry with no duplicate completions.
  Wire/auth tests: unauthenticated worker cannot claim; revoked worker
  cannot renew/commit. Politeness leg: per-host rate across 3 workers
  within the fixture's configured interval (interval recorded; claim
  bounded to the fixture). `just gen` clean.
- **Security/QA gate:** delta security review of worker auth + fencing
  + coordinator trust before the worker personality is reachable
  beyond loopback fixtures; QA: duplicate-claim and stale-commit
  adversarial cases as named tests, kill/expire race rehearsals.
- **Docs to update:** ops/self-hosting docs (cluster topology, worker
  provisioning, compose quickstart); migration/upgrade notes (schema
  delta + backup-before-migrate warning); metrics reference (new
  series); this file (Batch 2 status; P4R-5 row annotated).

### Batch 3 — PDF parsing (FR-8)

- **Goal:** deterministic, layout-aware PDF text extraction over
  existing snapshots — no fetch — with txt output and a
  provenance/determinism contract (same bytes → same artefacts),
  proven on a fixture corpus with fidelity scoring.
- **In scope:** PDF strategy/module (home and surface placement —
  extract strategy, CLI, REST/MCP — are **decided in
  [`architecture.md`](architecture.md)** and recorded at Batch 3 entry;
  this plan sequences whichever placement was decided, it does not
  re-decide it); text + layout extraction (reading order, page
  boundaries, heading/block structure as the design specifies); txt
  output format (FR-8 plain-file outputs); provenance on every output
  (source snapshot sha256, page span, pipeline version, strategy);
  determinism: pure function of snapshot bytes + options + pipeline
  version (inside the NFR-8 claim); fixture corpus (rights-cleared or
  generated PDFs: multi-page, multi-column, headings, lists, tables-
  as-text, hyphenation/ligatures as generated) + fidelity scoring
  (token/text accuracy vs ground truth, methodology recorded at
  entry); failure classes as typed errors (malformed, encrypted,
  oversized, page-count cap).
- **Out of scope:** OCR of scanned-image PDFs (recorded non-goal for
  FR-8 as worded — text+layout over embedded text); PDF generation/
  editing/form-filling; fetching PDFs at extract time (snapshots
  only — ingestion stays the fetch/crawl paths' job); LLM
  summarisation of PDFs; embedded PDF JavaScript/links ever being
  followed or authorised (links are data in the output, never fetch
  instructions).
- **Entry gate:** [`architecture.md`](architecture.md) placement
  decision recorded at Batch 3 entry (Flag F-3); **dependency gate:**
  parser dependency verified against primary sources (licence, MSRV ≤
  1.94, maintenance, no network-at-parse-time behaviour) with a
  date-stamped record committed before adoption; fidelity metric +
  bar pre-registered at entry before any scored run.
- **Deliverables:** implementation in the crate(s) the architecture
  track named (candidate homes: `crates/nyx-extract` for a ladder
  strategy, `crates/nyx-jobs` for a snapshot-processing op — entry
  records the choice); surface wiring iff decided (`nyx-cli`,
  `nyx-server`, `nyx-mcp`, `nyx-iface` → `just gen`); fixture corpus +
  scorer under `bench/` or the harness home the entry records;
  dependency record under `docs/phase4/`.
- **Acceptance (CI-verifiable):** `rust.yml` green incl. determinism
  replay (same snapshot bytes + options + pipeline version → txt and
  layout artefacts byte-identical across double runs), provenance
  assertions (snapshot sha + page spans on every block), typed-failure
  tests (malformed/encrypted/oversized PDFs fail typed, never panic,
  never hang past the configured caps), untrusted-input bounds tests
  (page/size caps enforced; embedded links/JS produce no fetch/tool
  effect). Fidelity run recorded (bench dispatch or `rust.yml` leg as
  entered): score vs the pre-registered bar on the frozen fixture
  corpus, corpus manifest hashed in the status entry before scoring.
  `just gen` clean if surfaces moved.
- **Security/QA gate:** parser-as-untrusted-input review record
  (threats: decompression bombs, malicious objects, hangs — caps and
  timeouts named); QA: adversarial fixtures (corrupt cross-reference,
  cyclic objects, huge page counts) as named tests.
- **Docs to update:** extraction-spec PDF strategy status; user docs
  (txt output semantics, limits incl. no-OCR boundary stated plainly);
  format/provenance reference.

### Batch 4 — CDP attach compatibility (FR-9; spike-gated)

- **Goal:** Playwright/Puppeteer `connectOverCDP` against Nyx sessions
  becomes usable for the subset a 10-script corpus spike actually
  proves — documented lower-fidelity, never dressed as "drop-in".
- **In scope, in this order:** (1) **spike first** — a 10-script corpus
  spanning contexts, popups and downloads (script list + client
  versions pinned and recorded **before** the run), each script driven
  via Playwright `connectOverCDP` **and** Puppeteer `connectOverCDP`
  against real Nyx sessions on hermetic loopback fixtures, per-leg
  verdicts (pass / lower-fidelity / fail) with artefacts; (2) a
  capability matrix derived **from spike evidence only** — per script
  class (connect/handshake, context create/close, popup handling,
  download handling, navigation/evaluate subset actually exercised),
  per client; (3) implementation of the proven lower-fidelity subset
  only, behind the existing `session:cdp` grant model (authenticated
  `wss://` off-loopback, owner allow-list, credentialed profiles
  never over external CDP without attestation — Phase 3 F-4 design
  stands); (4) user/docs wording of the matrix, with known limits
  named. No Playwright wire-protocol clone (FR-9 explicit).
- **Out of scope:** any "drop-in replacement" claim (forbidden unless
  the spike proves it per script class — and even then the matrix
  wording governs); CDP exposure beyond the reviewed grant model;
  credentialed-profile attach expansion; BiDi anything; implementing
  classes the spike failed (they are documented limits, not backlog
  silently absorbed).
- **Entry gate (hard):** spike script list pre-registered at batch
  entry; **no implementation claims before the spike record is
  committed** — the spike record (environment, pinned client +
  Chromium versions date-stamped, per-script per-client verdicts, run
  IDs) is the gate artefact. Spike runs in CI (dispatch workflow,
  e.g. `cdp-attach-spike.yml`) or as recorded harness dispatches —
  never as local-build evidence.
- **Deliverables:** spike record under `docs/phase4/` (corpus scripts
  committed as fixtures, hermetic targets only); capability matrix
  (docs + [`architecture.md`](architecture.md) cross-link);
  implementation in `crates/nyx-render` / `crates/nyx-session` /
  `crates/nyx-server` per the architecture track's placement;
  contract tests for the implemented subset.
- **Acceptance (CI-verifiable):** spike dispatch run(s) recorded with
  IDs, all 10 scripts × both clients accounted (no silent omissions —
  an unrun leg is a recorded fail-to-run, not a pass); every matrix
  cell traceable to a spike leg; `rust.yml` green incl. subset
  contract tests (connect, context lifecycle, popup/download legs as
  proven) and negative tests (`session:cdp` absent ⇒ denied +
  audited; credentialed profile over CDP ⇒ denied); docs grep-clean
  for "drop-in" outside negations/quoted limits.
- **Security/QA gate:** security review record for the attach exposure
  (who may connect, to what, with what session binding; CDP content
  stays `untrusted_web_content`; SSRF proxy posture unchanged for
  Nyx-launched browsers) **before** the endpoint is reachable beyond
  loopback/owner fixtures. QA: spike-failure classes become named
  known-limit tests or documented exclusions — none vanish.
- **Docs to update:** capability matrix + migration guidance (what
  `connectOverCDP` scripts will/won't do, per class); session docs
  attach section; this file (Batch 4 status; P4R-8 touch-log entry —
  expected: live-view surface untouched).

### Batch 5 — Admin & observability (FR-33/34/41 slices, P4R-3.7)

- **Goal:** the team-server operator surfaces — Studio principals UI,
  audit export, retention policies UI; Prometheus dashboards over the
  verified `/metrics` contract; honest `nyx studio --profile`
  multi-instance behaviours.
- **In scope:** entry inventory first (recorded in the Batch 5 status
  entry): existing `/metrics` series (five `Metrics` series +
  `nyx_audit_dropped_total`, `nyx-server/src/lib.rs:395-439,2710`ff),
  existing principals/audit/retention APIs and their scopes, existing
  `--profile` plumbing in `nyx-cli`, existing retention classes
  (planning `data-model.md` §5). Then: Studio principals screens
  (list/create/revoke/rotate as the APIs support, same powers as the
  API — the UI widens nothing; secrets shown once at creation, never
  listed); audit export (bounded/streamed export of the audit log
  under existing scopes, export itself audited; format decided at
  entry); retention policies UI (edit only policies the API exposes
  or Batch 5 adds auditably; GC semantics unchanged); missing metrics
  series (cluster series from Batch 2 verified end-to-end here;
  admin/export counters if needed) + dashboard artefacts (e.g.
  Grafana JSON under a recorded repo home, importable against
  `/metrics`, no hosted service); log/metrics polish limited to
  gaps the inventory proves (NFR-12 trace chain job → page → snapshot
  surfaced uniformly, including cluster runs); `nyx studio --profile
  <name>` selecting that profile's config/store (behaviour defined
  at entry from the existing flag plumbing; unbuilt supervision —
  spawning/supervising N instances — stays honestly unavailable
  rather than half-claimed); **P4R-3.7 Studio pixel-change assertion**
  in the live-view e2e spec.
- **Out of scope:** FR-35 orgs/multi-tenancy and FR-27 fleets (v2,
  §Not Phase 4); any account system (never — principals/keys are the
  model); FR-26 full OS keychain (**dispositioned out** — see table
  under §Scope ledger and Flag F-1: Batch 5's admin surface is
  principals/audit/retention, not the credentials vault; if entry
  inventory finds a genuine vault-admin requirement, stop and record
  a Flag for chief arbitration before any keychain work); hosted
  dashboards/telemetry phone-home (never — dashboards are local
  artefacts over the local endpoint); widening any scope because a
  screen is convenient.
- **Entry gate:** Batch 2 metrics surface stable (cluster series
  exist or their absence is the recorded gap Batch 5 closes);
  inventory recorded at entry (existing series/APIs/profile plumbing
  named with file references, dashboard + export formats decided);
  FR-26 touch-check recorded (Flag F-1 disposition confirmed or
  escalated — not silently crossed).
- **Deliverables:** `ui/` screens (principals, audit export,
  retention) + e2e specs; `crates/nyx-server` endpoints/series only
  where inventory proves gaps (`nyx-auth`/`nyx-store` if the export
  or policy surface needs them); `crates/nyx-cli` `studio --profile`
  wiring; dashboard artefacts (recorded home, e.g. `deploy/grafana/`
  or `docs/ops/`); metrics contract tests.
- **Acceptance (CI-verifiable):** `ui.yml` green incl. e2e: principals
  create/list/revoke through the UI with authz denials for
  under-scoped principals; audit export shape/content + foreign-
  principal denial + export-audited row; retention edit audited and
  effective on a fixture; `nyx studio --profile` launches against the
  named profile's isolated store (second profile's data absent);
  P4R-3.7 pixel-change assertion in the live-view spec. `rust.yml`
  green incl. `/metrics` contract test (authenticated series present,
  unauthenticated denied) and dashboard-artefact validation (JSON
  parses; every panel query targets a series the endpoint emits —
  checked in CI, not by eye). No secret values in any list/export
  surface (asserted by test).
- **Security/QA gate:** admin-surface security review record before
  the screens ship (Studio CSRF posture unchanged, elicitation gate
  unchanged for consequential ops, key display-once rule, export
  contents treated as sensitive metadata); R4 touch-decision recorded
  (audit export touches the audit surface — rotation race stays a
  documented residual unless entry finds a cheap correct fix, in
  which case it is scoped here with its test, never absorbed
  silently); QA: under-scoped-principal denial per screen as named
  tests.
- **Docs to update:** admin/operator docs (principals, audit export,
  retention); dashboards import guide; `--profile`/Studio docs;
  metrics reference (series catalogue).

### Batch 6 — Ops runbook & exit evidence (no declaration — chief arbitrates)

- **Goal:** exercise the operations story end-to-end on the compose
  deployment and assemble the Phase 4 exit-evidence table + arbitration
  checklist. This batch **does not declare Phase 4 exit**.
- **In scope:** ops runbook exercised end-to-end on the compose
  reference deployment (PG + S3-compatible blobs): backup (PG +
  blob/object inventory taken consistently), restore into a fresh
  compose stack (jobs/datasets/snapshots integrity verified by counts
  + hashes), upgrade (previous-schema deployment → current via the
  Batch 2 migration tooling), rollback (per Batch 1 design: down
  migration or restore-from-backup — whichever the design honestly
  supports, exercised as designed and worded as exercised); each leg
  timed and recorded. The 3-worker × 1M-page exit run restated at the
  exit head (Batch 2 harness, Batch 1 pre-registered bound unchanged —
  restated, not re-tuned). SDK release cadence: SDK builds packaged
  from the exit tag/head as CI artefacts with the Phase 3 discipline
  (local/CI artefacts; publication only if P4R-7 clears); NFR-9
  signing level recorded (signed checksums at minimum; platform
  signing only if actually landed and verifiable). Docs site GA:
  in-repo site builds green in CI (self-hosting guide incl. cluster/
  compose/ops, plugin authoring guide per roadmap — plugin *authoring*
  docs describe the v1 internal slot honestly, FR-43b GA is Phase 5);
  site may be previewed in-repo without publishing packages (P4R-7).
  Completion of the exit-evidence table below (`Evidence required`
  column is the checklist; run/artefact/verdict columns filled from
  recorded runs only); carried-residual restatement (P4R-4 non-claim,
  P4R-5 numbers, P4R-6 owner blocker, P4R-7 gate, P4R-8 verbatim if
  unchanged, R4/R8 by reference); arbitration checklist for the chief.
- **Out of scope:** declaring exit (chief arbitrates, Phase 1–3
  precedent); publishing PyPI/npm/crates/Docker without P4R-7
  clearance; re-running scored runs until green or loosening any
  pre-registered bound after dispatch (a failed/missed bound is
  recorded as such); fixing Batch 2–5 findings inside the exit batch
  beyond recorded, scoped repairs the chief accepts (findings
  otherwise become arbitration items).
- **Entry gate:** Batches 0–5 exit evidence recorded; exit-run
  parameters (cluster bound, fixture, compose versions, previous
  schema version for the upgrade leg) pre-registered in the Batch 6
  entry before any scored dispatch; P4R-7 status written down
  (cleared or still gated — either way the cadence scripts the
  artefact leg).
- **Deliverables:** ops runbook (`docs/phase4/ops-runbook.md` or the
  home Batch 6 entry records) + exercise record with run IDs/timings;
  compose ops-e2e workflow (name recorded at entry); cluster-scale
  exit run artefact; docs site source + build record; SDK artefact
  record + signing-level statement; completed exit-evidence table in
  this file; arbitration checklist (criterion → evidence → residual
  wording for the chief's declaration, mirroring Phase 3's form).
- **Acceptance (CI-verifiable):** named workflow runs recorded with
  IDs: ops exercise (backup→destroy→restore→verify, upgrade,
  rollback legs each asserted in-workflow, artefacts uploaded);
  cluster-scale exit run green against the pre-registered bound with
  exactly-once completion counts; docs-site build green;
  `rust.yml` + `ui.yml` + `sdks.yml` green at the exit head;
  release-artefact checksum verification leg green. Evidence format
  as everywhere: workflow + run ID + job + SHA in the Batch 6 status
  entry.
- **Security/QA gate:** final security delta review + QA closeout
  records under `docs/phase4/reviews/` (both sign-offs precede
  arbitration; the accepted-residual list there is part of the exit
  record by reference). No sign-off, no arbitration pack.
- **Docs to update:** this file (Batch 6 status + evidence table);
  ops runbook (as exercised, not as hoped); `CHANGELOG` entry and
  migration notes for the Batch 2 schema delta
  (`testing-and-benchmarks.md` §6); publication-status statement
  (artefacts built; published only if P4R-7 cleared — never worded
  otherwise).

## Phase 4 exit-evidence table (Batch 6 completes the evidence columns; chief arbitrates)

| # | Roadmap criterion (verbatim core) | Evidence required | CI run(s) / artefact | Verdict |
|---|---|---|---|---|
| 1 | 3-worker cluster crawl on 1M-page fixture corpus, linear-ish scaling, zero double-processing (lease/idempotency proofs) | Cluster-scale dispatch over the Batch 1-defined 1M-page fixture at 3 workers (1/2-worker comparators from Batch 2); measured scaling vs the pre-registered bound; exactly-once per-page-key completion counts; lease/idempotency proof tests (no double claim, expired-lease reclaim, stale-fencing rejection) | | |
| 2 | ops runbook exercised end-to-end (backup, restore, upgrade, rollback) | Compose (PG+S3) exercise record: backup taken, restore into fresh stack with integrity verification (counts + hashes), upgrade from previous schema via migration tooling, rollback as designed — each leg timed, asserted in-workflow, artefacts uploaded | | |

Carried residuals to be restated in the arbitration pack (not
criteria): P4R-4/R1 non-claim verbatim (no Phase 4 work; trigger
recorded); P4R-5 measured numbers (Batch 2 baseline, fix only with
before/after evidence); P4R-6/R5 owner U11 pre-launch blocker;
P4R-7/R11 publication gate status; P4R-8/R12 partial-pass wording
verbatim if unchanged; R4 audit rotation race (touch-decision from
Batch 5); R8 WSL2 claim boundary (only if triggered); security
residual (iii) lineage — published-install leg still gated unless
P4R-7 clears. Batch deliverables that are **not** roadmap exit
criteria (PDF Batch 3, CDP subset Batch 4, admin/observability
Batch 5) are evidenced in their batch status entries and summarised
for arbitration, but do not silently become exit criteria here.

## Not Phase 4

| Item | Home | Why |
|---|---|---|
| WASM plugin runtime GA (FR-43b), operated signed plugin index | Phase 5 | Roadmap Phase 5; v1/Phase 4 ship the internal `nyx-plugin-api` slot only (FR-43a). Docs-site plugin-authoring guide (Batch 6) describes the slot honestly, not a GA runtime |
| `nyx-erebus` stealth sidecar + CAPTCHA-solver adapters (FR-44) | Phase 5 | Separate counsel-gated native sidecar, never linked into the default binary; roadmap Phase 5 carries the counsel-review gate |
| Search provider adapters — full (FR-45) | Phase 5 | `search` stays advertised `configuration_required` (503) through Phase 4, asserted in `mcp_surface` regression |
| Public recipe import/sharing surface (FR-20 v2 sense) | v2 / later | §8 ledger; Phase 3 F-1 lineage stands — internal serialised recipes only, no public import surface built here |
| Session fleets API + team quota APIs (FR-27) | v2 / later | §8 places FR-27 in v2; no Phase 4 roadmap bullet owns it (cluster workers are crawl executors, not session fleets) |
| Team/Org multi-tenancy, full (FR-35) | v2 / later | §8 places FR-35 in v2; Batch 5 principals UI is single-installation principal administration, not orgs/shared-dataset tenancy |
| OS keychain vault integration (FR-26 full) | v2 / later, unless Flag F-1 re-opens it | Dispositioned out above: no roadmap bullet, Batch 5 surface is not the vault, and per-platform keychain backends each need their own spike + dependency record. Passphrase-sealed v1 vault stands |
| Official Helm chart | Community unless demand justifies (Flag F-2) | Roadmap wording; Phase 4 ships the official compose quickstart. A recorded enterprise-demand decision is the only re-entry |
| Redis-required cluster path; OCR for scanned PDFs; browser download made mandatory on workers | Never / out | PG leases are the required path (Redis optional accelerator only); FR-8 is embedded-text extraction; browser sourcing stays managed/system/remote |

## Consolidated risks & mitigations

| # | Risk | Mitigation (where owned) |
|---|---|---|
| R-1 | Cluster design is under-specified where it matters (contention, fencing, politeness) and Batch 2 discovers it at 1M-page scale | Batch 1 obligations list + dual sign-off gate; proof obligations written as testable statements before code; throwaway spikes labelled, never evidence |
| R-2 | "Linear-ish scaling" is unfalsifiable as worded and gets fitted after the run | Batch 1 pre-registers the numeric bound + fixture before Batch 2's first scored dispatch; Batch 6 may not loosen it (Phase 3 pre-registration discipline) |
| R-3 | PG frontier becomes the bottleneck and silently caps scaling (P4R-5 successor) | Batch 2 re-baselines on the cluster path with phase split; optimisation only with before/after evidence; measured residual carried otherwise |
| R-4 | Worker auth/fencing is retrofitted after workers can claim work | Security sign-off at Batch 1 (design) **and** Batch 2 (delta) before non-loopback reachability; unauthenticated/revoked/stale-worker tests are merge blockers |
| R-5 | PDF parser dependency is unmaintained, mis-licensed, or unsafe on hostile input | Dependency gate at Batch 3 entry (record before adoption, MSRV ≤ 1.94); caps/timeouts + adversarial fixtures; typed failures only |
| R-6 | CDP spike is fitted to pass ("drop-in" by assertion) or the corpus dodges popups/downloads | Script list pre-registered (10 scripts, contexts/popups/downloads named), both clients, per-leg verdicts with run IDs; unrun leg = fail-to-run; matrix cells traceable to legs |
| R-7 | Scope colonisation by Phase 5/v2 items (WASM, erebus, search adapters, fleets, orgs, keychain) | §Not Phase 4 is normative for arbitration; `search`-503 assertion in regression; FR-26 re-entry only via Flag F-1 + chief arbitration |
| R-8 | Admin/observability screens widen powers or leak secrets (principals UI, audit export) | Batch 5 security review before ship; display-once keys, export audited, under-scoped denials as named tests; UI parity with existing API scopes |
| R-9 | Ops runbook is written aspirationally and fails only for real operators | Batch 6 exercises backup/restore/upgrade/rollback on compose as scored legs; rollback worded as exercised (down-migration vs restore-from-backup per Batch 1 design) |
| R-10 | Publication wording outruns the trademark gate (SDK cadence read as "released") | P4R-7 wording discipline in every Batch 6 artefact; local/CI artefact language mandatory unless the owner clearance record exists |
| R-11 | Schedule-firing analogue is assumed ("workers just fire") and double-fires under lease takeover | Batch 1 must design it with lease/takeover proofs (Flag F-7); Batch 2 tests zero double-fire across takeover, Phase 2 precedent |

## Flags recorded at plan time (arbitration/specification actions, not silently resolved)

- **F-1 — FR-26 full (OS keychain): dispositioned OUT, re-entry
  priced.** This plan dispositions FR-26 full out of Phase 4 (see
  §Scope ledger): no roadmap Phase 4 bullet names it, and Batch 5
  touches principals/audit/retention administration, not the
  credentials vault (`nyx-vault`). If any batch's entry inventory
  concludes a vault-admin surface genuinely needs a keychain backend,
  that batch stops and records a Flag here for chief arbitration —
  per-platform backends (Secret Service, macOS Keychain, Windows
  DPAPI/Credential Manager) each need a spike + dependency record,
  and none is smuggled in as a Batch 5 sub-item. Absent that
  arbitration, the disposition stands and Batch 6 restates it.
- **F-2 — Helm: community by default.** Roadmap: "Helm chart
  community-maintained unless enterprise demand justifies official
  support." No such demand is recorded at plan time, so Phase 4 ships
  the official compose quickstart only; Batch 1/2 records the decision
  and any demand evidence. An official chart re-enters only via a
  recorded decision, not by drift.
- **F-3 — PDF surface placement is the architecture track's call.**
  Whether FR-8 lands as an extract-ladder strategy, a jobs op, or
  both (strategy + thin CLI/REST exposure) is decided in
  [`architecture.md`](architecture.md); Batch 3 entry records the
  decision and proceeds. This plan's sequencing (determinism contract,
  corpus, scoring, security bounds) holds under any placement.
- **F-4 — CDP attach exposure model.** The spike (Batch 4) runs
  against loopback fixtures under the existing `session:cdp` grant
  model; any exposure beyond that (bind address, credential classes,
  multi-client contention on one session) is a security-review
  decision recorded in the spike record + matrix, informed by spike
  evidence — not pre-decided here. "Drop-in" language stays forbidden
  per class until proven (roadmap).
- **F-5 — Scaling bound + fixture definition are Batch 1 outputs.**
  "Linear-ish" and "1M-page fixture corpus" are roadmap words, not
  numbers; Batch 1 pre-registers the numeric bound, the fixture
  generation method (host count, politeness interval used in the
  fixture, page-size class), and the exactly-once counting method.
  Batch 2/6 measure against them; nobody tunes them after dispatch.
- **F-6 — `nyx studio --profile` semantics.** The global `--profile`
  flag exists (config + default store per profile); `nyx studio`
  currently ignores profiles (always spawns serve on a free loopback
  port). Batch 5 entry defines the honest semantics from that
  plumbing (profile-selected config/store/port behaviour) and builds
  only that; multi-instance supervision is **not** implied by the
  roadmap phrase "multi-instance profiles" and stays unbuilt unless
  entry evidence + chief arbitration say otherwise.
- **F-7 — Cluster schedule-firing analogue must be designed.**
  Single-node rule: only `nyx serve` fires schedules (scheduler
  lease). Batch 1 designs the cluster rule (which personality fires,
  lease/takeover semantics, worker exclusion) with proof obligations;
  this plan assumes nothing beyond "workers are frontier executors."
  Any design where workers fire schedules needs its double-fire
  proof stated in Batch 1 and tested in Batch 2.
- **F-8 — Carried-unchanged residuals R4/R8 touch-triggers.** R4
  (audit rotation race): Batch 5's audit export touches the audit
  surface, so Batch 5 records the touch-decision (fix scoped with
  test, or residual stands) — no silent absorption. R8 (WSL2
  boundary): no Phase 4 batch plans WSL2 claims; if Batch 6's
  clean-machine/docs work touches them, the Phase 3 trigger rule
  applies (re-verify cheaply or restate the boundary).

- **F-9 — Batch 0 P4R-1 implementation vs architecture §1.2 detail
  divergences (chief disposition; recorded 1 January 2027).** The
  Batch 0 fix (commit `63329dc`, landed green before
  `architecture.md` §1 was read in this batch — the tracks ran
  concurrently) is congruent in placement with §1.2: additive
  attribution table, scoped-visibility clause, creator threading
  via `ScrapeExecutionOptions`, fail-closed foreign not-found.
  Two design points diverge and are NOT silently normalised here:
  (i) §1.2 table `snapshot_urls(... requested_url, final_url ...)`
  with a first-writer `snapshots.principal_id` stamp vs the
  shipped `snapshot_origins(..., url, ...)` table with no
  `principal_id` stamp (visibility rides the origins clause
  only); (ii) §1.2 URL matching on `requested_url OR final_url`
  vs the shipped requested-URL-only match (pages-row precedent).
  Correcting either is cheap but is a chief re-disposition item,
  not a Batch 0 unilateral rewrite; Batch 1's design gate reviews
  `architecture.md` against the executable sources (authority
  order) and dispositions F-9 with it.
  **Disposition (chief, recorded at Batch 1 entry, 2 January
  2027):** adopt the shipped `snapshot_origins` model as
  security-equivalent (no `principal_id` stamp — the origins
  clause is strictly more precise); `architecture.md` §1.2
  amended in this batch (dated amendment note) to align detail
  to the shipped model. `final_url` recording is a Batch 1
  design decision: **record requested + final URL for sync
  origins in v12; frontier completions write no origin rows**
  (`cluster-design.md` §6). Security delta recommendation
  (`reviews/security-batch0-delta.md` §2) concurred: accept
  shipped, amend §1.2 at the Batch 1 gate, no Batch 0 rework.

## Open owner blockers (tracked, not code)

- **P4R-6 / R5 / U11 real-user run** — owner-arranged (D4 lineage);
  pre-launch blocker for any public-launch claim. Batches 0–6 proceed;
  launch wording must carry this row until the dated run record exists.
- **P4R-7 / R11 / trademark clearance** — owner-side legal gate on all
  publication names; Batch 6 scripts cadence + docs-site evidence
  around it (in-repo builds green; publish leg explicitly gated).

## Run log (append-only — mirror of PHASE3.md practice)

Each batch appends a dated status entry here: deliverables landed,
named tests, workflow + run ID + job + SHA evidence, security/QA
review links, residuals touched (P4R/R10-style touch log), and
deviations from this plan with rationale. Verdicts once recorded are
annotated, never rewritten. The Phase 4 exit declaration is appended
only after chief arbitration on the Batch 6 evidence table — this
plan's author does not pre-write it.

### Batch 0 status — in progress (opened 31 December 2026)

**Chief arbitrations recorded at Batch 0 entry (31 December 2026):**
F-1 accepted (FR-26 full keychain OUT of Phase 4; re-entry only via
Flag + chief arbitration at Batch 5 entry); F-2 accepted (Helm
community-by-default; official only on recorded enterprise demand);
F-5 accepted (scaling bound + 1M fixture definition pre-registered
numerically in Batch 1 before any scored dispatch); F-6 accepted
(Batch 5 defines honest `nyx studio --profile` semantics from existing
plumbing; no implied multi-instance supervision); F-7 accepted
(cluster schedule-firing analogue designed in Batch 1 with double-fire
proof obligations; no assumption in Batch 0/2); F-8 accepted (R4
touch-decision owed at Batch 5 audit-export entry; R8 only if
triggered). F-3 (PDF placement) remains the architecture track's call
and is not decided in Batch 0. P4R-2 choice is FIXED by chief:
implement the five-drained-samples mean (collect five drained samples
in the drain poll, judge mean over drained only); the rewording
branch is taken only if five drained samples genuinely cannot be
collected, in which case Batch 0 stops and reports evidence.

#### Appendix — chief arbitration at Batch 0 entry (31 December 2026)

The arbitrations above are recorded in the Batch 0 status entry, the
canonical pointer for this batch; this appendix exists so the
decisions survive any later re-scoping of the status text. F-3 is
expressly deferred to the architecture track
([`architecture.md`](architecture.md), still running at Batch 0 entry;
Batch 0 proceeding is permitted by the Batch 0 entry gate — a
mid-batch landing that dictates a conflicting placement for P4R-1 is
recorded under §Flags and that item stops for chief re-disposition
rather than silently choosing).
Chief code-reading correction noted for P4R-1: `snapshots.principal_id`
(schema v7) already exists and `snapshot_visible_to` already honours
direct attribution; P4R-1 is therefore investigated as sync-scrape
snapshots lacking both a pages-row URL linkage and principal
attribution at write time (to be verified precisely in Batch 0).

#### Batch 0 completion record (1 January 2027)

Batch 0 lands as commits `6997be6` (plan + chief arbitration
appendix), `63329dc` (P4R-1), `4850b01` (P4R-2), `4635a4f`
(P4R-3 items 1/3/4/8), `4ec87b0` (P4R-3.9 pins, pre-fix),
`de3a246` (P4R-3 items 2/5/6), `453d2dd` (P4R-3.9 fix +
CI-harvested `Cargo.lock`), `1677668` (import fix + README
semantics) and this docs commit — 9 pushes total, each `-s`
with explicit pathspecs. Architecture track note:
`architecture.md` landed at `8d39c4c` during Batch 0 (F-3
decided there: PDF placement = content-type dispatch into new
leaf crate `nyx-pdf`; Batch 3 records it at entry). No
placement conflict with any Batch 0 item was found; two
detail divergences from `architecture.md` §1.2 are recorded as
Flag F-9 above for chief disposition at the Batch 1 gate.

**P4R-1 (answer/recall sync-scrape visibility) — FIXED,
`63329dc`.** Diagnosis (verified in code): sync scrape persisted
via unattributed `put_snapshot` (`crates/nyx-jobs/src/scrape.rs`)
— blob + snapshot row only, no `principal_id`, and the URL was
persisted nowhere (no pages row exists for a sync scrape), so
scoped visibility and by-URL resolution could never match for a
non-owner caller on either backend. Fix shape: schema **v11 on
both backends** — new `snapshot_origins(snapshot_id,
principal_id, url, created_at)` table (one row per
principal/snapshot/URL; content-addressed sharing stays honest
under dedup). `execute_scrape` records the creating principal +
requested URL at write time via new
`StateStore::put_snapshot_with_origin` (SQLite + PG + `AnyStore`;
REST/MCP handlers thread `creator_principal_id` through
`ScrapeExecutionOptions`; CLI no-store path unchanged). Both
scoped queries (`list_recent_snapshots_scoped`,
`snapshot_visible_to`) gain an origins clause beside the existing
pages/dataset/`principal_id` clauses; a new scoped URL resolver
(`snapshot_url_scoped`) prefers the caller's own origin URL,
then pages rows, and never returns another principal's origin
URL. Foreign principals keep indistinguishable not-found by URL
and by id and empty recall; owner/unscoped semantics unchanged;
no dataset-path widening. Fresh-schema asserts: contract suite
requires versions 1..=11 on SQLite and max=11 on PG plus the
`snapshot_origins` table; upgrade assert `v10 -> v11` in
`v4_platform.rs` (SQLite; PG leg covered by fresh-apply in
store-contract). Tests: `sync_scrape_visible_to_creator_by_url_and_id_foreign_not_found`
(real loopback sync scrape → creator answer by URL + by id +
recall hit; foreign not-found both paths with zero provider
spend; owner regression) and
`sync_scrape_without_creator_stays_owner_only`, plus store
contract `snapshot_origins_scoped_visibility_and_url` (runs on
SQLite in `rust.yml`, PG+S3 in `store-contract.yml`).

**P4R-2 (soak drained-sample alignment) — FIXED, `4850b01`.**
Chief-fixed choice implemented (five drained samples, no
rewording branch): the drain poll now retains five
**consecutive** drained samples (descendant count ≤ baseline+2,
5 s cadence, 60 s deadline) before segment end; descendant-RSS
growth is judged on the **mean over drained samples only**
against baseline + 512 MiB. The verdict artefact records
`drained_samples`, `descendant_rss_drained_mean_mib` and
`descendant_rss_n`; workload rows are never `drained`. A drain
that times out before five records the honest smaller `n`
(and, at zero drained with a baseline, an unverifiable-RSS
reason). Descendant-count budget unchanged (return to baseline
+2 — matches the PHASE3 pre-registration; no residual
discrepancy there). Unit pins:
`descendant_rss_judged_on_drained_mean_only`,
`descendant_rss_timeout_records_fewer_drained_and_growth_unverifiable`.
Labelled NON-EVIDENCE plumbing smoke: Session Soak run
`52889274653` (smoke=true, 6×60 s segments; final segment
artefact verdict `descendant_rss_n=5`,
`descendant_rss_drained_mean_mib=20.5`,
growth +0.02 MiB; segment verdict fail reasons are only the
smoke-scale workload minima, as designed). **The scored
Phase 3 campaign 52652834231 is untouched, not re-run; its
verdict stands exactly as arbitrated.**

**P4R-3 sweep (items 1–6, 8 test-only; item 9 authorised fix).**
No stop-rule Flags were raised: every pin proved test-shaped
gaps, not product defects (item 6 landed in its constructible
form, noted below).

- Item 1 — `llm_http_cross_host_redirect_denied_on_wire`
  (`4635a4f`): loopback stub A (127.0.0.1) 302s to host
  127.0.0.2; typed `Transport` denial; zero requests reach the
  target stub on the wire.
- Item 2 — REST
  `answer_rest_egress_denied_zero_provider_calls_and_audit_row`
  and MCP `answer_mcp_egress_denied_zero_provider_calls_and_audit_row`
  (`de3a246`): egress-denied `answer` returns typed
  `authz_scope_missing`, provider counter 0, deny audit row
  attributed to the agent principal, on both transports.
- Item 3 — `refusal_floor_exactly_one_third_answers`
  (`4635a4f`): exactly 1/3 matched query tokens answers
  (provider called); just-below (1/4) refuses with
  `REFUSAL_TEXT` and zero further calls.
- Item 4 — `llm_settle_upward_exact_counters_and_ledger`
  (`4635a4f`): reserve 100 → settle reported 170 leaves exact
  counters (1 call / 170 tokens), exact ledger row, and exact
  cap headroom consumption; green on SQLite (`rust.yml`) and
  PG (`store-contract.yml` runs 53079307278 @`453d2dd`,
  53080656446 @`1677668`).
- Item 5 — `ticket_issue_failing_audit_sink_fails_closed_no_ticket`
  (`de3a246`): armed failing sink on the issue path ⇒ typed
  `AuditUnavailable`, no ticket-issue audit row lands, nothing
  usable is minted; healthy-sink issue then works.
- Item 6 — `ws_second_principal_ticket_cannot_take_holder_while_first_holds`
  (`de3a246`): real listener; A holds a socket on A's session,
  B presents B's own valid ticket against A's session ⇒ generic
  4401 (no session detail), A's holder stream continues, B's
  ticket unburned by the binding mismatch. Constructibility
  note: a second principal cannot be *minted* a ticket for
  another principal's session (issue is ownership-gated), so
  cross-principal holder contention at the socket is refused at
  consume/bind; same-principal re-start stays idempotent by
  design (service-layer behaviour, unchanged).
- Item 7 — Studio pixel-change: **Batch 5**, untouched here.
- Item 8 — `mixed_template_learner_halves_confidence_and_picks_most_common`
  (`4635a4f`): mixed table/dl templates ⇒ most-common candidate
  wins at exactly halved confidence (0.95 × 0.5 = 0.475 asserted
  against the validated single-template confidence).
- Item 9 — FIX (`453d2dd`; pins `4ec87b0` committed pre-fix).
  Semantics pinned by test first: sequence fake provider —
  call 1 completes (invalid reply, reported usage 50), repair
  call errors ⇒ call-1 usage settled exactly (counters 1 call /
  50 tokens, one `llm-extract` ledger row, repair contributes
  none, no double-count) and the settled call exhausts a
  1-call cap; unreported variant keeps the reservation floor
  with an unreported ledger row. Fix in
  `crates/nyx-jobs/src/llm_extract.rs`: on provider error with a
  completed call 1 (`done.usage` present, preserved by
  `nyx-extract`), settle/record call-1 usage; only call-1
  failure (`usage: None`) releases. Extract-layer pin:
  `llm_rung_repair_provider_error_preserves_call1_usage`.
  Transparency note: the pre-fix pin commit's first CI run
  failed at compile (unused test binding; lockfile), so the
  semantic red was confirmed by code trace + the pin design,
  not by a separately observed red test run; the fix landed
  with the corrected compile and is green.
  **Annotation (QA-D1, Batch 1 entry, 2 January 2027 — appended,
  history above not rewritten):** the parenthetical causes are
  corrected per the QA delta review — pin commit `4ec87b0` failed
  at compile with **E0308** mismatched types at
  `crates/nyx-llm/tests/http_contract.rs:174` (tuple-pattern over
  `TcpStream`, from `4635a4f`), and fix commit `453d2dd`'s own run
  failed with **E0599** (`list_audit` without `AuthStore` in
  scope, `batch7_rest.rs:349`); green arrived at `1677668`. The
  "no observed semantic red" substance and the Batch 0 outcome
  are unaffected.

**Item 4 — single-node re-baseline comparator (Batch 2
denominator).** Dispatched `bench-exit.yml` with
`only=throughput` and the workflow's exit defaults exactly as
shipped: 600 s measured window × 3 reps (median-of-3), 30 s
warmup, 8 workers, 20 hosts, 100,000-page corpus, exit-mode
blocking gate (≥40 pps). Run **53079261257** @ product SHA
`453d2dd` (the following commit `1677668` changes only a test
import + README; binaries identical). Result — **median
159.62 pps** (reps 160.45 / 159.62 / 158.38; 0 failed pages;
corpus exhausted in every rep inside the requested window —
honest measured windows 551.5 / 553.5 / 557.4 s over ~88.3k
completed pages each). Phase split (3-rep totals, ms): store
7,464,162 (tx 7,353,294; claim 4,972,031; blob 17,433) vs fetch
293,184 vs extract 10 — store ≈96% of fetch+store+blob, carried
measured (compare the carried Phase 1 figure 192.82 pps @
`42da35a`, P4R-5; runner is a shared 4-vCPU GitHub-hosted cell,
fixture-bound caveats in the artefact methodology). Artefact:
`nyxbench-throughput-exit-53079261257`. This median + split is
THE single-node comparator Batch 2 scales against.

**Verification at Batch 0 head (product SHA `1677668` +
docs):** Rust run 53079792549 success (lint incl. clippy +
dep-direction, msrv 1.94, gen clean, ubuntu test job);
store-contract run 53080656446 success (PG + SeaweedFS legs);
`just gen` clean (no API diff; lockfile regenerated by the CI
gen job and committed at `453d2dd`). Pins intact
(rmcp `=3.13.0`, chromiumoxide `=0.9.1`, object_store
`=0.14.2`); MSRV 1.94.

**Residuals (exact):** (1) Flag F-9 disposition owed by chief
at the Batch 1 gate (principal_id stamp + final_url matching +
naming alignment vs `architecture.md` §1.2). (2) Security delta
review for P4R-1 + P4R-3.9 and QA delta for the sweep pins are
chief-briefed next; Batch 1 entry waits on the security delta —
not self-certified here. (3) Item 6 same-principal concurrent
sockets: idempotent by design (unchanged); no test asserts
same-principal single-socket exclusivity. (4) P4R-1 PG upgrade
path (v10→v11 on Postgres) is covered by fresh-apply asserts in
store-contract, not by a dedicated PG upgrade fixture.
(5) Bench comparator rests on median-of-3 at `453d2dd` on a
shared runner with corpus exhaustion inside the window —
recorded with those caveats, not as a laboratory constant.

### Batch 1 status — in progress (entered 2 January 2027)

**Batch 0 gate status (recorded at Batch 1 entry):** both Batch 0
delta reviews PASS — security **FINAL: YES**
(`reviews/security-batch0-delta.md`) and QA **PASS WITH
RESIDUALS** (`reviews/qa-batch0-delta.md`), committed in Step 0
(`3ce0f21`). QA-D2 (reversed `snapshot_url_scoped` doc comment)
fixed comment-only (`cad2d63`); QA-D1 annotation appended to the
Batch 0 completion record above (E0308 `http_contract.rs:174` for
`4ec87b0`; E0599 `list_audit` import for `453d2dd`, green at
`1677668`) — history annotated, not rewritten. F-9 disposition
recorded under Flag F-9 above (adopt shipped `snapshot_origins`;
§1.2 amended this batch). **Batch 1 entered.**

**Deliverable landed:** [`cluster-design.md`](cluster-design.md)
(ADR-grade gate artefact, no cluster implementation code) +
`architecture.md` §1.2 F-9 amendment and lease-fact corrections
(C1 schema v12 numbering, C2 PG batch already one-tx, C4 scheduler
owner/token/monitors, C7 TTL default — corrections register in
`cluster-design.md` §0.2).

**Decisions log (normative for Batch 2; rationale in the design
doc):**

- Topology: one coordinator (`serve --mode cluster`, sole
  scheduler, internal pool OFF by default) + N workers
  (`worker --mode worker`); PG control plane; **no worker RPC
  v1**; second coordinator tolerated (lease denies tick);
  `run_crawl` intact, only `process_claim` extracted.
- Claim: lease-column CAS in job-row-locked tx,
  `FOR UPDATE SKIP LOCKED`; single-statement preferred,
  LIMIT-1-loop-in-one-tx fallback — choice by the §11 probe
  criteria (Batch 2 entry check, thresholds pre-fixed).
- Leases: TTL 180 s / heartbeat 45 s; NEW `renew_job_lease` +
  `renew_frontier_batch` (none exists today: job TTL 300 s,
  serve-path frontier TTL 300 s, driver default 30 s); fencing
  +1 per (re)claim, never on renewal; DB-clock maths on new PG
  paths.
- Scheduler (F-7): coordinator-only via singleton id = 1, TTL
  60 s; Batch 2 must add per-process unique owner + lease-gated
  monitors (absent today); double-fire proof obligations stated
  (§4 of design doc), Batch 2 implements the tests.
- Identity: `PrincipalKind::Worker` + `cluster:work` ratified;
  `audit:export` ratified for Batch 5; recheck at claim +
  heartbeat; revocation ≤ batch boundary.
- F-9 `final_url`: sync origins record requested + final (v12,
  creator-scoped match); frontier completions write no origins
  rows. PG/SQLite parity is a Batch 2 contract obligation.
- Render-in-crawl: refused `configuration_required` in cluster
  mode, never silently downgraded (new invariant I12).

**Pre-registered scaling numbers (F-5; fixed before any scored
run):** 1M-page fixture, ≥200 hosts, 2–4 KiB pages, politeness
0 in fixture; committed-exactly-once + order-independent dataset
SHA vs 1-worker baseline; kill-9 leg; extra fetches ≤1% no-kill;
linear-ish = `pps/worker(W=3) ≥ 0.75 × pps/worker(W=1)` median-of-3
on the 100k subset; phase splits recorded (P4R-5); CI =
store-contract-shaped PG + pinned SeaweedFS, dispatch + weekly,
segmented if the 360-min cap binds. Full text:
`cluster-design.md` §10.

**Entry/exit state:** Batch 1 exit = design + sign-offs recorded.
Sign-offs (security + architecture records) are chief-briefed
**after** this design doc lands and are not self-certified here;
no Batch 2 commit lands before both are committed. Batch 1 is
therefore entered and its design landed, with the gate verdict
outstanding by construction. No exit language is claimed.

**Batch 1 gate amendments (2 January 2027 — appended, history
above not rewritten):** both sign-off records committed in Step 0
(`213ffda`): architecture **FINAL NO — convertible to YES on
amendments A1–A6** (obligations O1–O9 at its §12) and security
**FINAL YES, conditional on D1–D3** (seven Batch-2 obligations at
its §10). Gate state now: **architecture NO→YES-convertible
pending chief verification of the A1–A6 text** (conversion is the
chief's — not self-certified here, no exit language); **security
YES recorded**, with D1–D3 now recorded in the design. Amendments
applied to `cluster-design.md` as dated gate amendments (log at
its §15; original text annotated, not silently rewritten), with
matching dated corrections in `architecture.md` (§2.1/§2.2 A1,
§2.4.1/§2.4.3 O1/O4, §2.5 D2/D3, §2.8 A2/A3/D1, §2.9 A4, §2.10 A5,
§2.11/§6.3 A6, Appendix B I5/I8/I9/I13):

- **A1 (scheduler, design §4):** false tick-replay-refund proof (c)
  withdrawn (deterministic id = replayed id, refund dead — new
  register row C9; the security review §3 repeats the refund
  claim and is corrected by this amendment, code verified);
  Batch-2 fixes normative: per-fire token revalidation, CAS
  `next_due`, created/replayed flag with exact refund-or-dedupe,
  LeaseLost discrimination. Unique-owner mandate kept.
- **A2 (I8):** per-job honesty chosen (cap per-(job, host);
  interval host-global) — stated at §2.4/§7/I8 with predicate +
  index matching the scope (`idx_frontier_host_inflight
  (job_id, host, state, lease_until)`); reason recorded.
- **A3 (I9):** overshoot bound corrected to task-stream units
  everywhere: processes × `cfg.workers` × batch_max = 768 at
  W=3 defaults (was 192), harness pins both numbers.
- **A4 (poison/I13):** reclaim counts as an attempt in the claim
  tx (both backends); bound 3 → terminal `failed` + `lease_expired`
  pages row; new invariant I13 (design §2.8/§12).
- **A5 (scaling §10):** politeness-0 external-validity bound
  stated; cross-container segmentation specified (graceful
  boundary, `pg.dump` + SeaweedFS-dir + `manifest.json` carry,
  same-`job_id` resume, cumulative recomputation from restored DB).
- **A6 (migrations §9):** atomicity corrected vs today's
  per-statement autocommit init (Batch 2: one tx per version;
  backfill resumable-not-atomic); downgrade guard coherent —
  always refuse DB-max > binary-max, tolerated list withdrawn,
  cross-bump rollback = backup-pair restore + matching binary.
- **D1 (host caps):** max interval 3,600 s, max stored
  `crawl_delay_floor_secs` 3,600 s, horizon clamp
  `next_start_at ≤ db_now + 86,400 s` (schema CHECKs + reserve
  SQL, justified at design §7).
- **D2 (credentials/`llm:`):** inventory + asymmetry table
  (coordinator ⊃ worker); **`llm:` decision: coordinator-only**
  (sync REST/MCP as today; frontier `llm:` refused at submit in
  cluster mode; no split budget attribution).
- **D3 (audit matrix):** heartbeat/renewal excluded (~1,920
  rows/day/worker otherwise); claim/batch-release/supervisor-
  takeover/fence-denied/revocation/scheduler-lease-loss included
  under the worker principal id (design §5.3).

**Batch 2 entry checklist (updated):** A-obligations (A1
revalidation/CAS/created-flag + tick-refund exactness test; A2
cross-job host-cap test; A3 overshoot assert at 768; A4/I13
reclaim-termination test both backends; A5 validity wording +
segmentation carry in the harness; A6 per-version-tx/backfill-
resume + downgrade-refusal tests) **plus D1–D3** (cap tests;
inventory/composition denials incl. worker `llm:`/vault absence;
audit-matrix emission/exclusion tests) **plus architecture O1–O9**
(design §13, one line each) **plus security §10 obligations
S-O1–S-O7** (design §13). No Batch 2 commit lands until the chief
verifies the A1–A6 conversion. Docs-only batch; Rust CI to be
confirmed green at the amended head and recorded by the chief.

### Batch 2 status — entered 2 January 2027 (implementation in progress)

**Batch 1 gate conversion (chief rulings, recorded at Batch 2 entry):**
architecture sign-off **CONVERTED TO YES** on chief verification of
the A1–A6 text (A1 code-verified by the chief: discarded token
`lib.rs:1115`, dead refund `id != job_id` `:1215` vs deterministic
id `:1124` + `pg.rs:833` existing-row return, unconditional
`next_due` `pg.rs:1245`); security **YES stands** with D1–D3 now in
the design (`cluster-design.md` §§2.1/5.1–5.3/7). Batch 2 entry gate
= design amendments present (`3b69196`) — satisfied. Implementation
must satisfy **every** §13/O/S-O obligation before any cluster claim
can succeed; `--mode cluster` must not be claimable until
obligations 1–6 land (sequence: obligations first, claim path last).

**Binding obligation list (cluster-design.md §13; security §10
S-O1–S-O7; architecture §12 O1–O9):**

1. (S-O1/A1/I5) Per-process unique scheduler owner in cluster mode,
   per-fire token revalidation, CAS `next_due` advance both
   backends, created/replayed flag with exact refund-or-dedupe on
   tick replay, LeaseLost discrimination, lease-gated monitors +
   cleanup. Landed before `--mode cluster` is claimable.
2. (S-O2/I3/I7/A4/I13) `complete_page` job-state check inside the
   completion tx both backends; fence-denied completions
   counted+audited; reclaim increments attempts inside the claim tx
   at expired-`fetching` grant, `attempts ≥ 3` terminalises to
   `failed` + `lease_expired` pages row, both backends.
3. (S-O3) `PrincipalKind::Worker` + `kind_from_str "worker"` arm;
   `cluster:work` scope end-to-end + §10 matrix row; worker
   creation validation (admin-only, no base scopes); recheck
   (kind=Worker + scope + not-revoked) at claim, heartbeat/renewal,
   supervisor takeover.
4. (S-O4/O1) `renew_job_lease` + `renew_frontier_batch` behind the
   Item-3 recheck; owner+token+expiry predicates; DB-clock maths
   on new PG paths; `batch_id` restart-uniqueness (per-process
   ULID).
5. (S-O5/F-9/A6/O8) Schema v12 `final_url` (sync origins record
   requested+final; frontier writes no origin rows); creator-scoped
   requested-OR-final resolution; unscoped fallback must not extend
   to `final_url`; cross-principal redirect contract test both
   backends; one-tx-per-version migrations; v10→v11 and v11→v12
   seeded upgrade fixtures both backends; SQLite fresh [1..=12];
   downgrade guard always-refuse `M > K`.
6. (S-O6/O7) Startup refusals (SQLite, local-FS blobs in cluster);
   PG-unavailable fail-closed; `nyx store migrate` advisory-locked;
   doctor honest cluster state (human warns on zero workers,
   `--health` does not fail on it).
7. (S-O7/§11/O2/O6) §11 claim-path probe **first** (bench-only,
   pre-registered thresholds) before the claim shape is committed;
   interim S3-orphan GC duty stated in the runbook until Batch 5.

Plus: frontier + claim path (v12 host/priority/batch_id/heartbeat,
`host_reservations` D1 caps, adaptive batch 4–64 EWMA α=0.2,
`effective_limits` shared helper O3, supervisor extraction O5,
`llm:` frontier refused in cluster D2, render-`always` refused
I12); compose reference deployment; 3-worker harness + bounded
proof run (scored exit run is Batch 6). A2 per-(job, host) cap and
A3 overshoot bound (768 at W=3 defaults) as amended.

**Push discipline:** commits `-s` per logical item, explicit
pathspecs, push per item; root-cause before re-pushing; if any item
exceeds ~6 pushes without convergence, stop and report to the chief.

### Batch 3 status — not started

### Batch 4 status — not started

### Batch 5 status — not started

### Batch 6 status — not started
