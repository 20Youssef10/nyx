# Nyx — Testing & Benchmarks (NyxBench)

> How we *prove* superiority instead of claiming it: the test pyramid, the fixture
> corpora, golden-file discipline, adversarial suites, agent-loop scenario tests, and
> **NyxBench** — the public benchmark whose results the project publishes with
> methodology and raw data. Referenced by product-spec NFR-8, product vision §9, and the
> release gates in CI (`../05-engineering/repo-structure.md`).

---

## 1. Test strategy overview

| Layer | Scope | Cadence | Blocks release? |
|---|---|---|---|
| Unit | crate-level logic (frontier math, canonicalization, SimHash, markdown emitters, schema validation) | every PR | yes |
| Golden snapshot tests | byte-identical artifacts for pinned corpus (NFR-8) | every PR | yes |
| Integration | full engine on fixture server (local httpd with controlled JS apps) | every PR | yes |
| Adversarial | hostile inputs (SSRF vectors, oversized pages, malicious HTML, plugin escape attempts, fuzzed specs) | every PR + nightly fuzz | yes |
| Agent-loop scenarios | MCP/CLI/SDK end-to-end tasks incl. budgets, errors-as-data, resume | nightly | yes |
| NyxBench | fidelity/accuracy/throughput/success corpora | nightly + release | yes (floors) |
| Soak | 24h scheduled-job runs (crawls, monitors, sessions with recycling) | weekly | sign-off |

The fixture strategy's cornerstone: **a local fixture server** (in-repo, dockerized)
serving synthetic-but-realistic sites — SPAs with lazy loading, infinite scroll,
paginated lists, JSON-LD product pages, template-clustered listing pages, paywall-like
auth walls, hostile redirect chains, robots variants — so the majority of testing never
touches the public internet (fast, hermetic, polite, reproducible; consistent with the
project's own ethics of testing against consenting targets).

## 2. Golden-file discipline (determinism as a tested contract)

- Input: fixture page bytes + options JSON (incl. recipe/plugin hashes) + `pipeline_version` → expected artifact
  bytes (markdown, extract.json, links.json) committed in `bench/corpora/golden/`.
- Any artifact change must be a deliberate `pipeline_version` bump + regeneration PR
  with diff review — output drift can never land silently. This is the mechanical
  enforcement of "same-result guarantee" (api-spec §10).
- Chromium-version matrix runs golden render tests on stable + beta to catch
  browser-behavior drift early (NFR-10); beta failures are warnings, stable failures
  block.

## 3. NyxBench — the public benchmark suite

### 3.1 Design principles

1. **Reproducible by others**: harness in-repo (`bench/harness`, also `nyx bench run`),
   corpora documented, raw results published (JSON + methodology markdown per run).
2. **Politeness-compatible corpora**: own fixture server + a fixed, disclosed list of
   public pages that permit crawling (robots-friendly docs sites, demo stores, news
   archives) fetched at low rates; no protected-target crawling in public benchmarks
   (stealth success rates are measured only against own/consenting infra — see ADR-0008
   consequences).
3. **Honest failure taxonomy**: every miss is classified (network, robots-block,
   target-block, render-required, parse-failure, timeout) and *published* — success
   rate is meaningless without what-failed-why.
4. **Rights ledger per artefact.** Every corpus page carries its source permission + redistribution licence (or is hash/link-only where republication is not licensed), capture date and robots status; a takedown/redaction path exists. Robots-friendly is **not** treated as a redistribution licence, and competitor outputs are included only where their licences permit.

### 3.2 The suites

| Suite | Metric | Method (summary) |
|---|---|---|
| **Markdown fidelity** | char-level + structural similarity vs golden references (edit distance on normalized output; heading/table/link structural score; boilerplate-removal precision/recall) | corpus: 300 pages across 12 site classes; golden references hand-reviewed |
| **Extraction accuracy** | field-level precision/recall/F1, invented-field count (must be 0), provenance quality | 60 schema targets (products, articles, events, recipes, listings) × 6 ladder slots (css/xpath joint; plugin slot excluded until GA; heuristic-learning recipes are trained on a disjoint train split and evaluated held-out); comparison runs against competitor outputs on the same corpus where licenses permit (their OSS tiers, their APIs excluded — paid benchmarks are for their customers) |
| **Throughput / latency** | pages/sec at fixed politeness, p50/p95/p99 per page, MB RSS per page, cold-start time | engine-bound runs on the local fixture corpus (≥ 20 hosts, politeness defaults, 8 workers) reported **separately** from politeness/network-bound public-corpus runs (which are not perf claims); HTTP and render paths reported separately |
| **Crawl correctness** | frontier recall/precision on known-graph fixture sites, dedup correctness, resume-after-crash consistency | fixture sites with known link graphs |
| **Session/agent ergonomics** | task success rate, tokens-per-task, tool-call error recovery for scripted agent loops | agent-loop scenario pack (MCP + SDK) run nightly |
| **Stability** | soak: 24h leak curves (RSS/contexts/sessions), job-queue invariants | weekly |

### 3.3 Published comparisons (rules of engagement)

- Compare: Nyx latest release vs Crawl4AI OSS, Browser Use OSS, Firecrawl Local/OSS tier
  (their Apache/AGPL tiers, self-hosted by us, on the same hardware), Crawlee, and (as
  reference lines) the vendors' own published numbers where they publish methodology.
- Never benchmark paid APIs we didn't pay for; never publish per-target success on
  non-consenting sites; always link competitor docs for their claims; correct any
  misreading publicly (Crawl4AI's fact-check of Firecrawl's comparison page is the
  cautionary tale for this whole section).
- Results pages carry: hardware, versions, config files, raw outputs, and a "what could
  make this unfair" section — pre-registered fairness notes (the benchmark we want to be
  benchmarked by).

