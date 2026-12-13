# Nyx — Risk Register

> Live risk doc: each risk has owner-domain, likelihood/impact, and mitigations that are
> already reflected in specs/ADRs where marked. Reviewed at every phase exit (roadmap).

Severity legend: **H**igh / **M**edium / **L**ow. Likelihood (L) and impact (I) rated
1–5.

---

## Technical risks

### R1 — Anti-bot arms race outruns the plugin (L3, I3)
Chromium detection evolves faster than `nyx-erebus` adapters keep up; users blame "Nyx"
for blocks that the compliant core honestly reports.
**Mitigations:** core reports `blocked_by_target` honestly (never pretends success);
plugin isolates the race (ADR-0008) with patched-runtime *adapters* (nodriver/
patchright-class runtimes) rather than homegrown evasion; success-rate taxonomy in
NyxBench makes block classification public knowledge. **Residual risk:** accepted —
we compete on the deterministic+polite 90%, not the arms race.

### R2 — Chromium/CDP churn breaks the engine (L3, I3)
Protocol or behavior changes per Chromium major; chromiumoxide is pre-1.0 and was quiet Apr–Dec 2026 after a Feb 2026 revival — it may stall (pin exactly; vendor/fork budgeted, ADR-0004); wasmtime/axum/sqlx major bumps.
**Mitigations:** pinned content-hashed runtimes (ADR-0003); golden tests on stable+beta
matrix (testing doc §2); CDP is versioned and stable in practice; driver surface kept
narrow (ADR-0004); `nyx doctor` detects runtime drift. Release gate: stable-matrix
green blocks releases.

### R3 — Extraction quality misses the "surpass Firecrawl/Crawl4AI" bar (L2, I4)
The ladder underperforms on messy real pages; markdown fidelity below best-in-class.
**Mitigations:** Phase 1 exit criterion *is* the fidelity measurement (roadmap) — we
learn before building the platform on top; NyxBench corpora are designed against known
hard classes (tables, boilerplate, docs sites); ladder has 6 slots (css/xpath joint; plugin slot internal-only in v1);
benchmark-driven iteration monthly. **Residual risk:** genuine — this is the product's
hardest craft problem and the reason Phase 1 exists.

### R4 — Single-binary scope creep kills velocity (L3, I3)
"Everything in one Rust binary" invites building too much too early (UI, cluster,
plugins, stealth simultaneously).
**Mitigations:** phased roadmap with hard exit criteria; v1 scope explicitly excludes
cluster/stealth/search (product-spec §8); ADRs 0003/0010 keep surface generation
mechanical (small interface → five projections) so breadth costs less than it looks.

### R5 — SQLite concurrency limits in serve mode (L2, I2)
Multiple surfaces + scheduler writing; lock contention degrades UX.
**Mitigations:** single-writer rule (server owns writes; CLI read-only degraded path),
WAL + busy_timeout, PG flip for server mode (ADR-0005); contention is a documented
degradation path, not a crash. Load-tested in Phase 2 exit.

### R6 — WASM Component Model maturity (L3, I2)
Toolchain churn; plugin authoring friction; component-model breaking changes.
**Mitigations:** narrow WIT surface pinned to **one** WASI snapshot across wasmtime/wit-bindgen/guest toolchains (wasmtime ships monthly majors; mismatched pins fail instantiation); template matrix is Rust-first with Python/JS, Go experimental (ADR-0009);
plugins are Phase 5 GA with an escape hatch (out-of-process sidecar pattern documented);
the v1 ladder slot is internal-trait-only and needs no runtime (Phase 3).

### R7 — Windows support pain (L3, I2)
Browser spawn/path/privilege quirks for CDP-from-Rust on Windows.
**Mitigations:** owner platform rule (13 Dec 2026): target Linux/macOS/Windows/WSL2/Docker on x86_64 + ARM, but claim a cell only after CI proof (build + browser launch + contract tests), with unproven cells labelled experimental; WSL2/Docker are the interim supported Windows paths; native Windows is a Phase 1
spike with explicit exit decision; matrix runs on windows-late phases.

## Legal / compliance risks

### R8 — Dual-use misuse & legal exposure of the project (L2, I4)
Someone uses Nyx (or the erebus plugin) for abuse; complaint/press/legal attention to
the project.
**Mitigations:** the ADR-0008 architecture is the mitigation: no circumvention in
core, opt-in sidecar with acknowledgment + disclaimer (**risk communication, not liability transfer**; Phase 5 counsel gate), audit stamps, AUP for plugin
index, abuse contact, published scraping-legally guidance (security doc §7). Precedent
(hiQ is a narrow Ninth-Circuit preliminary-injunction line that ended in a consent judgment against hiQ — not nationwide settled law; contract, privacy and copyright theories are unaffected, and current EU regulator guidance treats public availability as no lawful basis by itself. See the rewritten legal summary in `market-and-trends.md` §3.)

