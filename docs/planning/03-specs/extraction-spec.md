# Nyx — Extraction & Content Pipeline Specification

> How raw bytes become LLM-ready Markdown, structured records, and chunks. This is the
> document where "surpasses Firecrawl and Crawl4AI at output quality" becomes engineering:
> the pipeline stages, the strategy ladder, provenance, determinism, and token economy.
> Decision context: ADR-0006.

---

## 1. Pipeline overview

```mermaid
flowchart LR
    A[raw bytes<br/>snapshot] --> B[sanitize]
    B --> C[readability /<br/>main-content]
    C --> D[markdown emit]
    D --> E[post-process:<br/>links, refs, media]
    C --> F[extraction ladder]
    F --> G[chunking / filters]
    G --> H[token accounting]
```

Stages are pure functions of `(snapshot, options incl. recipe/plugin hashes, pipeline_version)` under deterministic strategies — identical inputs give
identical artifacts (content-addressed, see `data-model.md` §4), which is what makes golden
benchmark tests meaningful.

## 2. Stage specifications

### 2.1 Sanitize

- Strip script/style/noscript/iframe-sandboxes-as-content; neutralize event handlers and
  dangerous URLs (href javascript:) — the sanitizer is *not* for security of the operator
  (that's the sandbox's job) but for noise reduction and safety of downstream viewers
  (Studio preview renders sanitized HTML).
- Preserve: data-* attributes (extraction often needs them), ARIA landmarks (semantic
  mapping uses them), JSON-LD blocks, microdata attributes, meta tags, comments *behind a
  flag* (default strip).

### 2.2 Main-content detection (`only_main_content`)

Ladder of signals, scored, with the winner recorded in artifact metadata (provenance):

1. **Structural candidates:** `<article>`, `<main>`, `role=main`, first `<div>` with
   paragraph-density above threshold; scoring by text-signal-to-boilerplate ratio
   (link-density, stop-word density, text length per block — readability-style).
2. **Framework hints:** data-attributes of common SSR roots (e.g., `#__next`,
   `#root`) when article-like content is absent → fall back to whole-body with boilerplate
   removal.
3. **Boilerplate removal** when whole-body: nav/footer/aside/header/cookie-consent/dialog
   marked classes; share-widgets, pagination clusters; comment sections.
4. `include_tags`/`exclude_tags` user overrides always win.

Failure behavior: if main-content confidence < threshold, the artifact keeps whole-body
markdown *and* records `main_content: false` + reasons. Honest degradation, never silent
shrinking to empty.

### 2.3 Markdown emission

