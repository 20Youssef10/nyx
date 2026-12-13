# Nyx — Strategy Challenge & Opportunity Brief

> **Status:** Proposal document (13 Dec 2026; product, strategist and external-technology audits integrated), written after the cross-document audit
> (`AUDIT` fixes applied to all 26 files). This is **not** an approved spec: nothing here
> changes a requirement until its proposal is adopted into `03-specs/product-spec.md`/ADRs
> through the Phase 0 acceptance gate. Owner mandates remain fixed throughout: Apache-2.0,
> no monetisation, local-first/self-hosted, monorepo. Platform rule (owner, 13 Dec 2026):
> Linux/macOS/Windows/WSL2/Docker × x86_64/ARM are *claimed* only where CI proves them.
>
> Method: attack each load-bearing assumption in the suite; keep only proposals that reuse
> machinery already specified, have a named user/job, a feasibility path, and a kill criterion.

---

## 1. Assumptions challenged (verdicts)

| # | Assumption in the suite | Challenge | Verdict |
|---|---|---|---|
| A1 | Rust core everywhere is the right build | Slower extraction iteration than Python/TS; the moat is *output quality*, which is language-agnostic craft. Counter-evidence: Spider proved Rust throughput; single-binary distribution is impossible cleanly otherwise (ADR-0001). | **Keep**, but de-risk: extraction experimentation must not wait for Rust rewrites — the `plugin:` slot (later WASM) is the iteration valve. |
| A2 | MCP-first is the wedge | MCP is now table stakes and moving fast (2025-11-25 → 2026-07-28 stateless redesign in 8 months). Being “first” decays; being *correct on the moving spec* (discover, elicitation, subscriptions) is the durable edge. | **Keep, sharpen** — see P1. |
| A3 | Deterministic-first extraction beats LLM-first | LLM costs fall yearly; by v2 local small models may make LLM extraction near-free. Deterministic still wins on auditability/provenance — the *trust* argument survives even if the cost argument erodes. | **Keep**, with a local-model strategy explicitly in the ladder's future (ONNX-class, BYO endpoint already covers it). |
| A4 | One binary, five personalities, shared SQLite | Operationally the most complex choice in the suite; S1 spike may prove the embedded-personality model painful. | **Keep conditionally** — S1 is a genuine kill-gate: if serve+stdio+CLI contention fails, fall back to serve-always (thin CLI/MCP clients). |
| A5 | Must surpass *every* incumbent on *every* axis | Winning the conjunction (engine+platform+sessions+dashboard+free) is the least credible claim in the suite and spreads a no-revenue team thin. Absence of a combined product does not prove demand for the combined product; most users satisfice with one incumbent. | **Modify (strengthened):** kill the conjunction/superset claim. Winning is redefined narrowly: beat pinned Crawl4AI OSS on an externally held-out corpus for specified repeatable classes (docs, product, article, event, listing), with lower setup friction and no account. F1 ≥ 0.95 is claimed only for those classes, evaluated held-out — never as a universal arbitrary-web claim. |
| A6 | No-code Studio is a v1 persona priority | Oona is real but intolerant of half-working dashboards; a broken Studio damages trust more than no Studio. | **Modify:** Studio v1 = runs/datasets/schedules/monitors only (already scoped); no new Studio surface without a usability-test gate. |
| A7 | Benchmarks vs competitors are the marketing engine | Each comparison is a maintenance/legal liability (re-verified Dec 2026: vendor tests are asymmetric, licences constrain republication). | **Modify:** NyxBench's durable asset is the *golden corpus + replay harness* (P3), competitors are a dated annex, refreshed quarterly at most. |
| A8 | Stealth belongs in a plugin; core stays polite | Users may simply use nodriver tools directly and Nyx gets blamed for blocks anyway (R1). The differentiated core asset is not evasion but **politeness intelligence**: adaptive rates, Retry-After respect, honest block taxonomy. | **Keep split** (owner decision incl. CAPTCHA adapters in erebus v0), but invest core effort in politeness intelligence, not detection trivia. |
| A9 | Search is someone else's problem (provider adapters) | SERP APIs are metered/keys — philosophically off-brand. Free public corpora exist (P6). | **Modify:** add Common Crawl URL-index as a zero-key discovery/backfill source; SERP adapters remain optional. |
| A10 | Local-first means single-user | Teams will share datasets informally. Content-addressed blobs dedupe transfers for free, but continuous peer sync drags in merge/tombstone/erasure-propagation governance. | **Modify narrowly:** one-way **signed dataset bundles** (P8) + pull-based `?since=` from an operator-owned `serve`; reject continuous CRDT/peer sync. |