### R9 — robots.txt / politeness disputes with site owners (L2, I2)
Even polite crawls annoy operators; contact URL config helps.
**Mitigations:** identifiable UA + contact URL defaults (security doc §7); docs
guidance on crawl etiquette; per-host rate defaults conservative; nothing to escalate
to us (no central service exists) — disputes stay between operator and site, which is
the correct posture for a self-hosted tool.

### R10 — PII-in-datasets compliance (GDPR/CCPA) (L2, I3)
Users build datasets containing personal data without handling obligations.
**Mitigations:** redaction-at-extraction option + retention knobs + purge tooling +
loud docs for EU deployments (security doc §6); Nyx as a tool is not the data
controller — but we make compliance *possible* rather than hard.

## Community / sustainability risks

### R11 — Maintenance burden outruns a non-monetized project (L3, I4)
Rust core + 2 SDKs + UI + plugins + benchmarks with no revenue; maintainer burnout is
the #1 OSS killer.
**Mitigations:** scope discipline (phases, exit criteria, non-goals); community
on-ramps (SDK-only contribution path, plugin templates); donations/sponsorship channel
(ADR-0002); governance doc defines bus-factor-first maintainer structure early; NyxBench
automation keeps quality gates cheap to enforce. **Residual risk:** real and owned —
this is the price of the "free forever" thesis.

### R12 — Incumbent response (Firecrawl OSS-features; Apify open-sourcing platform) (L3, I3)
Incumbents could de-meter their OSS tiers under competitive pressure, blurring the gap.
**Mitigations:** the wedge (agent-native + local MCP + single binary + Apache-2.0 +
deterministic extraction) is architectural, not a pricing gap — a meter-removal by
incumbents doesn't confer it; benchmark cadence keeps any such move measurable in
public.

### R13 — "Just use the paid API anyway" gravity (L2, I3)
Convenience of managed clouds siphons the marginal user; OSS tooling tolerates ops
friction worse than buyers do.
**Mitigations:** local-first = zero-ops by default (that's the whole point of Phase 0–2
UX metrics); `nyx doctor`, one-binary, embedded SDK launcher attack the friction
directly; the 30-second MCP demo is the retention hook.

### R14 — Name/trademark collision ("Nyx") (L2, I1)
Common word; unrelated products exist.
**Mitigation:** Phase 0 trademark search + namespace choices settled 13 Dec 2026
(`nyx` binary/GitHub, PyPI `nyx-py`, npm `@nyx-js/sdk` under the owner's `nyx-js`
org, crates `nyx-*` verified free; `docs/phase0/publishing-names.md`); professional
clearance remains a pre-publication gate; rename would be cosmetic, not
architectural (ADRs unaffected).

## Market risks

### R15 — Platform/protocol shift (MCP successor, browser-agent standard) (L2, I3)
The interface layer is the hedge: new protocol → new projection of the same ops
(ADR-0007); five surfaces already prove the mechanism. Watch-list item at every phase
exit.

### R16 — Web itself closes (auth-walls, sign-in-to-read web) (L3, I4)
Structural trend: more of the web behind auth/consent walls reduces the addressable
surface for *any* crawler.
**Mitigations:** sessions + user-own-credential flows (browser-sessions spec) position
Nyx for the permissioned web (Browserbase's "permissioned data access" thesis is right);
core refuses to become a wall-scaling tool (ADR-0008), which protects the legal posture
when the legal environment tightens.

### R17 — Indirect prompt injection via fetched content (L4, I4)
Malicious pages instruct the calling agent or BYO LLM to misuse tools, credentials or budgets; sanitisation removes scripts, not natural-language instructions.
**Mitigations:** `source_trust: untrusted_web_content` on all results; page text can never authorise tools/scopes/credentials/private hosts/`evaluate`; schema-constrained LLM extraction; actor-attributed audit + budgets + hard stops; prompt-injection adversarial pack in CI (`security-and-compliance.md` T10, `testing-and-benchmarks.md` §4). **Residual risk:** host-agent confirmation policy remains the host's responsibility — Nyx makes injection *unprivileged*; it cannot make an agent obedient.

---

## Top-5 watch list (phase-exit review agenda)

1. R3 extraction quality (every phase).
2. R11 sustainability/burnout (every phase).
3. R1 anti-bot arms race posture (Phase 5).
4. R16 web-closing trend (annual).
5. R15 protocol shifts (annual).

## What would make us stop / pivot

Pre-registered failure conditions (honest planning):
- Phase 1 fidelity exit fails twice consecutively after two focused remediation cycles →
  re-scope v1 to "deterministic extraction for structured web only" and say so publicly.
- R11 sustainability fails (maintainer bench < 2 for > 6 months) → project enters
  maintenance mode rather than feature zombie mode; community fork welcome by design
  (Apache-0002 makes that legal and safe).
- Legal environment makes polite-crawling doctrine untenable in a major jurisdiction →
  enterprise-clean posture doubles down (strict mode, no plugin distribution there);
  never the reverse.
