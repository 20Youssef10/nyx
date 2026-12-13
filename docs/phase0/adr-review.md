# Nyx — Phase 0 ADR review (ADR-0001 to ADR-0010)

- **Date:** 13 December 2026
- **Scope:** all ten ADRs in `research-docs/04-adrs/` cross-checked against the specs they cite: `03-specs/architecture.md`, `03-specs/api-spec.md`, `03-specs/product-spec.md` §8 (scope ledger), `05-engineering/repo-structure.md`, `05-engineering/security-and-compliance.md`, and `06-delivery/roadmap.md` Phase 0. Supporting checks against `data-model.md`, `extraction-spec.md`, `browser-sessions-spec.md` and `testing-and-benchmarks.md` §6 are cited where an ADR depends on them. The `docs/planning/` mirror is identical to `research-docs/` until the suite migrates at this gate.
- **Owner rule applied:** no ADR is marked **Accepted** until Spike S2 (interface projection `nyx-iface` → REST/MCP/CLI/SDK) is green on CI. A verdict of *Accept* below therefore means “decision text is sound; stamp Accepted at the gate once the listed S2/CI evidence exists”, not “stamp today”.
- **Method note:** this review edits no ADR or spec and runs no build or test (none permitted on this machine). Amendment texts are suggestions for the gate edits. All ADRs currently read `Status: Proposed (planning phase)` (e.g. `0001-rust-engine-core.md:3`); `roadmap.md:24` requires them “reviewed and marked **Accepted** or superseded” at Phase 0 exit.

## Executive summary

| ADR | Verdict | One-line reason |
|---|---|---|
| 0001 Rust engine core | **Amend-then-accept** (minor) | Core choice locked and sound; four qualifiers stale (determinism scope, “CDP-direct”, WASM timing, S5 thresholds). |
| 0002 Apache-2.0 | **Accept** * | Decision text correct; acceptance waits on the Phase 0 trademark + registry-name evidence, including the recorded PyPI `nyx` collision. |
| 0003 Local-first single binary | **Amend-then-accept** | Parity claim overbroad (Studio is six hand-built ops in v1; some CLI ops have no MCP twin) plus a duplicated sentence. |
| 0004 Browser-runtime trait / CDP reference | **Amend-then-accept** | Trait direction correct; broken sentence, and `profiles`/`pdf` listed as trait capabilities before Spike S3 / v2. |
| 0005 SQLite-first storage | **Amend-then-accept** (major paragraph) | §1 still teaches the superseded file-lock / server-authoritative model that `data-model.md` §6 and Spike S1 explicitly abolish. |
| 0006 Deterministic-first extraction | **Accept** * | Ladder, provenance and learning-as-meta-operation match `extraction-spec.md` §3 exactly. |
| 0007 MCP co-equal surface | **Amend-then-accept** (major paragraph) | “Generated from `nyx-iface`” is superseded by the hybrid projection in `architecture.md` §6; S2 exists to prove the hybrid. |
| 0008 Stealth sidecar (`nyx-erebus`) | **Amend-then-accept** (minor) | Sidecar mechanics now correct; one stale word (“compliant-by-default”) contradicts the security spec’s normative wording. |
| 0009 WASM plugins | **Amend-then-accept** | v1-is-only-the-slot split is buried in point 3; registry and Go-template wording overstate Phase 5 GA. |
| 0010 Monorepo | **Amend-then-accept** | “Erebus as optional crate” contradicts the workspace-excluded sidecar decision; “generated CLI/Studio” repeats the 0007 overstatement. |

\* *Accept* still requires the owner’s S2-green-on-CI condition (or, for 0002, the name evidence) before the status flips.

No ADR is a **Supersede candidate as a whole**: every core decision remains a locked owner decision. Two decision *paragraphs* are, however, superseded in substance and must be replaced rather than annotated — ADR-0005 §1 (locking model) and ADR-0007 §1 (full generation). Amending them is the supersession, recorded in place.

### Cross-cutting findings (read before the per-ADR detail)

1. **Generation vs hybrid projection — affects ADR-0001, ADR-0007, ADR-0010.** `architecture.md:247` is explicit: “generating *all* surfaces from one definition was assessed and rejected for SSE/binary/CLI behaviours (Spike S2 validates this design…)”. The adopted mechanism (`architecture.md:249-257`, `roadmap.md:16`) is: one utoipa-rendered OpenAPI source in `nyx-server` with schemars-equivalence contract tests; hand-written axum/rmcp/clap adapters with snapshot/contract tests; SDK models generated from the committed OpenAPI by a generator pinned in S2, plus hand-written SSE/binary layers; Studio hand-built in v1. Any ADR sentence saying CLI code or Studio forms are “generated” is stale.
2. **Storage/execution model — affects ADR-0003, ADR-0005.** `data-model.md:228-230`: no process file-lock, per-process serialised writer, bounded `SQLITE_BUSY` retry then retryable `storage_busy`, only `nyx serve` fires schedules (scheduler lease), any personality claims jobs atomically via lease/fencing columns present in *all* backends. Validated by Spike S1 at Phase 1 entry (`roadmap.md:35`), not by S2.
3. **“Polite by default”, never “compliant” — affects ADR-0008.** `security-and-compliance.md:88-89`: “The claim is **‘polite by default’, never ‘compliant’**: respecting robots.txt neither grants permission nor cures contract, copyright or privacy exposure.”
4. **Erebus is a workspace-excluded sidecar, never a crate feature — affects ADR-0008, ADR-0010.** `architecture.md:90`, `repo-structure.md:42-43,99`: separate native artefact, separate release, no Cargo feature pulls it into `nyx`.
5. **Determinism is the pure pipeline only — affects ADR-0001, ADR-0006.** `product-spec.md:267` (NFR-8), `api-spec.md:365-367`, `extraction-spec.md:164-168`: same snapshot + options (incl. `recipe_id`/`recipe_hash`, plugin hashes) + pipeline version + *deterministic* strategy. Heuristic learning is a separate meta-operation; LLM strategies are excluded; render determinism is given snapshot bytes, not given URL. ADR-0006 already states this correctly; ADR-0001 states it too broadly.
6. **S2 is not the only spike — affects ADR-0004 (S3), ADR-0005 (S1), ADR-0001 (S5).** Phase 0 acceptance freezes direction and contracts; S1 (storage ownership), S3 (CDP capability inventory + profile mechanism) and S5 (memory profile / NFR-5 target) remain Phase 1 entry gates (`roadmap.md:35,54`). The checklist below keeps these visibly separate so “Accepted” is never misread as “spike-proven”.
7. **Crate naming collision in `repo-structure.md:36-37`** — `nyx-plugin-runtime` appears twice (once for “plugin trait/WIT types only (v1 slot)”, once for the wasmtime host). `architecture.md:85-86` distinguishes `nyx-plugin-runtime` *(v2 GA)* from `nyx-plugin-api` (types only, internal in v1). Flagged under ADR-0009/0010; the fix belongs in `repo-structure.md` at the gate.