## 2. Proposals (ranked by value ÷ effort)

### P0 — Offline reprocessing: time-travel re-extraction over your own corpus *(adopt now; cheapest high-value surface in the suite — product-audit find)*

**Problem.** The suite mandates a pure pipeline over content-addressed snapshots — then gives
the user no operation that exploits it. Changing a schema/recipe today means recrawling
(politeness limits, vanished pages, wasted budget); datasets export rows, they cannot be
reprocessed.

**Proposal.** One job kind: `nyx dataset reprocess <name> --recipe r@v2 [--pipeline vN]
[--diff-vs previous]` — re-runs extraction/markdown over the dataset's existing snapshots
(`snapshot_sha` refs already in `dataset_items`), diffs artefacts against the prior run via
the monitors' structured-diff machinery, and reports tombstoned snapshots honestly as
unavailable. Artefact dedupe (snapshot+options+recipe+pipeline) makes re-runs idempotent.

**Cost/value.** Cost 1/5 (one job kind over mandated machinery; Phase 2 alongside
datasets/monitors). Value 5/5: schema iteration stops costing a recrawl; P1 agents experiment
offline at zero tokens. Differentiation 5/5 — cloud incumbents hold no portable
content-addressed corpus to reprocess; this converts the snapshot store from cache into
asset, i.e. the local-first moat made tangible. **Kill criterion:** none structural; watch
artefact storage growth via pins/GC and report reprocess coverage (% snapshots still present).

### P1 — Use MCP elicitation as Nyx's confirmation gate *(adopt into spec now; cheap, closes a known residual risk)*

**Problem.** The audit left R17's mitigation as “host-agent confirmation policy is the host's
responsibility” — i.e. Nyx's strongest anti-prompt-injection control lives in someone else's
software. MCP 2026-07-28 standardises the missing mechanism: **elicitation** (form mode for
in-band structured confirmation; URL mode mandatory by spec for anything secret).

**Proposal.** For consequential actions (credential fills, `allow_private_hosts`, robots
override, `evaluate`, dataset export, stealth enable), the MCP server issues a form-mode
elicitation summarising actor/scope/target with approve/deny; credential *entry* never uses
form mode and is not collected over MCP at all in v1 — it happens only in the local
Studio/vault UI (spec-compliant: form mode must not request secrets; URL-mode elicitation
is deferred until a client-support check in Spike S2 justifies it). Mechanics per verified
2026-07-28: elicitation rides MRTR (`InputRequiredResult` + `requestState`, handlers must be
idempotent/resumable — it is a re-issued request, not a callback), schemas are flat by design, and **Sampling/Roots/MCP-Logging are deprecated — Nyx will not build on them**. Long
crawls may additionally return Tasks-extension handles; MCP Apps viewers are progressive
enhancement only, never a core-workflow dependency. Where the client declares no elicitation capability, Nyx fails
closed for privileged scopes (owner CLI/Studio confirmation remains for local use).

**Cost/value.** Small: capability check in `_meta`, one request type in `nyx-mcp`, rmcp
support to verify in Spike S2. Value: converts R17 residual risk into a protocol-enforced
control, and is a visible differentiator no wrapper-MCP incumbent has. **Kill criterion:**
if rmcp elicitation support or major clients' support proves absent at Spike S2, fall back
to Studio-side confirmation only and say so.