Rules (each is a golden-tested behavior; defaults chosen by "what RAG/agent consumption
wants", tuned on the NyxBench corpus):

- Headings from semantic structure only (h1–h6, not styled divs unless class hints +
  heuristics confirm — heuristic headings get a confidence score, recorded).
- Tables: GFM pipe tables; colspan/rowspan flattened with a best-effort linear order and a
  note when the original layout couldn't be preserved.
- Lists: nested lists flattened depth ≤ 4; description lists → bold term + item text.
- Links: `[text](url)` with **reference-style collection** (`--links-mode refs`): all URLs
  collected as `[text][n]` + footnote table at document end — saves tokens on
  link-heavy pages; `inline` mode for direct use; `strip` mode (URLs dropped, link text
  kept) for pure-text consumption.
- Images: `![alt](url)` with lazy mode (alt + caption only, URLs in reference table) and
  alt-emptiness fallback ("image" + nearby caption); `media` mode can retain a screenshot
  ref instead of hotlinking.
- Code: fenced blocks with language inference from class names (`language-rust`) and
   content heuristics; inline code from `<code>`; preserves leading whitespace semantics.
- Forms (pages about forms rather than documents): summary table of fields (label, type,
  required) — a rarely-handled class of pages that agents actually encounter.
- Whitespace policy: hard-wrap never; single blank line between blocks; strip tracking
  query params from URLs (configurable `utm_*` + list) for cleaner, more cache-friendly
  link tables.
- Footnotes for small print, citations `[^n]` preserved when source used them.

### 2.4 Metadata extraction (always on)

`<title>`, meta description, canonical URL, og:* / twitter:*, published/modified time
(JSON-LD, meta, sitemap hints, URL patterns), lang, charset, favicon ref, reading time
estimate, word count, author (JSON-LD → meta → byline heuristics with confidence).

### 2.5 Two-path parsing rule (DOM vs streaming)

The split is normative, not implementer's choice (thresholds finalised by Spike S5): the **DOM path** (default, up to the size/node threshold) may run readability scoring, table-header mapping and node-path provenance; the **streaming path** (`lol_html`, very large pages) may only sanitise, extract links/metadata and emit best-effort markdown — no readability scoring — and artefacts record `path: streaming` with provenance limited accordingly. The 10 MB `max_page_bytes` guard and the path threshold are distinct numbers.

## 3. Structured extraction (the ladder)

### 3.1 Strategy interface

```rust
trait ExtractStrategy {
    fn id(&self) -> StrategyId;                       // "css", "xpath", "jsonld", "semantic", "heuristic", "llm:<provider>", "plugin:<id>"
    fn applies(&self, page: &Page, schema: &Schema) -> Confidence;
    fn extract(&self, page: &Page, schema: &Schema) -> Vec<CandidateRecord>;
    fn cost(&self) -> CostClass;                       // free | token | network
}
```

Every candidate record carries provenance: strategy id, selector/query, node path, and a
confidence. The coordinator picks the highest-confidence validated candidate; if several
validate, it prefers deterministic over LLM, cheaper over expensive, and records the whole
chain in `strategy_chain` (data model).

### 3.2 Ladder (deterministic first — the ADR-0006 core)

1. **`css` / `xpath`** — user-supplied selectors per field. Highest trust; trivially
   reproducible. Selector packs ("recipes") are exportable/importable JSON.
2. **`jsonld`** — schema.org typed blocks (Article, Product, Offer, Recipe, Event, Person,
   Organization, BreadcrumbList, FAQPage). Maps typed properties to user schema; handles
   `@graph` traversal and value objects (`"price": {"@type": "PriceSpecification"...}`).
   Covers a huge slice of the real web — e-commerce, news, recipes — with zero cost and
   high fidelity.
3. **`semantic` (readability mapping)** — main-content DOM → field affinity scoring:
   label/text-pattern matching for field names (e.g., a schema field `price` finds price-
   like text nodes: currency regex + position near product title), table-header mapping
   (tables with headers matching schema field names), definition-list mapping. Emits
   element path provenance so recipes can be "saved back" as css selectors after one
   successful run (self-improving recipes).
4. **`heuristic` (recurring-page learning)** — across pages in the same job/dataset,
   learn per-site selectors automatically: pages cluster by template (DOM signature),
   stable features across the cluster that match schema fields become selectors, recorded
   as a site recipe with per-field confidence. This is the mechanism that makes batch
   extraction on unknown sites workable without LLMs (and it's exportable → shareable). **Learning is a separate meta-operation**, not part of the pure per-page pipeline: it consumes a frozen, ordered snapshot set and emits a versioned recipe artefact; extraction then runs the pure pipeline with that recipe pinned (`recipe_hash` in the dedupe key, §5). NyxBench keeps learn/eval page sets disjoint.
5. **`llm:<provider>`** (opt-in only) — prompt = sanitized markdown/main-content (token-
   capped, chunk-selected) + schema; response must validate against schema; invalid → one
   repair round with the validation error, then fail with `strategy_failed` carrying the
   validation report. Providers: any OpenAI-compatible endpoint, Ollama local, Anthropic
   messages — BYO key, per-principal budgets, `llm_usage` recorded (tokens, model).
   Marked in provenance; audit-stamped `llm_used: true`.
6. **`plugin:<id>`** — plugin strategies (custom logic, e.g., specialized parsers). External WASM plugins are v2/Phase 5 (FR-43b); in v1 the slot exists for internal strategies only and an unconfigured `plugin:<id>` returns `configuration_required`.
   Same candidate/provenance contract.

### 3.3 Schema handling

- JSON Schema (draft 2020-12) input; Nyx infers a sample-based schema when none provided
  (`--from-sample`).
- Validation with coercion rules (string→number when numeric, ISO date normalization,
  currency strings → `{value, currency}` object under `--normalize-currency`), `validation:
  ok|coerced|failed` recorded per field. Never silently invents missing values — missing
  stays missing (this is the anti-hallucination contract, documented in product vision §5.2).

### 3.4 Question/answer (`answer` op)

BYO-LLM Q&A over one or more pages: retrieval = chunk-level (below), answer must include
citations (`[n]` back to chunk + anchor); refusal when retrieval confidence low — the tool
says "not found in these pages" rather than confabulating. Tokens metered per principal.

## 4. Chunking & preparation stages (post-extraction)

| Stage | Variants | Notes |
|---|---|---|
| Chunk | `token-window` (target tokens, overlap %, boundary = paragraph-first), `structure` (heading-aligned; each h2 section a chunk), `regex` (user pattern), `semantic` (embedding-clustered boundaries) | Embedding variants need BYO/local model (miniLM-class local ONNX runtime is bundled optional — offline, no key) |
| Filter | `bm25` (keyword score vs query, top-k), `include/exclude` regex, `lang` filter | BM25 computed on markdown corpus indexes kept per dataset |
| Dedup | chunk-level MinHash/SimHash | prevents feeding RAG the same boilerplate 400 times |
| Token accounting | BPE-approximate token counts per page and chunk (planning estimates only, labelled approximate — including for CJK) | agent planning; **provider-reported usage is authoritative** for LLM budgets |

## 5. Determinism & versioning contract

- `pipeline_version` bumps on any behaviour change of a stage; artifacts record it; old
  artifacts remain addressable (content addressing) — re-running with the same snapshot, options (incl. `recipe_id`/`recipe_hash` and plugin hashes), pipeline version and deterministic strategy reproduces bytes. Render-path determinism is **given the snapshot bytes**, not given the URL (live-site and Chromium variance are outside it)
  (golden tests, NFR-8).
- Recipe files (`site selectors + schema mapping + options + licence/author`) carry `pipeline_version` (an SPDX licence is required for shared/indexed recipes; treat every imported recipe as untrusted input until previewed)
  compatibility ranges, so shared community recipes degrade gracefully (fail with a clear
  version message) rather than silently drift.
- NyxBench golden corpus pins expected outputs per version — regressions in markdown
  fidelity block releases (see `../05-engineering/testing-and-benchmarks.md`).

### 5.1 Reprocessing determinism (P0, FR-46)

Offline reprocessing (`dataset.reprocess`) re-runs this pipeline over a dataset's **existing snapshots** — no fetch, no render. Under the §5/NFR-8 terms (same snapshot corpus + options incl. recipe/pipeline hashes + pipeline version + deterministic strategy) the new dataset version's artefacts are byte-identical to a fresh run over the same inputs. LLM and heuristic-learning strategies are labelled and excluded from the guarantee. Snapshots that are missing/GC'd are omitted and reported as coverage in job stats — reprocessing never invents content, and every derived record keeps `source_trust: untrusted_web_content` with its provenance chain.

## 6. Edge-case policy (the honest table)

| Case | Behavior |
|---|---|
| JS-rendered SPA (empty HTML) | Auto-render only on the enumerated signals (§2.2 main-content yield + SPA markers) with `render_reason` recorded; otherwise `render_required` with hint |
| Infinite scroll | virtual expansion under render mode, capped by `max_expansion` (default 20 screens) |
| Pagination | `next` detection (rel=next, aria-label, text heuristics) → follow within `max_pages` |
| Paywall/login wall | core never bypasses; `session` with user's own profile is the path; artifact flags `auth_wall: true` when detected |
| CAPTCHA wall | flagged `blocked_by_target: captcha`; plugin handles if user enabled (audit-stamped) |
| Non-HTML content types | JSON: pretty + optional `--extract` into JSONSchema; XML/RSS: structured mapping; plain text: pass-through with metadata; PDF: v2 parser |
| Huge pages (>10MB) | streamed parse; DOM stage on truncated-but-flagged content with `truncated: true` honesty flag |
| Mixed content (article + huge comments) | boilerplate removal trims comments; flag when >30% removed so downstream knows |
| Non-Latin scripts / RTL | preserved; token estimates marked approximate for CJK |

## 7. Comparison targets (what "surpassing" means here, concretely)

Measured on NyxBench corpora (methodology in testing doc): markdown fidelity ≥ best
competitor golden scores (Crawl4AI's extraction quality reputation is the bar to beat);
deterministic extraction F1 ≥ 0.95 with zero invented fields (Firecrawl's documented
failure mode is the contrast class); token-efficiency (chars-per-token usefulness vs raw
HTML) reported per page class. The point is not winning every category by opinion — it's
making every claim measurable and published with methodology.