---

## ADR-0001 — Rust for the engine and the entire control plane

**Verdict: Amend-then-accept (minor qualifiers).** The decision itself — entire engine/control plane in Rust, Python/TypeScript only as SDKs over REST/MCP (`0001:28-33`) — matches the locked owner decision, `architecture.md:306-308` (“Not polyglot-core”) and `product-spec.md` FR-39. Nothing to relitigate; four consequences sentences need dating/qualifying.

**Contradictions / stale claims**

- **Determinism overstated.** `0001:53-54`: “Determinism: byte-identical output artifacts are natural in a controlled Rust pipeline (NFR-8)”. NFR-8 guarantees byte-identity only for the pure pipeline under a deterministic strategy (`product-spec.md:267`, `extraction-spec.md:167-168`). As written the ADR implies pipeline-wide determinism including LLM/heuristic-learning paths, which ADR-0006 itself excludes (`0006:45-47`).
- **“CDP-direct” shorthand superseded by the trait decision.** `0001:63`: “mitigated by ADR-0004 (CDP-direct) rather than binding to a wrapper library”. ADR-0004’s decision is the engine-agnostic `BrowserRuntime` trait with Chromium/CDP as *reference adapter* (`0004:30`; `architecture.md:78`). “CDP-direct” also sits awkwardly beside `0001:64`’s own chromiumoxide pin note.
- **WASM mitigation implies v1 availability.** `0001:40-42`: mitigation (b) cites “WASM plugins (ADR-0009) letting the community extend in any language”. In v1 there is no external WASM runtime — only the internal `plugin:<id>` slot (`product-spec.md:244` FR-43a; `roadmap.md:84`: “v1.0 exit does not depend on wasmtime”). The mitigation is a v2 story and should say so.
- **Two-path thresholds presented as settled.** `0001:37-38` cites the two-path rule (`extraction-spec.md` §2.5) without its caveat: “thresholds finalised by Spike S5” (`extraction-spec.md:91`). Minor, but the ADR is the document future readers will quote for the numbers.
- **“One true single binary” needs its designed exceptions.** `0001:49-50` is true of the default `nyx` artefact; the managed/system browser and the erebus sidecar are external by design (ADR-0003/0004/0008). Worth one subordinate clause so the claim survives contact with ADR-0008.

**S2 / CI dependence.** Acceptance depends on S2 evidence that the Rust-only control plane projects as designed: `nyx-iface` carrying serde/schemars only (a tokio/utoipa leak into `nyx-iface` would falsify the “mechanical surface code” claim at `0001:42-43`), hand-written adapters compiling against the same types on CI, and the dependency-direction lint green (`roadmap.md:14`). No S1/S3 evidence is needed for this ADR beyond noting S5 owns the §2.5 thresholds.

**Suggested amendments (exact text)**

1. At `0001:53-54`, replace with:
   > Determinism: byte-identical output artefacts are natural in a controlled Rust pure pipeline (NFR-8: same snapshot + options incl. recipe/plugin hashes + pipeline version + deterministic strategy; LLM and heuristic-learning paths are labelled and excluded), which is the backbone of benchmark credibility.
2. At `0001:41-42`, replace mitigation (b) with:
   > (b) WASM plugins (ADR-0009, v2/Phase 5 following the v1 internal `plugin:<id>` slot) letting the community extend in any language,
3. At `0001:63`, replace “(CDP-direct)” with “(engine-agnostic `BrowserRuntime` trait, ADR-0004, with Chromium/CDP as the v1 reference adapter)”.
4. Append to the §2.5 sentence (`0001:37-38`): “(path thresholds finalised by Spike S5, Phase 1)”.
5. At `0001:49`, insert “default” before “single binary” and append: “(the browser runtime and the optional erebus sidecar are external by design — ADR-0003/0004/0008)”.

## ADR-0002 — Apache-2.0 license, zero monetisation, no dual-licensing

**Verdict: Accept** (gated on Phase 0 name evidence, see below). Decision text matches the locked owner decision and `product-spec.md:11,19-21` (Apache-2.0; no SaaS, paid tiers, marketplace commissions, telemetry). DCO-instead-of-CLA (`0002:37-38`) matches `roadmap.md:17-18`. No contradiction found with `architecture.md`, `api-spec.md`, §8 ledger or `security-and-compliance.md`.

**Contradictions / stale claims**

- None in the decision. One evidence gap: `0002:39-40` makes the trademark search a Phase 0 exit criterion with a rename fallback if the `nyx` PyPI/npm/Docker names are unavailable. That condition is now known to bite in at least one registry (PyPI `nyx` already exists; recorded in the monorepo `AGENTS.md` publication-name warning, 13 Dec 2026). The ADR text itself anticipated this correctly — what is missing is the dated search record and the owner’s naming decision, which are gate *evidence*, not ADR amendments. Reviewers should not mistake “search done” for “name settled”: the ADR’s own fallback triggers on unavailability, and the monorepo warning requires the public distribution name settled before first publication (the private repo keeping `nyx` is fine).

