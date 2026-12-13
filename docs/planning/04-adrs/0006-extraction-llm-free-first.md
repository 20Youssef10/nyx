# ADR-0006: LLM-free extraction is the default; LLM is a pluggable, BYO-key strategy

- **Status:** Accepted (13 Dec 2026, Phase 0 gate — S2 green on CI, run 49159276378)
- **Date:** 2026-12
- **Deciders:** Nyx project owner + planning suite

## Context

The extraction battlefield split into two camps, and both have documented failure modes:

- **LLM-first** (Firecrawl's direction: `/extract` deprecated in favor of `/agent`):
  prompt-in → JSON-out. Third-party analysis records the buyer pain: probabilistic
  output ("a field that came back as 24.99 can come back as '24,99 EUR' or null"),
  hallucinated fields indistinguishable from real ones, retries multiplying the bill,
  and LLM extraction invoices that "land bigger than expected, every time."
- **LLM-free** (Crawl4AI's strategies): deterministic, cheap, reproducible — and in
  independent comparisons Crawl4AI scores highest on extraction (9/10) and cost (10/10)
  while Firecrawl scores higher on ease/reliability of *delivery*.

The truth in both camps: deterministic methods cover structured web extremely well
(JSON-LD, CSS/XPath, tables) but cannot parse arbitrary unstructured long-tail; LLMs
cover the long tail but must never be the default for the 90% of work that is
deterministic, auditable, and free.

Additional constraints from the owner: no monetization (so no metered LLM economics of
ours at all), fully local operation (BYO endpoint, including local models, is the only
shape that can exist).

## Decision

**A deterministic extraction ladder is the default path; LLM strategies are opt-in,
user-keyed, and always marked in provenance.** Full mechanics in
`../03-specs/extraction-spec.md` §3:

1. Ladder order (cheapest first): `css/xpath` (user or learned recipes) → `jsonld`
   (schema.org) → `semantic` (readability + field-affinity mapping) → `heuristic`
   (per-site template learning across a job) → `llm:<provider>` (opt-in) →
   `plugin:<id>` (WASM).
2. Every output record carries provenance (strategy, selector, node path, confidence)
   and `strategy_chain`; schema validation with coercion rules; **missing stays
   missing** — the pipeline never invents values (anti-hallucination contract).
3. LLM strategy: any OpenAI-compatible endpoint + Anthropic Messages + Ollama (local); one schema-validation
   repair round then honest failure; `llm_usage` (tokens, model) recorded per
   principal-budget; audit-stamped.
4. Recipes (site selectors + schema maps) are exportable/importable JSON; the
   heuristic ladder's **learning step** (a separate meta-operation over a frozen snapshot set, never hidden state inside the pure pipeline) emits versioned recipes — community-
   shareable, reproducible, version-pinned to `pipeline_version`.
5. `answer` (Q&A with citations) and semantic chunking follow the same philosophy: BYO
   model, citation-required, refuse-don't-confabulate.

## Consequences

**Positive:**

- Extraction quality becomes *provable* (deterministic F1 on NyxBench corpora; golden
  outputs; zero invented fields) — the trust wedge against the documented LLM-first
  failure modes.
- Cost profile is structurally superior for volume pipelines (the Crawl4AI quadrant)
  while the LLM option covers the long tail (the Firecrawl quadrant) — Nyx gets both
  camps' strengths without either camp's bill.
- Auditing/compliance story (provenance, determinism, no silent LLM calls) survives
  enterprise review; no data ever leaves the perimeter unless the user configured an
  LLM endpoint — and when they do, it's explicit per strategy.

**Negative / costs:**

- More engineering than prompt-and-parse: JSON-LD traversal, affinity scoring, template
  clustering are real algorithmic work. Accepted — this *is* the product's moat
  (quality claims backed by reproducible benchmarks).
- Deterministic methods fail on genuinely unstructured pages more often than LLMs;
  failure is surfaced honestly (`strategy_failed` with a hint to configure an LLM
  strategy) rather than papered over — the right default for trust.
- Local-model users may see quality gaps vs frontier models; documented clearly (LLM
  strategy docs include model-class guidance).

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| LLM-first with provider keys (Firecrawl-style, but BYO) | Inherits probabilistic outputs, token cost, retry amplification; contradicts determinism-first wedge and audit posture |
| No LLM integration at all (pure Crawl4AI-style) | Concedes the long-tail pages; agents legitimately need Q&A/summarize; local models make it zero-privacy-risk when user chooses |
| Local model hosting in core (weights bundled) | Binary size, licensing of weights, GPU variance — BYO endpoint (incl. Ollama) is the clean boundary; ONNX miniLM for embeddings is the only bundled-model exception (optional feature) |
| Fine-tuned extraction models shipped as artifacts | Out of scope for planning horizon; plugin slot exists (`plugin:<id>`) for the community to fill |

## References

- `../01-research/market-and-trends.md` §2.3 (the deterministic-vs-LLM battlefield)
- `../03-specs/extraction-spec.md` (full ladder + provenance + validation)
- `../03-specs/product-spec.md` FR-15..20
- ADR-0009 (plugin runtime — `plugin:<id>` strategies), ADR-0002 (no metered economics)