### P2 — Consent-aware politeness signals beyond robots.txt *(adopt as tracked requirements; cheap now, valuable as standards settle)*

**Problem.** robots.txt is a 1994 convention; regulators (EDPB draft 2026, CNIL) now treat
published objection signals as part of legitimate-interests balancing, and machine-readable
AI/crawl preferences are standardising (W3C TDM Reservation Protocol; IETF AI-preferences
work). A crawler whose politeness story is only robots.txt will look dated by v2.

**Proposal (verified shape, Dec 2026).** Parse and store the signals that actually exist:
(1) IETF AIPREF `Content-Usage` — a `Content-Usage:` line in robots.txt (path-scoped) and a
`Content-Usage` response header (Structured Fields; vocabulary `train-ai`/`ai-use`/`search`),
parsed tolerantly (ignore unknown tokens; drafts are pre-consensus and will drift);
(2) W3C TDMRep — `tdm-reservation`/`tdm-policy` signals (header, HTML meta, `/.well-known/tdmrep.json`
per origin, cached with the robots TTL policy). Resolution: longest robots path → header →
TDMRep, most-restrictive wins, absent = `unknown` (never silently permission or prohibition),
with governing signal + timestamps recorded per snapshot (`origin_preferences`). Consequences
are user policy (e.g. exclude `train-ai=n` captures from embedding exports), not hard-coded
allow/block. **Do not implement `/.well-known/ai.txt|ai.json`** — an independent draft, lapsing
Dec 2026, with no WG mechanism behind it. Tracked as a living note in
`security-and-compliance.md` §7, re-checked against the datatracker at each phase exit.

**Cost/value.** Small parser + provenance field. Value: enterprise-reviewable compliance
story that ages well; honest limits stated (signals ≠ lawful basis). **Kill criterion:**
if no signal achieves multi-site adoption by Phase 4, drop parsing, keep the tracking note.

### P3 — Offline replay mode: record once, replay forever *(adopt as v1.1 candidate; medium effort, compounding engineering value)*

**Problem.** ActionLog + `session export --script` replays *intent* against the live web —
non-deterministic, re-hammers targets, and cannot regression-test extraction. Meanwhile
every Nyx snapshot is already content-addressed.

**Proposal (adapted — product audit).** A `replay` mode that re-executes recording against stored snapshots/HAR
(serve recorded responses for the recorded URL set through the interception proxy; no network): sessions and extraction
pipelines become hermetic tests. Scope is explicit: the HAR redactor strips
cookies/auth/bodies and credential fills are never replayed from stored values, so offline
replay covers **GET/public flows**; authenticated/POST steps are marked non-replayable —
secrets are never stored to make replay “complete.” Extraction-level replay is mostly free
via P0 reprocessing; HAR fulfilment is the new part. NyxBench fixture generation becomes “crawl once with
consent, replay forever in CI”; monitors can diff replay-vs-live.