**S2 / CI dependence.** None technically — correctly so. Acceptance depends on non-S2 Phase 0 evidence: dated trademark search record + PyPI/npm/Docker name-availability check + recorded owner decision (keep-for-private-repo / choose public distribution name). `roadmap.md:24-25` lists the trademark check as a Phase 0 exit item; this ADR is the one whose acceptance that item actually gates.

**Suggested amendment (one clarifying sentence, optional but recommended)**

- At `0002:40`, after “while a rename is still cosmetic, not architectural”, add:
  > The private development repository may keep the name `nyx`; the public distribution names (PyPI, npm, Docker) must be settled and recorded here before first public publication.

## ADR-0003 — Local-first, single-binary distribution

**Verdict: Amend-then-accept.** The distribution decision is locked and internally coherent with `architecture.md` §4 (`architecture.md:171-195`), `api-spec.md` §5–6, and §8 (v1.0 = full local engine + surfaces, `product-spec.md:295-297`). Two textual defects must go before acceptance.

**Contradictions / stale claims**

- **Duplicated sentence.** `0003:42-43`: “…is reachable from the CLI and MCP locally. ‘Local is not a demo tier’ is the ‘Local is not a demo tier’ is the anti-Firecrawl-Local stance.” Pure editorial duplication; fix at the gate.
- **Parity claim broader than the specs.** `0003:28-29` (“the full feature set is available in every mode”) and `0003:41-42` (“any capability reachable from the API (every op in `api-spec.md` §2, incl. schedules/datasets/monitors/principals/webhooks) is reachable from the CLI and MCP locally”) overstate two facts: (a) Studio in v1 is hand-built forms for the six core operations, schema-generated forms being v2 (`architecture.md:256-257`) — Studio parity is contract-tested against schemas, not total; (b) the CLI inventory deliberately includes operator-only commands with no MCP twin (`nyx doctor`, `nyx store gc|purge`, `nyx bench run`, `api-spec.md:274,283-284` vs the MCP tool table `api-spec.md:204-222`). The hard contract that *is* true — engine ops invocable from every surface (`product-spec.md:208-209` FR-28) — should be the sentence.
- Everything else checks out: never-mandatory browser download with managed/system/remote paths (`0003:44-46` = `security-and-compliance.md:38-39`); WAL + per-process serialised writes + atomic claims (`0003:47-48` = `data-model.md:228-229`); the per-cell support rule (`0003:49-51` = NFR-10 `product-spec.md:269`); checksummed-until-Phase-4 signing (`0003:51` = `product-spec.md:268`).

**S2 / CI dependence.** High for the parity sentence: S2 must demonstrate the same op invocable via REST, MCP tool, CLI and SDK against one definition (§8’s “identical results… (the co-equal surfaces contract)” is the Phase 2 form, `roadmap.md:73-74`; Phase 0 needs the two-op mechanical proof, `roadmap.md:24`). Platform-cell support claims are *not* Phase 0 evidence — Phase 0 requires only “green CI from empty-implementation stubs” (`roadmap.md:23`); browser-launch cell proof belongs to Phase 1 exit (`roadmap.md:52-53`).

**Suggested amendments (exact text)**

1. At `0003:41-43`, replace rule 1 with:
   > 1. **Feature parity across engine personalities** is a hard contract: every engine operation in `api-spec.md` §2 (incl. schedules/datasets/monitors/principals/webhooks) is invocable from the CLI, REST, MCP and SDKs against the same `nyx-iface` definition; Studio ships hand-built forms for the six core operations in v1, contract-tested against the op schemas (`architecture.md` §6). Operator-only CLI commands (`doctor`, `store`, `bench`) have no MCP twin by design. “Local is not a demo tier” is the anti-Firecrawl-Local stance.
2. At `0003:28-29`, replace “the full feature set is available in every mode” with “every engine capability is available in every engine personality (`serve`/`mcp`/direct CLI); Studio is the scoped exception in rule 1 below”.

## ADR-0004 — Engine-agnostic browser runtimes; Chromium/CDP reference adapter

**Verdict: Amend-then-accept.** The trait decision is the locked owner decision and matches `architecture.md:78,303-305`, `product-spec.md:187` (FR-21) and `security-and-compliance.md:25` (T12). The text needs repair and two capability claims need probed/v2 qualifiers.

**Contradictions / stale claims**

- **Broken sentence.** `0004:30-31` ends “…plug in behind the same trait without touching the engine above. An unsupported capability… fails honestly (`configuration_required`), never silently. Within the Chromium reference adapter:” then a stray fragment “driver over WebSocket):” on the next line. This is a leftover from an earlier draft of the paragraph (the same content recurs cleanly at `0004:46-48`). Delete the fragment and the dangling lead-in.
- **`profiles` and `pdf` listed as trait capabilities without qualification.** `0004:30` enumerates the trait as “navigate / act / extract / screenshot / intercept / HAR / screencast / PDF / profiles”. PDF parsing is v2 (FR-8, `product-spec.md:152`, §8 `product-spec.md:299`); the profile persistence mechanism is undecided pending Spike S3 and today only cookie+localStorage restore is claimed (`browser-sessions-spec.md:138-139`). §5 of the ADR (`0004:48`) correctly requires probed per-capability honesty via the S3 contract inventory — the §Decision enumeration should carry the same qualifier so the trait list is not quoted as a v1 promise. Screencast likewise: live view is CDP screencast with per-frame ack over ticketed WebSocket (`browser-sessions-spec.md:125-127`); no BiDi screencast may be assumed for future adapters (the ADR’s capability-probing sentence covers this once the enumeration is qualified).
- **Trusted-input sentence needs its no-stealth qualifier.** `0004:40-41` (“Trusted input events via CDP `Input.dispatch*` (not synthetic JS events) — better fidelity…”) is accurate, but `browser-sessions-spec.md:51` adds the normative rider: CDP input remains detectable and evasion lives only in the erebus sidecar. One clause prevents misquotation.
- Correct as written: three launch modes, never-mandatory download, Nyx-signed manifest (`0004:33` = `security-and-compliance.md:38`); owner allow-list + authenticated `wss://` off-loopback + `session:cdp` + no credentialed profiles over external endpoints without attestation (`0004:34-36` = `security-and-compliance.md:25,130`); context recycling (`0004:37-39` = `browser-sessions-spec.md:36-37`); HTTP-first economics (`0004:42-45` = `extraction-spec.md:179`); Playwright `connectOverCDP` as documented lower-fidelity v2 subset, explicitly not a wire-protocol clone (`0004:70-71` = FR-9 `product-spec.md:153-154`).