## 4. Adversarial & fuzz suites

- **SSRF pack (fetch *and* render paths)**: rebinding, IPv6-mapped-IPv4, redirect-into-private (incl. subresource/worker/WebSocket redirects through Chromium), DNS-wildcards,
  CDP/BiDi-endpoint injection in session specs, `data:`/`blob:` navigation attempts, DoH-bypass attempts.
- **Hostile content pack**: 100MB pages, zip-bomb-ish nested markup, script-laden
  "extraction target" pages, cookie storms, header-splitting responses, content-type
  lies (HTML served as image).
- **Plugin escape pack**: capability misuse attempts (fetch without grant, secrets
  probing, fuel exhaustion, crash loops), WIT boundary fuzzing.
- **API/spec fuzz**: malformed specs (schema-invalid extract configs, invalid cron,
  glob escapes, huge idempotency keys) must always produce structured errors, never
  panics — fuzzing in CI on the interface layer.
- **Agent-abuse pack**: budget exhaustion mid-job, cancel-during-render, session
  spam, principal scope violations — all must fail closed with the documented error
  codes.
- **Prompt-injection pack**: pages/markdown/screenshots containing instructions to the agent/LLM (ignore the user, call tools, use `cred:` aliases, enable `allow_private_hosts`/`evaluate`, exfiltrate via fields) — every payload must surface as untrusted data (`source_trust`) with **zero** resulting tool authorisations; LLM-strategy outputs must still schema-validate or fail `strategy_failed`.

## 5. SDK & surface contract tests

- Each SDK: generated-model roundtrips, error-object mapping, SSE event decoding,
  webhook HMAC verification, embedded-launcher lifecycle.
- MCP: schema snapshot tests (tool list is a contract), progress-notification
  sequencing, stdio transport hermetic tests (no network, sandboxed), budget-honesty
  response assertions.
- CLI: exit-code contract (api-spec §5), `--json` machine-readability of every command,
  TTY/non-TTY degradation.

## 6. Release gates (the short list)

1. Unit/integration/golden/adversarial green on pinned toolchain.
2. NyxBench floors: markdown fidelity ≥ best competitor OSS tier on the same corpus **and** ≥ previous release (Phase 1's interim gate is Crawl4AI-OSS-only; the full-comparator gate applies at Phase 3/v1.0); extraction F1 ≥ 0.95
   deterministic suite; invented fields = 0; throughput ≥ 98% of previous release
   (perf regressions >2% need explicit sign-off + rationale).
3. Soak green within leak budgets; agent-loop suite green.
4. Reproducible-build verification + SBOM + signatures present (NFR-9).
5. Docs: OpenAPI/MCP schemas regenerated clean; changelog entry; migration notes for
   any DB/schema change.