**Cost/value.** Medium: a replay transport in `nyx-fetch`/`nyx-render` interception +
snapshot-range serving (machinery P1's proxy already builds). Value compounds: CI speed,
politeness (zero refetch), determinism proof. **Kill criterion:** if replay fidelity on the
fixture corpus diverges from live runs on >5% of pages for reasons other than recorded
variance, scope replay to extraction-only (no session re-execution).

### P4 — Teach-by-example extraction *(adopt as Phase 3 Studio experiment; high no-code value)*

**Problem.** The semantic/heuristic ladder needs schemas/selectors; Oona (no-code) has
neither — she has *examples* ("the price is this text on this page").

**Proposal.** In Studio (and CLI wizard): user opens a page, clicks/fills example values for
3–5 fields; Nyx synthesises candidate selectors (DOM-affinity machinery from the semantic
strategy), previews against sibling pages, and saves a versioned recipe the heuristic
strategy then applies. This is program-by-example over assets already specified, turning
the hardest no-code step into the product's signature interaction.

**Cost/value.** Medium (UI + synthesis ranking quality is the risk). Value: the only
credible no-code answer to “extract this site” among incumbents. **Gate:** ship only if
synthesised recipes reach ≥90% field accuracy on the Phase 3 usability cohort's sites;
otherwise ship as an explicit beta wizard, never a silent default.

### P5 — Multi-engine differential fetching *(spike-gated experiment; the any-engine dividend)*

**Problem.** With engine-agnostic adapters (owner decision), Nyx can fetch the same URL via
two engines — and learn something no single-engine tool can say: *the page differs*.

**Proposal (adapted — product audit).** Opt-in `diff` mode: ship **HTTP-vs-render-vs-profile**
differential first (cheap, high diagnostic value, possible in v1); add engine legs
(Firefox/BiDi) when those adapters land. Fetch via HTTP + Chromium (and Firefox/BiDi when available),
diff snapshots (SimHash/text/structure), report variance class (cloaking-suspect,
geo-variant, A/B, JS-shell, bot-walled) as a first-class artefact. Uses: QA evidence,
research integrity, SEO/geo audits, and honest block taxonomy (R1) with receipts.

**Cost/value.** Medium (double-fetch politeness accounting is the hard part — both
fetches count against per-host budgets; multi-engine legs cost more once BiDi ships).
Value: novel as a local OSS diagnostic, narrower audience than P0/P4/P9. Honesty rule:
variance is **not** proof of cloaking (ads/timestamps/A-B tests diverge innocently) —
report measured distance + what would confirm intent, and keep it diagnostic, never an
evasion prober. **Kill criterion:** Engine reality (verified Dec 2026) bounds the legs: **Firefox BiDi viable-with-caveats**
(basic network interception, storage cookies, input, one-shot screenshots; streamed response
bodies and screencast still in development at Milestone 22, some commands behind experimental
prefs — capability-probe per browser/version at session start, screenshots one-shot);
**WebKit/Safari BiDi not viable** (classic WebDriver HTTP fallback only: navigate/find/script/
screenshot, no interception or streaming). The trait therefore ships three adapter shapes
(CDP, BiDi, classic WebDriver) with a cached capability matrix in diagnostics. If fixture-corpus
false-positive variance classes exceed ~20% (noise dominates signal), drop to a reporting
notion inside monitors only.

### P6 — Archive-aware crawling *(demoted by product audit: v2 source-adapter plugin only, not core)*

**Verified Dec 2026.** Common Crawl: CDX index API + Range-fetch of single WARC records is
officially supported (browser-access update, May 2026), monthly crawls, truncation 5 MiB;
index rate limits are strict for interactive use, columnar index exists for bulk. Wayback
CDX still operates but the Internet Archive's Sep 2026 update documents aggressive 429
bot-protection — bulk use is fragile.

**Proposal (demoted — product audit).** Not core. The client is cheap; the governance is not:
WARC ingest, capture-time vs import-time provenance (`captured_at` ≠ `fetched_at` schema
work), archived-content rights/erasure conflicts with purge duties, and storage blow-up
against NFR-6 — for a job no persona currently asks for. Adapted form: a **v2 seed-source
adapter** behind the FR-45 slot (like search providers): single-URL availability/index
lookups imported as snapshots with mandatory dual-time provenance, Common Crawl first
(Wayback only low-rate single-URL given its Sep 2026 429 protections). The cheaper
defensible subset ships earlier: **WARC export of one's own snapshots**.

**Verified integration shape.** Common Crawl: metadata-first (CDXJ query with hard caps, one
in-flight index request, backoff on 503, descriptive UA), capture provenance in SQLite, WARC
bytes Range-fetched **on demand only** and ingested as `source='commoncrawl'` snapshots;
domain-scale discovery stays offline (Athena/DuckDB over the public Parquet URL Index — ship an
example query producing a seed file). Licence is limited and non-transferable with an AI/ML
indemnity clause: captures are **not** public domain, and the rights ledger must record CC
terms per capture. Wayback: a tiny user-triggered resolver (Availability once → one exact CDX
query → cache positive/negative 7 days → playback fetch), serial pacing, clean 429 degradation,
never in the hot path. **Cost/value.** Deferred by design: v2 plugin, gated on a persona demand
signal. **Kill criterion:** if CC index rate-limiting makes even interactive-rate lookups
unreliable, limit to user-supplied CC record files (offline WARC in).

### P7 — Web memory: snapshots as MCP resources + local recall *(adopt as Phase 2 surfacing; near-zero new machinery)*

**Problem.** Agents re-scrape the same pages because snapshots aren't addressable *to the
agent* across sessions; the BM25/FTS machinery exists for chunks but only inside jobs.

**Proposal.** Expose snapshots/datasets as MCP **resources** (`nyx://snapshot/<sha>`,
`nyx://dataset/<id>/items`) with subscriptions for change (P3/monitor events), plus a
`recall` op: BM25/FTS5 search over the operator's own snapshot corpus returning cited
chunks. The agent's web memory becomes local, persistent, citable — vs. re-fetching (cost,
politeness) or cloud RAG (perimeter).