**S2 / CI dependence.** Low for S2 itself (session op types and the `engine` field must project cleanly; unknown engines fail `configuration_required`, `browser-sessions-spec.md:20-21`). The load-bearing gate for this ADR is **Spike S3 at Phase 1 entry** (`roadmap.md:35`; inventory incl. contexts/profiles, interception, HAR, screencast ack flow, PDF, downloads, dialogs, multi-frame, `0004:48`). Phase 0 acceptance therefore freezes the trait *shape* and the honesty rule, and must say so — it does not evidence adapter completeness. Note also NFR-10’s supported-cell rule (`product-spec.md:269`): per-version adapter tests in CI (`0004:72-73`) are Phase 1+ evidence.

**Suggested amendments (exact text)**

1. Delete the fragment at `0004:31` (“driver over WebSocket):”) and the dangling “Within the Chromium reference adapter:” lead-in at `0004:30-31`.
2. At `0004:30`, replace “(navigate / act / extract / screenshot / intercept / HAR / screencast / PDF / profiles — each adapter declares its capabilities, and **no CDP, BiDi or Playwright types leak above the trait**)” with:
   > (navigate / act / extract / screenshot / intercept / HAR / screencast, plus PDF (v2) and profiles (mechanism pending Spike S3; only cookie+localStorage restore is claimed until then) — each adapter declares **probed** capabilities per engine version, unsupported capabilities fail honestly with `configuration_required` rather than being assumed, and **no CDP, BiDi or Playwright types leak above the trait**)
3. At `0004:40-41`, append: “(CDP input remains detectable; this is a fidelity choice, not a stealth claim — evasion lives only in the erebus sidecar, ADR-0008)”.

## ADR-0005 — SQLite-first storage; Postgres/S3 as scale-out backends

**Verdict: Amend-then-accept — major paragraph replacement required.** The headline decision (SQLite default, one trait, Postgres+S3 scale-out, content-addressed blobs, no Redis requirement) matches `architecture.md:49,82,261-272`, `data-model.md` §6 and §8 (cluster = v2, FR-14). But Decision point 1 still teaches the abolished locking model, contradicting the ADR’s own consequences section.

**Contradictions / stale claims**

- **Decision §1 vs the spec and vs itself.** `0005:28-29`: “Locking and concurrency rules per `data-model.md` §6 (advisory file lock, busy_timeout, server-authoritative writes in serve mode).” `data-model.md:228-229` says the opposite on both named points: “(**no process file-lock** — the DB engine arbitrates)… When `nyx serve` runs it is the preferred executor and the only scheduler (scheduler lease); embedded personalities claim queued jobs atomically while alive.” ADR-0005’s own Negative section already carries the correct model (`0005:58-59`: WAL multi-process, per-process serialised writer, atomic claims, bounded `SQLITE_BUSY` retry then `storage_busy`, “validated by Spike S1”). An implementer reading §1 first will build the wrong thing; this is exactly the trap the planning `AGENTS.md` warns against (“There is **no** file-lock single-writer model… do not reintroduce either”). Unusually, the fix is to promote the ADR’s own later text into §1.
- **Consistent elsewhere:** lease/fencing columns in all backends, SQLite guarded updates vs PG `SELECT … FOR UPDATE SKIP LOCKED` (`0005:32` = `data-model.md:144,230`); backends land Phase 2, cluster workers Phase 4 (`0005:32` = `roadmap.md:62,103-104`); sha256 blobs regardless of backend (`0005:33-35` = `data-model.md:198-208`); automatic versioned migrations with backup/rollback (`0005:40-41` = `api-spec.md:359`).

**S2 / CI dependence.** Minimal for S2 (job/lease fields must exist in `nyx-iface` types and project). The binding evidence gate is **Spike S1 at Phase 1 entry** (`roadmap.md:35`; exit: zero double-fired schedules, zero duplicate dataset items, bounded `SQLITE_BUSY` under `serve`+stdio+CLI on one DB with `kill -9` mid-crawl). Phase 0 acceptance must therefore be recorded as accepting the *direction and the S1-gated execution-model text*, not as evidence the model works. `testing-and-benchmarks.md` §6 gate 1 (unit/integration/golden/adversarial green) applies from Phase 1; Phase 0 needs only the stub-green CI of `roadmap.md:23`.

**Suggested amendment (exact replacement text)**

- Replace `0005:28-29` (“Locking and concurrency rules per `data-model.md` §6 (advisory file lock, busy_timeout, server-authoritative writes in serve mode).”) with:
  > Concurrency rules per `data-model.md` §6 (**no process file-lock** — SQLite WAL arbitrates): each process serialises its own writes, retries `SQLITE_BUSY` with backoff before failing retryable (`storage_busy`), any personality claims queued jobs atomically while alive (lease/fencing columns in **all** backends), and only `nyx serve` fires schedules (scheduler lease). This execution model is Spike-S1-gated (Phase 1 entry) and is not asserted as proven by this ADR’s acceptance.