**Cost/value.** Low (surfacing + FTS5 index over existing chunk store). **Kill criterion:**
none structural — if unused in agent-loop tests, it remains a cheap API surface.

### P8 — Portable job bundles *(adopt; “actors without Docker or a marketplace”)*

**Problem.** Recipes, session scripts, schedules and job specs exist as fragments; sharing a
whole pipeline means screenshots and paraphrase. Apify's answer (Docker actors + marketplace)
is exactly what Nyx rejects.

**Proposal.** One signed artefact — `nyx bundle export|import|run` — containing crawl spec +
schema + recipe + schedule + monitor + session script + manifest (hashes, pipeline_version,
SPDX licence/author), secrets only as `cred:`/`env:` aliases. Import previews and
**default-denies** dangerous grants (`session:evaluate`, `webhook:register`, `net:private`,
`robots:override`, `plugin:install`), forces re-consent, and secret-scans on export/import.
Synergy: P4 teach-by-example creates recipes, P0 applies them, bundles distribute whole jobs.

### P9 — Drift doctor: propose repairs, never auto-apply *(adopt adapted; after P0/P4)*

**Problem.** Monitors detect *page* change; nothing detects *automation* breakage — the top
operational pain of scheduled scraping is silent selector rot after a redesign.

**Proposal.** On schedule, re-run recipes/scripts against a fresh snapshot; if a selector
yields empty/invalid while the semantic/heuristic ladder finds a confident candidate, emit
a **proposed** recipe diff via monitor webhook for human approval. Never silent auto-apply:
learning strategies sit outside the determinism guarantee by design.

## 2b. Strategist synthesis: scope discipline and sequencing *(integrated strategist audit)*

The strategist's central charge stands: the suite tries to win four markets (scraping APIs,
platforms, browser-agent frameworks, session infrastructure) for four personas across five
surfaces, on no revenue, and its sequence builds engine+platform **before** proving the
agent wedge it claims (Phase 3). Absence of a combined product is not evidence of demand for
the combined product. Adopted corrections:

1. **Narrow win definition (A5 strengthened above).** One primary job (Ada: cheap, local,
   deterministic web access for agents/pipelines) and one evidence-gated secondary job —
   chosen *after* Phase 1 pilots, not both on speculation: authorised/own-profile browser
   sessions (P5's engine legs) **or** Dhruv's scheduled-ingestion platform. Do not build both
   in parallel.
2. **Ship Phase 1 as a public 0.1.** CLI scrape/crawl/map/extract + SQLite snapshots +
   export + thin MCP + Python launcher, Linux/macOS + installed-browser attach first.
   Learning from external pilot teams beats internal phase exits; v1.0 remains the Phase 3
   bar, but 0.1 is a public learning instrument, not a private pre-release.
3. **Thin MCP agent profile + MCP-vs-CLI experiment.** Full op parity stays for
   REST/CLI/SDKs (data teams need it), but the *default* MCP profile advertises only the
   task-shaped core (`scrape`, `map`, `extract`, `crawl_start`, `job_get`, session act/close);
   the full catalogue is an opt-in `--tools full` profile. In Phase 2, run identical
   external-agent tasks over MCP vs a CLI skill; pre-register the margin (≥20% composite
   task-success/time/token advantage) — if MCP does not clear it, MCP is demoted from wedge
   to one adapter among equals and co-equal generation effort stops.
4. **Expansion gates (sustainability by amputation).** No phase advance on internal exit
   criteria alone; each expansion additionally requires (a) external users demonstrably
   pulling for it, (b) ≥2 active maintainers for the new surface, (c) sponsor/donation/
   institutional coverage of its recurring ops burden. Donations are permitted (mandate) but
   are not a plan; scope is. *Reconciliation:* the owner-decided signed plugin index
   (Phase 5) is retained as a commitment, but its **operation** is gated on (b)+(c) at the
   Phase 5 exit — signatures and the hash-pinned git distribution exist regardless.
5. **Persona disposition.** Ada primary; Dhruv second-wedge candidate; Oona retained only
   as an evidence-gated Studio bet (the Phase 2 timed usability test is her kill-gate);
   Sana folds into Dhruv's deployment story rather than standing as a separate v1 persona.
6. **Recipes over platform (Move 4, aligns with P4/P8).** Maintained, licence-clean recipe
   packs for the repeatable classes in A5 — curated by reviewed PR — are a durable asset
   that needs no marketplace. If held-out precision on known templates falls below 0.90 or
   external reuse is negligible after six months, generic extraction stops being the claimed
   moat and support narrows to maintained templates.

### P10 — On-device embeddings as an optional downloadable feature *(defer until the snapshot store is stable)*

**Verified shape (Dec 2026).** `all-MiniLM-L6-v2` (Apache-2.0, 384-dim) via Rust `ort` is viable
only as an **off-by-default Cargo feature**: exact-pin `ort` (still `2.0.0-rc.x`, MSRV-chasing —
isolate it in one module), download-on-first-use of the int8 model (~23 MB) + tokenizer with
SHA-256 verification against a pinned hash (never bundle ~90 MB fp32 in the binary), mean-pool
with attention mask + L2-normalise (skipping either is the classic silent-quality bug), chunk at
the 256-word-piece limit, brute-force cosine until scale demands an index. This corrects any
“bundled miniLM” reading of the extraction spec: model files are versioned *data assets*, the
default build stays network-free to compile, and semantic recall (P7) works with or without it.

## 3. Considered and rejected (rigour, not timidity)

- **Own search index / SERP replacement** — weeks of crawl-scale engineering for a
  commodity; Common Crawl (P6) covers the honest use-case.
- **External timestamp anchoring (blockchain/public transparency logs) for evidence** —
  local hash-chained manifests + sha256 bundles give integrity without a network
  dependency that violates the no-phone-home contract; anchoring is a plugin someday.
- **Reversing deterministic-first for LLM-default extraction** — destroys the auditability
  wedge for a cost argument that local models (already BYO) answer better. (A3)
- **Desktop app now / sync server / multi-tenant hosting** — each is a second product;
  trigger-based deferrals (owner decision) already govern them.
- **Visual-diff monitors as a headline** — screenshot diffing is noise-prone (ads, timing,
  fonts) and alert fatigue destroys monitor trust. Adapted: store screenshot *pairs* as
diff evidence in v1 (cheap); `mode: visual` opt-in in v2 with region masking/settle controls. If built (verified Dec 2026): pin/vendor `dify` 0.8.0 (MIT) for the pixel mask + `image-compare` SSIM as secondary score — **not** the Rust `pixelmatch` crate (single 2021 release, abandoned) and not `dssim-core` (AGPL-3.0 would contaminate Apache-2.0); same-browser/same-settings comparisons only.
- **Energy/carbon-aware scheduling as a feature** — real but marginal; fold “conditional-GET
  bytes saved” into existing usage reporting rather than a new subsystem.

## 4. Recommended sequencing

0. **Expansion gates (§2b.4) apply to every phase advance**, and Phase 1 ships as public 0.1 (§2b.2) — internal exit criteria alone never promote scope.
1. **Phase 0/2 spec amendments (cheap, do at adoption):** P9/P0 reprocessing job kind (Phase 2, alongside datasets/monitors), P8 bundle export/import (no index needed), P1 elicitation gate (auth matrix +
   `nyx-mcp`), P2 consent-signal tracking note, P7 resource/recall surfacing design (with an explicit own-corpus-vs-no-index guardrail in the ADR).
2. **Spike-gated experiments (kill criteria above):** P3 replay GET/public scope (Phase 3, next to live
   view), P4 teach-by-example (Phase 3 Studio, usability-gated), P5 HTTP/render/profile differential now, engine legs with BiDi. P9 drift doctor follows P0/P4. P6 archive-aware is a v2 plugin, not a Phase 4 core commitment.
3. **Marketing correction (A5/A7):** soften “surpasses everything” to measured parity-plus;
   NyxBench reframed around the golden corpus + replay harness as the durable asset.

## 5. What would change these verdicts

- S1/S2 spike failures (execution/projection) invalidate A4's model and P1's home surface.
- MCP client ecosystem ignoring elicitation by Phase 2 → P1 falls back to Studio confirmation.
- Common Crawl index reliability in spike → P6 shrinks to offline-WARC ingestion.
- Teach-by-example accuracy <90% on cohort sites → P4 stays a beta wizard, permanently labelled.

## 6. Disposition summary (final, after all three audits)

| Proposal | Disposition | Home / gate |
|---|---|---|
| P0 Offline reprocessing | **Adopt** | Phase 2 job kind (`dataset reprocess`) |
| P1 MCP elicitation gate | **Adopt (form-mode v1)** | Phase 2; verify rmcp MRTR + client support in Spike S2; Sampling/Roots/Logging: reject |
| P2 Consent signals | **Adopt tracked** (`Content-Usage` + TDMRep parse/store) | `nyx-fetch` + `origin_preferences`; `.well-known/ai.*`: reject until standardised |
| P3 Offline replay | **Adapt + adopt** | v1.1, GET/public scope only |
| P4 Teach-by-example | **Spike-gated adopt** | Phase 3 Studio/CLI, ≥90% held-out accuracy gate |
| P5 Differential fetching | **Adapt** | HTTP/render/profile now; Firefox/BiDi legs later w/ probing; WebKit classic-only |
| P6 Archive-aware | **Defer to v2 plugin** | CC metadata-first adapter; Wayback resolver only; WARC export of own snapshots earlier |
| P7 Web memory (resources/recall) | **Adopt** | Phase 2 surfacing; own-corpus only; poll fallback if subscriptions unsupported |
| P8 Portable job bundles | **Adopt** | Export/import Phase 2–3; operated signed index at Phase 5, ops-gated (§2b.4) |
| P9 Drift doctor | **Adopt adapted** | After P0/P4; proposal-only, never auto-apply |
| P10 On-device embeddings | **Defer** | Optional download-on-first-use feature, post-snapshot-store |
| Visual monitors | **Defer trigger** | Screenshot evidence pairs in v1; `mode: visual` v2 (`dify` pinned) |
| Strategist: narrow win + Phase 1 public 0.1 + expansion gates | **Adopt as strategy** | Roadmap/spec amendments at Phase 0 adoption; MCP-vs-CLI experiment in Phase 2 |

Nothing in this section amends a spec by itself: adoption means editing the cited spec/ADR at
the Phase 0 acceptance gate, with the kill criteria above carried into that spec's text.