## ADR-0006 — LLM-free extraction default; LLM as pluggable BYO strategy

**Verdict: Accept.** This is the cleanest ADR in the set. Ladder order (`0006:35-38`) matches `extraction-spec.md:113-137` and FR-15 (`product-spec.md:171-173`) step for step, including `jsonld` before `semantic` and `plugin:<id>` last. Provenance + `strategy_chain` + “missing stays missing” (`0006:39-41`) matches `extraction-spec.md:106-109,146-147` and FR-16. Provider set (OpenAI-compatible + Anthropic Messages + Ollama, `0006:42-44`) matches FR-15/`extraction-spec.md:134-135`. The learning-as-separate-meta-operation sentence (`0006:45-47`) correctly implements the determinism split (`extraction-spec.md:130`; `roadmap.md:85`).

**Contradictions / stale claims**

- None material. One nuance worth a gate note (not a blocker): `0006:45-47` presents exportable/importable recipes without distinguishing the v1 mechanism from the v2 programme — FR-20 (recipe *sharing*, reproducibility tests) is C/v2 (`product-spec.md:182-183`, §8 `product-spec.md:299`), while recipe export/import as a ladder artefact exists in v1 (`extraction-spec.md:114,130`). The ONNX exception (`0006:82`) matches `extraction-spec.md:159`. If the owner prefers, a half-sentence at `0006:45` — “(export/import mechanism v1; sharing programme FR-20 v2)” — closes it without changing the decision; recorded here as optional polish, not a condition of acceptance.

**S2 / CI dependence.** Acceptance depends on S2 proving the strategy surface projects identically: the `strategy` enum incl. `llm:<provider>`/`plugin:<id>` (`api-spec.md:94`), provenance/confidence/`validation` fields, and the unconfigured-`plugin:<id>` → `configuration_required` behaviour (`extraction-spec.md:137`) appearing byte-identically in REST, MCP tool schema, CLI flags and SDK models on CI. Golden determinism on a toy artefact is separately a Phase 0 exit item (`roadmap.md:23-24`; `testing-and-benchmarks.md` §6 gate 2 full form applies at Phase 3/v1.0, interim Phase 1).

## ADR-0007 — MCP as a co-equal, first-class surface

**Verdict: Amend-then-accept — major paragraph replacement required.** The *decision* (MCP co-equal, agent-native ergonomics, uniform principals, rmcp pinned 3.x, MCP 2026-07-28 stateless) is locked and correct: transport/version text (`0007:26,40-41`) matches `api-spec.md:200,360-361`; principal rules (`0007:36-38`) match `api-spec.md:16,199,236` and `security-and-compliance.md` §10; always-advertised optional ops (`0007:34-35`) match `api-spec.md:47-49`. What is superseded is the mechanism sentence and the parity sentence.

**Contradictions / stale claims**

- **“Generated” vs the adopted hybrid.** `0007:23-24`: “**MCP is generated from the same `nyx-iface` operation definitions as REST, CLI, and the SDKs — mechanically co-equal, not a wrapper**”, reinforced at `0007:26-28` (“REST routes, MCP tool schemas, CLI subcommands, and SDK methods are projections of the same definitions”). `architecture.md:247` rejects generating all surfaces; `roadmap.md:16` specifies the actual S2 design (one utoipa OpenAPI source + schemars-equivalence tests; *hand-written* axum/rmcp/clap adapters; pinned SDK generator). CLI subcommands are hand-written with contract tests (`architecture.md:253`); SDK SSE/binary/batch layers are hand-written atop generated models (`architecture.md:254-255`). As written, ADR-0007 would be falsified by a successful S2.
- **“No surface has capabilities another lacks” (`0007:28-29`) is false as stated.** Studio v1 covers six core ops (`architecture.md:256-257`); CLI-only operator commands exist (`api-spec.md:274,283-284`). The true, testable claim is engine-op parity across CLI/REST/MCP/SDK with scoped Studio — see ADR-0003 amendment.
- **Streaming sentence needs the no-resumability rider.** `0007:31-32` and `0007:66-67` (“bounded by the SSE machinery already required for jobs”) omit that Nyx must not rely on MCP SSE resumability/`Last-Event-ID`: jobs persist server-side (durable `job_events`, `data-model.md:183-184,231-232`), clients re-attach by `job_id`, subscriptions only where negotiated otherwise `job_get` polling (`api-spec.md:229-230`; AGENTS trap: stateless, no resumable-SSE assumptions). Progress notifications themselves are fine.
- Minor: “versioned like the REST contract (api-spec §9)” (`0007:62-63`) is correct — §9 covers both (`api-spec.md:356-361`). No change.

**S2 / CI dependence — this ADR *is* the S2 gate.** `roadmap.md:12,16,24`: S2 proves the five-surface mechanism on two representative ops; exit = “a one-file op change propagates mechanically to all five surfaces, incl. one SSE op and one binary artefact” with `just gen` clean and committed artefacts. Concrete evidence to require at the gate: (1) utoipa-rendered OpenAPI committed + CI schemars↔OpenAPI equivalence per op; (2) rmcp `#[tool]` handlers with tool-schema snapshot tests against schemars output; (3) hand-written clap commands with flag/output contract tests; (4) SDK typed models from the pinned generator + hand-written SSE/binary layers; (5) `server/discover` + per-request `_meta` negotiation demonstrated (no `initialize`/session-header assumption), incl. always-advertised `answer`/`search` returning `configuration_required`. rmcp pin exactness (3.x, deliberate upgrades behind contract tests, `0007:40,63`) should be visible in the lockfile/CI diff gate.

**Suggested amendment (exact replacement text)**

- Replace `0007:23-29` (decision lead + point 1) with:
  > **MCP is a mechanically co-equal projection of the same `nyx-iface` operation definitions as REST, CLI and the SDKs — not a wrapper.** The projection mechanism is deliberately hybrid (`architecture.md` §6, validated by Spike S2): one utoipa-rendered OpenAPI source in `nyx-server` with schemars-equivalence contract tests; hand-written axum/rmcp/clap adapters whose schemas/flags are snapshot- and contract-tested against `nyx-iface`; SDK typed models generated from the committed OpenAPI by the S2-pinned generator plus hand-written SSE/binary layers; Studio hand-built for the six core operations in v1. Engine operations are invocable identically from every surface (a job submitted via MCP is inspectable from Studio, controllable from CLI, scriptable from SDKs); operator-only CLI commands have no MCP twin by design. Target transport is **MCP 2026-07-28** (stateless: `server/discover` negotiation + per-request `_meta`; no `initialize` handshake, session header or resumable-SSE/`Last-Event-ID` assumption — jobs persist server-side and clients re-attach by `job_id`) with 2025-11-25 compatibility.
- At `0007:66-67`, replace “bounded by the SSE machinery already required for jobs” with “bounded by the durable `job_events` log (`data-model.md` §6) with re-attach by `job_id`; no MCP SSE resumability is assumed”.

## ADR-0008 — Stealth as optional off-by-default sidecar (`nyx-erebus`)

**Verdict: Amend-then-accept (minor).** The mechanics text is now the correct, current model and matches `architecture.md:90-94`, `repo-structure.md:42-43,99`, `security-and-compliance.md:91-94` and §8 (FR-44 v2, `product-spec.md:299-300`): local sidecar protocol only, interceptor traits owned by `nyx-fetch`/`nyx-render`, workspace-excluded separately-built artefact with no Cargo feature pulling it into `nyx` (`storage/0008:37-38,47-48`), `stealth: true` audit stamps (`0008:49-51`), disclaimer as risk communication not liability transfer with Phase 5 counsel gate (`0008:66-68` = `security-and-compliance.md:92-93`), CAPTCHA adapters in the v0 cut behind that gate (`0008:75-76` = `roadmap.md:120-121`). The *hiQ* correction (`0008:20-21`: preliminary-injunction posture, ended in consent judgment) is right and must not be “simplified” back.

**Contradictions / stale claims**

- **“Compliant-by-default” (`0008:32`).** “The core engine is compliant-by-default (robots.txt honored, no fingerprint spoofing, no CAPTCHA solving).” Directly against the normative wording: “**‘polite by default’, never ‘compliant’**” (`security-and-compliance.md:88-89`) and the AGENTS trap. This is the load-bearing word in the ADR’s legal posture; fix before acceptance.
- **Missing grant scope.** Enabling is described as install + `allow_stealth = true` + disclaimer (`0008:45-47`) but omits the normative scope pair `stealth:enable` + `allow_stealth` (`security-and-compliance.md:135`). One clause aligns the ADR with §10’s matrix (the document implementers will code against).
- The rejected-alternative row “Stealth as compile-time feature flag in the same crate” (`0008:90`) is now even more decisively rejected than written (no feature exists at all, `0008:48`) — harmless, no change needed.

**S2 / CI dependence.** Minimal: S2 needs only to show the `nyx-plugin-api` sidecar types compile/project without linking erebus, and CI evidence that the default `nyx` artefact contains no erebus code (the `repo-structure.md:99` rule). The substantive gate is the **Phase 5 counsel review** (`roadmap.md:120-121`; `security-and-compliance.md:93`), explicitly *not* Phase 0 — acceptance of ADR-0008 in Phase 0 accepts the boundary, not any capability list.

**Suggested amendments (exact text)**

1. At `0008:32-33`, replace “The core engine is compliant-by-default (robots.txt honored, no fingerprint spoofing, no CAPTCHA solving).” with:
   > The core engine is **polite by default** (robots.txt honored, identifiable User-Agent, rate limits — never marketed as “compliant”: respecting robots.txt neither grants permission nor cures contract, copyright or privacy exposure; `security-and-compliance.md` §7), with no fingerprint spoofing and no CAPTCHA solving in core.
2. At `0008:45-46`, replace “install of the plugin + `allow_stealth = true` config acknowledgment” with “install of the plugin + the `stealth:enable` grant scope + `allow_stealth = true` config acknowledgment (`security-and-compliance.md` §10)”.

## ADR-0009 — WASM Component Model plugin runtime

**Verdict: Amend-then-accept.** Capability model, incompatible-combination refusal (`secrets.<alias>` + `fetch`, and `secrets.<alias>` + session-action hooks, `0009:42` = `security-and-compliance.md:61-62`), signed-indexed/unsigned-local-dev rule (`0009:35` = `security-and-compliance.md:66`) and resource honesty (`0009:52-54`) are all correct. The defects are timing presentation and two overstatements.

**Contradictions / stale claims**

- **Decision lead reads as a v1 runtime commitment.** `0009:32-33`: “**The plugin runtime is WASM components (wasmtime host in `nyx-plugin-runtime`)…” — the v1/v2 split only appears at point 3 (`0009:43-46`: “v1 ships only the internal `plugin:<id>` trait slot… GA types (v2/Phase 5)”). The ledger is unambiguous: FR-43a v1 slot / FR-43b v2 Phase 5 (`product-spec.md:244-247`, §8 `product-spec.md:295,299`); “v1.0 exit does not depend on wasmtime” (`roadmap.md:84`); wasmtime absent from the v1 binary (NFR-4, `product-spec.md:263`). A reader of the first paragraph alone will mis-scope Phase 1–3. This is also the ADR-0001 mitigation issue from the other side.
- **Registry sentence contradicts its own parenthetical.** `0009:50-51`: “Community plugin directory = git repos + hashes; no central registry required (the project **will operate** such an index from Phase 5 — …read-only, hash-/signature-pinned, with a publisher-key registry…)”. The locked decision is the operated index (`roadmap.md:119`; AUP in `security-and-compliance.md:95`). “No central registry required” is the stale half.
- **Go template overstated in the mitigation.** `0009:78-79`: “templates in four languages”. The ADR itself is precise elsewhere — Go only via TinyGo/`componentize-go`, upstream Go emits core modules not components (`0009:27`), Go template experimental until capability tests pass (`0009:74`) — as is FR-43b (`product-spec.md:247`). Align the mitigation sentence.
- **Crate naming.** `nyx-plugin-runtime` (wasmtime host, v2) vs `nyx-plugin-api` (types, v1) per `architecture.md:85-86`. `repo-structure.md:36-37` lists `nyx-plugin-runtime` twice; ADR-0010 inherits the confusion (below). The ADR should name both crates explicitly in point 3.

**S2 / CI dependence.** Phase 0 acceptance depends on S2 proving the *v1* half: `plugin:<id>` strategy enum + `nyx-plugin-api` types project through all surfaces, an unconfigured `plugin:<id>` returns `configuration_required` (`extraction-spec.md:137`), and the default binary links no wasmtime (observable in CI artefact/link checks; NFR-4). WASM GA evidence (capability/deny + signing suites, pinned single WASI snapshot, template matrix) is Phase 5 exit material (`roadmap.md:118-119,126`), and the `wasmtime v51 by Nov 2026` pin note (`0009:74`) must be re-verified then, as the ADR already requires.

**Suggested amendments (exact text)**

1. At `0009:32-33`, replace the decision lead with:
   > **The v2 (Phase 5) plugin runtime is WASM components (wasmtime host in `nyx-plugin-runtime`, GA per FR-43b); v1 ships only the internal `plugin:<id>` trait slot and host-interface types in `nyx-plugin-api` (FR-43a) — no external code runtime and no wasmtime in the v1 binary.** Exposing capability-scoped host interfaces:
2. At `0009:50-51`, replace “Community plugin directory = git repos + hashes; no central registry required (the project **will operate** such an index from Phase 5 — owner decision, 13 Dec 2026: read-only, hash-/signature-pinned, with a publisher-key registry (rotation/revocation) and a published AUP/abuse process. Operating it is an owned operations commitment, not a maybe.)” with:
   > Distribution is via the project-operated plugin index from Phase 5 (owner decision, 13 Dec 2026: read-only, hash-/signature-pinned, with a publisher-key registry (rotation/revocation) and a published AUP/abuse process; operating it is an owned operations commitment, not a maybe). Until then, discovery is local (`~/.nyx/plugins/` + lockfile pinning, point 1).
3. At `0009:78-79`, replace “mitigated by templates in four languages” with “mitigated by templates in Rust/Python/TypeScript (Go experimental until it passes the same capability tests)”.

## ADR-0010 — One monorepo

**Verdict: Amend-then-accept.** Monorepo + lockstep-tag + atomic-cross-surface-PR rationale (`0010:32-46`) matches `repo-structure.md`, FR-39 (`product-spec.md:233-234` — same-tag by default, release-branch SDK patches permitted, echoed at `0010:64-66`) and `roadmap.md:12-19`. Two sentences contradict decisions taken in ADR-0007/0008 as amended above.

**Contradictions / stale claims**

- **Erebus as workspace crate.** `0010:24-25`: “Rust workspace (engine crates, server, CLI, MCP, plugin runtime, erebus as optional crate)”. Against ADR-0008’s final text (`0008:47-48`: “separately-built native **sidecar artefact** (workspace-excluded crate, separate release, own README)… there is **no** Cargo feature that pulls it into the `nyx` binary”), `architecture.md:90` and `repo-structure.md:42-43,99` (“**not** a default workspace member… **never** a Cargo feature”). “Optional crate” in a monorepo ADR will be implemented as a feature flag; needs the exclusion stated.
- **“Generated REST/MCP/CLI code” + Studio forms (`0010:36-38`).** Same superseded generation claim as ADR-0007: CLI adapters are hand-written with contract tests and Studio forms hand-built in v1 (`architecture.md:247-257`). The anti-drift argument survives the hybrid mechanism (one PR, diff-gated artefacts) — the wording should claim that, not generation.
- Minor: “devcontainer + nix flake” (`0010:44-45`) — the nix flake exists in the tree (`repo-structure.md:70`); no `.devcontainer` entry appears in `repo-structure.md:8-83`. Either add the tree entry at the gate or soften to “nix flake (devcontainer optional)”. Non-blocking.
- Correct as written: path-filtered CI (`0010:39-41,62-63` = `repo-structure.md:112-121`); `just`-based targets with path-filtered Actions over Bazel (`0010:77` = `repo-structure.md:12`).

**S2 / CI dependence — joint with ADR-0007.** This ADR’s acceptance is S2 evidence in repository form: `just gen` clean from a clean checkout with committed OpenAPI/MCP/SDK artefacts (`roadmap.md:24`; `repo-structure.md:97`), green CI from stubs (`roadmap.md:23`), dependency-direction lint (“surfaces → `nyx-iface` → platform → engine → store”, two documented exceptions, `repo-structure.md:87-89`), and per-path CI triggers demonstrated. If S2 fails, `roadmap.md:16` requires Phase 0 to be re-planned — ADR-0010 cannot be Accepted ahead of that outcome either.

**Suggested amendments (exact text)**

1. At `0010:24-26`, replace “Rust workspace (engine crates, server, CLI, MCP, plugin runtime, erebus as optional crate)” with:
   > Rust workspace (engine crates, server, CLI, MCP, `nyx-plugin-api` types in v1 / `nyx-plugin-runtime` wasmtime host in v2), with `nyx-erebus` as a **workspace-excluded** crate built as a separate native sidecar artefact, never a Cargo feature of `nyx` (ADR-0008)
2. At `0010:36-38`, replace “the generated REST/MCP/CLI code, both SDKs’ typed models, and Studio forms” with:
   > the projection artefacts (committed OpenAPI/MCP schemas, hand-written adapter updates with their contract/snapshot tests, both SDKs’ generated typed models, and Studio forms — hand-built in v1, contract-tested against the op schemas)
3. At `0010:44-45`, replace “devcontainer + nix flake make the full build one-command” with “the nix flake (and devcontainer, where provided) makes the full build one-command” — or add the `.devcontainer` tree entry to `repo-structure.md` at the same gate.

---

## Phase 0 exit-gate acceptance checklist (one page)

*Stamp each ADR **Accepted** only when its row is fully checked. Global rule: **no stamp before S2 is green on CI.** Amendments are applied as gate edits (reviewer does not edit); the `docs/planning/` mirror and the suite migration to `docs/planning/` are recorded at the same gate.*

**A. Text amendments applied (no ADR stamped with stale text outstanding)**

- [ ] ADR-0001: NFR-8 pure-pipeline qualifier; WASM mitigation marked v2; “CDP-direct” → trait wording; S5 thresholds caveat; “default single binary” qualifier.
- [ ] ADR-0003: duplicated “Local is not a demo tier” sentence removed; parity rule rewritten (engine-op parity + scoped Studio + operator-only CLI exceptions).
- [ ] ADR-0004: stray fragment at line 31 deleted; trait enumeration qualified (PDF v2, profiles pending S3, probed capabilities); CDP-input detectable rider added.
- [ ] ADR-0005: Decision §1 replaced (no file-lock; S1-gated execution model) — paragraph treated as superseded by `data-model.md` §6.
- [ ] ADR-0007: Decision replaced with hybrid-projection text (architecture §6); parity sentence scoped; no-resumable-SSE rider added — paragraph treated as superseded by architecture §6 / S2 design.
- [ ] ADR-0008: “compliant-by-default” → “polite by default” (normative wording); `stealth:enable` scope added to enabling steps.
- [ ] ADR-0009: decision lead carries v1-slot/v2-runtime split up front; operated-index sentence replaces “no central registry required”; Go template marked experimental; `nyx-plugin-api` vs `nyx-plugin-runtime` named.
- [ ] ADR-0010: erebus = workspace-excluded sidecar (no feature); “generated CLI/Studio” → hybrid projection artefacts; devcontainer claim reconciled with tree.
- [ ] `repo-structure.md:36-37` duplicate `nyx-plugin-runtime` entry corrected to `nyx-plugin-api` (v1 types) + `nyx-plugin-runtime` (v2 host).

**B. Spike S2 evidence on CI (gates ADR-0001, 0003, 0006, 0007, 0009, 0010; supports 0004, 0005, 0008)**

- [ ] Two representative ops (incl. one SSE op and one binary artefact) defined once in `nyx-iface` (serde/schemars only — no tokio/`utoipa` leak into `nyx-iface`).
- [ ] One-file op change propagates mechanically: committed utoipa OpenAPI + schemars-equivalence contract tests green; rmcp tool schemas snapshot-tested; hand-written clap contract tests green; SDK models regenerated by the pinned generator.
- [ ] `just gen` leaves no diff from a clean checkout; generated artefacts committed; diff-gate enforced in CI.
- [ ] MCP 2026-07-28 negotiation demonstrated (`server/discover` + per-request `_meta`; no `initialize`/session/resumable-SSE assumption); rmcp pinned 3.x in lockfile.
- [ ] Optional ops (`answer`, `search`) advertised in discovery and returning `configuration_required` (REST 503) when unconfigured — never hidden.
- [ ] `plugin:<id>` projects through all surfaces; unconfigured slot returns `configuration_required`; default `nyx` artefact links no wasmtime and no erebus code (CI artefact checks).
- [ ] Green CI from empty-implementation stubs; dependency-direction lint (`scripts/…`) passing with only the two documented exceptions; golden harness proves byte-determinism on a toy artefact.

**C. Non-S2 Phase 0 evidence (gates ADR-0002; recorded so “Accepted” is not misread)**

- [ ] Dated trademark search record filed (`roadmap.md:24-25`).
- [ ] PyPI/npm/Docker name-availability check recorded, incl. the known PyPI `nyx` collision; owner decision on public distribution name recorded in ADR-0002 (private repo name `nyx` unaffected).
- [ ] Apache-2.0 `LICENSE`+`NOTICE` and DCO checks live in the repo; `SECURITY.md`/`CONTRIBUTING.md` present (`roadmap.md:17-18`).

**D. Explicitly *not* proven by this gate (Phase 1 entry spikes — acceptance wording must not claim them)**

- [ ] ADR-0005 acceptance note records Spike S1 (scheduler lease / atomic claims / `kill -9` soak) as a Phase 1 entry gate (`roadmap.md:35`).
- [ ] ADR-0004 acceptance note records Spike S3 (CDP capability inventory + profile mechanism; only cookie+localStorage restore claimed until exit) as a Phase 1 entry gate.
- [ ] ADR-0001/0006 acceptance notes record Spike S5 (DOM-vs-streaming thresholds / NFR-5 numeric target) as Phase 1 work (`extraction-spec.md:91`).
- [ ] ADR-0008 acceptance note records the Phase 5 counsel-review gate for erebus capabilities incl. CAPTCHA adapters (`roadmap.md:120-121`) — Phase 0 accepts the boundary only.
- [ ] Platform “supported” cells remain unclaimed at Phase 0 (Phase 1 CI cell proof, `roadmap.md:52-53`; NFR-10 rule).

**E. Gate mechanics**

- [ ] Each ADR status flipped `Proposed` → `Accepted` with gate date + S2 CI run link appended; superseded paragraphs (0005 §1, 0007 §1) noted as replaced at acceptance.
- [ ] Identical stamps applied to the `docs/planning/` mirror (or suite migrated to `docs/planning/` at this gate per monorepo `AGENTS.md`, after which `docs/planning/` is the editing copy).
- [ ] If S2 fails: Phase 0 re-planned per `roadmap.md:16` — no ADR stamped, five surfaces not built on an unproven generator.

*End of review.*
