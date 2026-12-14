# Nyx — NyxBench v0 harness plan (Phase 1)

> Design only, 14 Dec 2026, base commit `5acff41`. Implements the NyxBench
> v0 named in `PHASE1.md` ("fidelity + throughput floors as release gates";
> Phase 1 interim bar = Crawl4AI-OSS-only,
> `docs/planning/05-engineering/testing-and-benchmarks.md` §6) for Phase 1
> exit criteria 1–3 (`PHASE1.md`): (1) golden-corpus fidelity ≥ Crawl4AI
> OSS on the same corpus, (2) ≥ 40 pages/s HTTP throughput (NFR-3)
> leak-free over 1 h, (3) 100k-page fixture crawl resuming after `kill -9`
> with zero duplicate dataset items.
>
> No code in this document: it specifies shape, corpora, scoring, gates
> and sequencing tightly enough to implement cold. External facts that
> change fast (competitor version) are pinned by procedure at
> implementation time, never quoted from memory — see §3.5.

## 0. Current state (verified at `5acff41`)

| Surface | Reality today | Consequence for the bench |
|---|---|---|
| `bench/harness/`, `bench/results/` | Empty directories. | Greenfield; layout in §1.4 is free to choose. |
| `bench/corpora/fixture-site/` | 3 pages (static home, 2 JS apps), one permissive `robots.txt`. | Starter only; §2 grows it. |
| `bench/corpora/golden/toy_title.golden.txt` | One-line output of the Phase 0 toy transform, exercised by `crates/nyx-extract/tests/golden_toy.rs`. | Plumbing proof, not a fidelity corpus. Retained as a PR test; bench scoring uses the real pipeline. |
| `bench/fixture-server/server.py` | Stdlib `ThreadingHTTPServer`, serves committed bytes verbatim, default fixed port 8741 (arg overrides), HTTP/1.0 behaviour, file-mtime `Last-Modified`. | Deterministic bodies, but no dynamic routes (redirects/auth/hostile/robots variants), fixed-port collisions, no machine-readable startup line. §2.5 upgrades it. |
| `nyx-extract` v0 | Pure `extract(html, base_url, &ExtractOptions) -> ExtractionResult { markdown, links, metadata }`; `PIPELINE_VERSION = "0.2.0-v0"`; `only_main_content` default `true`; boilerplate set nav/footer/aside/header. | Perfect replay target: fidelity can be measured from committed bytes with no network, server or browser in the loop (§1.3). |
| `nyx-cli` `scrape_url` | Real HTTP scrape (`nyx-fetch` + extract), grant-scoped private hosts, `ScrapeResult` JSON. `nyx crawl`/`map` still print the would-be request (Phase 0 stubs). | CLI subprocess driving works for scrape-smoke today; crawl suites must wait for the driver (§4). |
| `nyx-fetch` | Fresh reqwest client per request (pooling lands in the hardening pass); mtime-independent; robots cached 6 h. | A sequential `scrape_url` loop must **never** be reported as the 40 pps gate — it measures per-request client construction, not the engine. Throughput waits for the crawl driver (§3.3). |
| `nyx-crawl` | `canonicalize_url`, SimHash-64 over normalised text, in-memory politeness `Frontier`. No driver loop yet (next batch, in flight). | Canonicalisation/SimHash are the primitives the 100k + dedup checks build on; the driver API contract the bench needs is specified in §4.2. |
| `nyx-render` | `BrowserRuntime` trait skeleton, capabilities default-false, CDP adapter capability-off pending the filtering proxy. | Render-required pages are classified, not silently scored as HTTP failures (§2.2, §3.5). |
| S1 harness (`crates/nyx-store/tests/spike_s1.rs::kill9_resume_has_zero_duplicates`) | Real child process via `CARGO_BIN_EXE_nyx-s1-harness`; poll until ≥ 10 items, `Child::kill()`, restart, poll to 100, assert `(total, distinct) == (100, 100)` + `integrity_check`. QA caveat recorded: the `(job_id, url_key)` PK makes duplicates structurally impossible, so the test really proves no-loss + lease reclaim + cross-process visibility. | §3.4 reuses this exact pattern and adds the completeness assertion the QA caveat demands. |
| CI (`.github/workflows/rust.yml`) | push/PR: lint (fmt/clippy/check-deps/DCO), msrv 1.94, test matrix, gen-clean. No scheduled workflow. | Nightly bench is a new workflow (§3.6); PR CI stays bench-free except harness unit tests. |
| Local machine | No builds/tests/compilations by repo rule; all Rust verification on GitHub Actions. | Every "run it" below means CI or a cloud runner; the first bench landing is verified by push + `gh run watch`. |

**Non-goals for v0** (stated so they are not half-built): extraction
field-level F1 suite (Phase 3 gate, testing §6); render-path fidelity
(needs the adapter, §4); session/agent-ergonomics and soak-24h suites
(nightly/weekly concepts exist in testing §1, formally Phase 2+); paid
competitor APIs (banned by testing §3.3); any public-corpus scrape
(synthetic-first, §2.1); a `nyx bench` user subcommand (deferred, §1.1).

---

## 1. Runner shape

### 1.1 Decision: `bench/harness` Rust binary first; `nyx bench run` deferred

**v0 runner = a new workspace-member crate `bench/harness`** (package
`nyx-bench`, binary `nyx-bench`), added to the explicit `members` list
in the root `Cargo.toml`. `scripts/check-deps.py` gains one documented
entry — `nyx-bench` is a top-of-tree test surface, so it may depend on
`nyx-iface`, `nyx-extract`, `nyx-fetch`, `nyx-crawl`, `nyx-store`:

```python
"nyx-bench": {"nyx-iface", "nyx-extract", "nyx-fetch", "nyx-crawl", "nyx-store"},
```

Rationale:

- **Workspace member, not excluded, not nightly-only code.** PR CI
  (`cargo test --workspace`) then compiles the harness and runs its
  scorer/manifest/ledger unit tests on every PR (cheap, seconds). A
  nightly-only excluded crate rots silently between runs; a member
  breaks the PR build the moment an engine API changes — which is the
  point.
- **Not inside the shipped `nyx` binary.** Testing §3.1 says "harness
  in-repo (`bench/harness`, also `nyx bench run`)". Starting with the
  shipped-binary form would drag bench-only code (statistics,
  competitor orchestration, corpus tooling) into the release binary
  and force `nyx-cli` dependency edges to `nyx-crawl`/`nyx-store` for a
  feature no user runs. The harness library (scoring, results schema)
  is written so a later `nyx bench run` can be a thin clap shim over
  the same library once the crawl driver API stabilises; adding that
  shim is a v0.1 decision recorded at Phase 1 exit, not a v0 blocker.
  Public reproducibility in v0 = clone + `cargo run --release -p
  nyx-bench -- <suite>` (corpora are in-repo anyway) + the published
  run artefacts (§1.2). The deviation from §3.1's parenthetical is
  conscious and dated here.
- **Rust, not Python, for the core runner** (the competitor driver is
  the one Python piece, §3.5): the scorer and results writer must be
  the *same code path* for Nyx and competitor output, must link the
  engine libraries without a subprocess boundary, and must run under
  the pinned toolchain in existing CI. Python remains for the fixture
  server and fixture generator, matching the existing stdlib-only style
  of `bench/fixture-server/server.py`.

### 1.2 Inputs and outputs

CLI sketch (flags are the contract; exact clap wiring at implementation):

```
nyx-bench fidelity     --manifest bench/corpora/manifest.json --out <run-dir>
                       [--engine embedded|cli] [--exclude-held-out]
nyx-bench throughput   --duration-secs 600 --warmup-secs 30 --workers 8 --hosts 20
                       --mode embedded|cli-crawl --out <run-dir>
nyx-bench crawl        --pages 100000 --seed 20261214 --out <run-dir> [--kill-at <n>]
nyx-bench soak         --duration-secs 3600 --out <run-dir>
nyx-bench server-ceiling --requests 500 --out <run-dir>
nyx-bench competitor   crawl4ai --manifest ... --out <run-dir>   # §3.5
nyx-bench score        --produced <dir> --manifest ... --out <run-dir>  # offline re-score
nyx-bench all          --profile nightly|weekly|exit --out <run-dir>
```

Every suite writes one run directory `<run-id>/` where
`run-id = <UTC YYYYMMDDTHHMMSS>Z-<short-git-sha>-<suite>`:

| Artefact | Contents |
|---|---|
| `results.json` | Machine-readable record, schema `nyxbench-result-v1` (§1.5). The single source the gates read. |
| `methodology.md` | Generated from the same data: exact command lines (copy-paste reproducible), versions, host spec, corpus identity (manifest sha256, seed), scoring definition version, gate table, failure-taxonomy table, and the mandatory "what could make this unfair" section (testing §3.3). |
| `per-page.jsonl` | One line per corpus page: id, class, outcome taxonomy, score components, timings, byte counts. Enables paired Nyx-vs-competitor diffs without re-running. |
| `artefacts/` (opt-in `--keep-artefacts`, always on failure) | Produced markdown, golden markdown, and the competitor's raw markdown for failing pages. Needed to review regressions; bounded by keeping only failures + a `--keep-sample <n>` random sample of passes. |
| `samples.csv` (soak/throughput only) | Time-series RSS/FD/thread samples (§3.3/§3.4 discuss measurement). |

Publication path for v0: nightly runs upload the run directory as a CI
artefact (retention §3.6). `bench/results/` gains a `.gitignore` rule
(`bench/results/*` with `!bench/results/.gitkeep`) in the implementing
PR — run outputs must not churn the repo. The Phase 1 exit evidence is
the exception: the gate-passing run's `results.json` + `methodology.md`
are committed by hand under `bench/results/<run-id>/` (force-added past
the ignore rule) and linked from `PHASE1.md`, the same way S1 evidence
is recorded in `spike-s1-plan.md` today.

### 1.3 How the harness drives the engine — decision

| Mode | What it measures | Verdict |
|---|---|---|
| **Embedded library calls** (`nyx_extract::extract`, later the `nyx-crawl` driver API, in-process) | Extraction fidelity over exact snapshot bytes; crawl throughput bound to the engine itself. | **Primary for all gates.** Deterministic (fixed synthetic base URL, §3.2), no spawn overhead in timings, no port/private-grant ceremony for replay, and it is the only mode whose throughput number means "engine" rather than "process management". |
| **CLI subprocess** (`nyx scrape --json` per page; later one `nyx crawl` process per crawl) | The real user path: fetch + SSRF grants + robots + exit codes + JSON contract. | **Smoke suite only** for scrape (≈ 20 loopback pages, nightly, §4.1). Per-page process spawn would cap any pages/s figure far below the NFR-3 gate and measure spawn, not engine. One `nyx crawl` *process per crawl* is legitimate for the kill-9 suite (§3.4) — a crawl is one long-lived process by design, and it must be killable. |
| **HTTP against `nyx serve`** | REST surface behaviour. | **Rejected for v0.** The server surface is Phase 2; adding it now measures axum plumbing and imports auth/port flake into engine gates. Revisit with the agent-loop suite in Phase 2. |

Fidelity is therefore measured in two labelled variants and never
conflated in one number: `fidelity-replay` (embedded, bytes-in — the
blocking gate) and `fidelity-e2e` (CLI scrape over the fixture server —
smoke/reporting, catches fetch-path regressions the replay cannot).

### 1.4 Layout

```
bench/
  harness/                      # crate nyx-bench (workspace member)
    Cargo.toml                  # [[bin]] nyx-bench; deps per §1.1
    src/
      main.rs                   # clap surface (§1.2)
      manifest.rs               # corpus manifest + rights-ledger validation (§2.4)
      score.rs                  # fidelity scorer (§3.2) + unit vectors
      taxonomy.rs               # failure taxonomy (§1.5)
      results.rs                # results.json + methodology.md writers (§1.5)
      suites/
        fidelity.rs  throughput.rs  crawl.rs  soak.rs  ceiling.rs  competitor.rs
    competitors/
      crawl4ai/
        run_crawl4ai.py         # §3.5; stdout = per-page markdown files + meta.json
        requirements.txt        # exact pin, created per §3.5 procedure
    configs/
      fidelity-v0.json  throughput-v0.json  soak-v0.json   # published gate configs
  corpora/
    manifest.json  rights-ledger.json  baselines.json      # §2.2, §2.4, §3.6
    fixture-site/             # committed hand-authored classes (§2.2)
    golden/<page-id>.md       # hand/intent-authored references (§2.2)
    generate_fixture.py       # 100k generator (§2.3)
    fixture100k.expected.json # seed, counts, url-list sha256 (§2.3)
  fixture-server/server.py    # v1: dynamic routes, ephemeral port (§2.5)
  results/                    # gitignored except committed exit evidence (§1.2)
```

### 1.5 Results schema and failure taxonomy

`results.json` (v1) top-level fields — implementers add nothing to the
gate logic that is not visible here:

```jsonc
{
  "schema": "nyxbench-result-v1",
  "run_id": "…", "suite": "fidelity|throughput|crawl|soak|…",
  "started_at": "…Z", "duration_secs": 0.0,
  "git_sha": "…", "rustc": "…",            // toolchain that built the binary
  "engine":  { "name": "nyx", "version": "…", "mode": "embedded|cli|cli-crawl",
               "pipeline_version": "0.2.0-v0", "config_sha256": "…" },
  "competitor": null,                     // or {name, pinned_version, python, browser_build, config_sha256}
  "host": { "os": "…", "arch": "…", "runner_label": "ubuntu-latest",
            "cpu_model": "…|unknown", "cpu_count": 0, "ram_mb": 0, "kernel": "…" },
  "corpus": { "name": "…", "manifest_sha256": "…", "seed": 20261214,
              "page_count": 0, "class_counts": {"static-article": 0} },
  "measurement": { /* suite-specific: workers, hosts, warmup_secs, window_secs,
                      server_ceiling_pps, politeness_profile */ },
  "pages": [ /* → per-page.jsonl; summarised counts here */ ],
  "aggregates": { /* fidelity mean/per-class, p50/p95/p99, pps, rss slope… */ },
  "failure_taxonomy": { "ok": 0, "network": 0, "robots_block": 0, "target_block": 0,
                        "render_required": 0, "parse_failure": 0, "timeout": 0,
                        "ssrf_blocked": 0, "http_error": 0, "too_large": 0,
                        "too_many_redirects": 0, "invalid_url": 0,
                        "score_below_threshold": 0, "harness_error": 0 },
  "gates": [ { "criterion": "phase1-1|phase1-2|phase1-3|regression",
               "suite": "…", "threshold": "…", "observed": "…",
               "tier": "blocking|warning", "verdict": "pass|warn|fail|invalid" } ],
  "fairness_notes": ["…"],               // rendered into methodology.md verbatim
  "limitations": ["…"]
}
```

Taxonomy (testing §3.3 names the first six; the rest are bench-internal
explicitness, mapped deterministically):

- Execution failures are classified **before** scoring, in this
  precedence: `invalid_url` → `ssrf_blocked`/`robots_block` (from
  `nyx_fetch::FetchError` via the existing `scrape_error_code` mapping
  in `nyx-cli`) → `timeout` → `too_large`/`too_many_redirects` →
  `network`/`http_error` (status ≥ 400 not otherwise classified) →
  `target_block` (auth wall / 401 / login redirect detected by fixture
  expectation, §2.2) → `render_required` (page's manifest expectation
  is render, and the HTTP slice honestly reports it) → `parse_failure`
  (fetch succeeded, extraction produced empty markdown against a
  non-empty golden) → scored (`ok`, or `score_below_threshold` when a
  scored page's composite < 0.90 — a quality outcome, reported, not an
  execution failure) → `harness_error` (bench bug / corpus sha256
  mismatch / server unreachable: the run is *invalid*, §5).
- Competitor pages use the same taxonomy from their runner's exit
  behaviour. A competitor execution failure scores **0.0** and stays in
  the denominator — symmetric with Nyx (§3.5).

Exit codes of `nyx-bench`: `0` = no blocking gate failed (warnings
permitted, printed as `::warning::` annotations by CI), `1` = a
blocking gate failed, `2` = usage/config error, `3` = environment
invalid (e.g. server ceiling too low, corpus mismatch). CI treats `3`
per §5 (one retry, then warning-tier for timing suites, failure for
deterministic suites).

---

## 2. Corpora v0

### 2.1 Principle: synthetic and hand-authored only

Every v0 corpus byte is either hand-authored in this repo or produced
by the committed deterministic generator (§2.3). Nothing is scraped
from the public web, so no redistribution question arises in v0 and
robots is a *tested behaviour* (per-variant fixture origins, §2.2),
not a permission claim. This matches testing §1's fixture-server
cornerstone ("the majority of testing never touches the public
internet") and §3.1's politeness stance. A future public-docs corpus
would enter only through the ledger's hash/link-only mode (§2.4) after
a licence check — explicitly out of v0 scope.

### 2.2 Fixture-site growth: classes, counts, expectations

Manifest-driven: `bench/corpora/manifest.json` is the registry; the
server and the harness both read reality from it. Each entry:

```jsonc
{ "id": "product-003", "class": "product-jsonld", "path": "product/p3.html",
  "golden": "golden/product-003.md", "sha256": "…of the served bytes…",
  "expected": "scored|render_required|target_block|robots_block|ssrf_blocked",
  "render_required": false, "held_out": false,
  "boilerplate_markers": ["Free shipping over £50", "© Nyx Fixture Co"],
  "rights_ledger_id": "fixture-static-001" }
```

Site classes (testing §3.2 needs 12 classes / 300 pages for the full
suite; v0 stages to a Phase-1-appropriate subset and says so):

| # | Class | v0.0 (first nightly) | Phase 1 exit candidate | Notes |
|---|---|---|---|---|
| 1 | static-article | 10 | 10 | Article anatomy: nav/header/footer boilerplate, headings, lists, table, code block, inline links/images. The existing `index.html` becomes `static-article/home`. |
| 2 | docs | 6 | 10 | Deep heading hierarchy, TOC sidebar (boilerplate), code samples, next/prev links. |
| 3 | listing-template | 10 | 10 | Template-clustered listings: one skeleton, ~10 items differing in fields. Also feeds SimHash cluster checks (§3.4) at small scale. |
| 4 | product-jsonld | 6 | 10 | Visible product fields **and** JSON-LD `Product` block; golden = intended visible content (extraction-ladder fields are Phase 3's F1 suite, not v0). |
| 5 | pagination | 4 chains × 3 pages = 12 | 16 | `?page=N` + rel-prev/next; crawl-correctness input (§4). |
| 6 | spa-lazy-load | — (render) | 6 (render-required) | Generalises `js-app-1`: main content exists only post-script. In v0 HTTP suites `expected: render_required`. |
| 7 | infinite-scroll | — (render) | 4 (render-required) | `IntersectionObserver` appends items; classified render-required until the adapter lands. |
| 8 | auth-wall | 2 | 2 | 401 + login redirect with a form. `expected: target_block`; scored on taxonomy correctness. |
| 9 | hostile-redirects | 2 | 4 | 5-hop chain to a good page (scored at final URL); loop (taxonomy `too_many_redirects`); redirect 127.0.0.1 → 127.0.0.2 (different granted host in e2e → `ssrf_blocked` unless granted). |
| 10 | robots-variants | 2 origins | 4 origins | Separate fixture-server instances = separate origins (§2.5): permissive, `Disallow: /private/`, `Crawl-delay: 5`. `expected: robots_block` where disallowed. |
| 11 | hostile-content | 2 | 4 | Malformed/unclosed HTML; HTML served as `text/plain`; a server-generated oversized body (route, not a committed file) → `too_large`. |
| 12 | js-click (existing `js-app-2` pattern) | 1 | 2 | Interaction-gated content; `expected: render_required`. |

Counts: **v0.0 ≈ 47 manifest pages, 32 fidelity-scored** (classes
1–5, 9-good-chain), remainder expected-outcome pages. Exit candidate
adds render classes to scoring only when the render adapter exists
(§4). 300 pages remains the Phase 3 target; Phase 1 exit is judged on
the published interim corpus, named in every methodology file — no
silent extrapolation to "the web".

**Golden authorship rule (anti-circularity).** Golden markdown is
written from the fixture's *intent*, never by running Nyx and copying
the output: hand classes are authored alongside the HTML by a human;
generated classes' goldens are emitted by the generator from its data
records (§2.3) through a trivial writer that shares no code with
`nyx-extract`. Any golden change after first landing is a regeneration
PR with diff review (testing §2); a `pipeline_version` bump in
`nyx-extract` with unchanged goldens is fine, a golden change to match
new engine output without intent review is a process failure, flagged
at review.

**Held-out split.** 20 % of scored pages carry `"held_out": true`.
Headline aggregates report tuning-set and held-out means separately;
the criterion-1 gate (§3.5) must pass on the held-out mean too. In a
synthetic corpus this guards only against accidental hard-coding (the
pages are visible in-repo) — a genuinely external held-out corpus is a
Phase 3 concern (strategy-challenges A5); v0 must not claim otherwise.

### 2.3 The 100k-page fixture: generated, seeded, never committed as files

- **Generator:** `bench/corpora/generate_fixture.py`, stdlib-only, in
  the style of `server.py`. Own SplitMix64 PRNG (no `random` module,
  no `hash()` — PYTHONHASHSEED-proof, Python-version-proof byte
  identity). Inputs: `--seed 20261214 --pages 100000 --hosts 20`.
- **What it emits (to a temp dir in CI, never to git):** (a) a page
  manifest with per-page host/path/template-id/expected-sha256;
  (b) optionally the page files themselves (`--materialise`, local
  debugging only).
- **What is committed:** `fixture100k.expected.json` —
  `{seed, pages, hosts, url_list_sha256, reachable_count,
  reachable_sha256, per_host_counts_sha256}`. CI regenerates and
  asserts these hashes before any 100k suite starts; mismatch =
  `harness_error` (invalid run), never an engine verdict.
- **Serving strategy (decision): on-the-fly.** Fixture-server v1 gains
  a dynamic route `/gen/<host>/<n>` that renders page *n* from
  `(seed, host, n)` through the same pure template function the
  generator uses. Zero corpus storage, byte-identical by construction,
  and the link graph is analytic: host *h* page *n* links to a
  deterministic set (tree parent/children + seeded cross-links +
  pagination chain), so the reachable set is computable in the harness
  without trusting the crawler.
- **Storage sanity (why not files):** at a ~4–6 KiB mean page size,
  100k materialised files ≈ 400–600 MiB of writes per run plus inode
  pressure in CI temp dirs, and `SimpleHTTPRequestHandler` file-open
  latency becomes a throughput confound. On-the-fly rendering costs a
  small template render per request; §3.3's server-ceiling preflight
  measures exactly that cost and invalidates the run if the *server*,
  not the engine, is the bottleneck. If the 100k store-side check
  needs snapshots on disk, that is `nyx-store`'s own NFR-6 budget
  (< 15 GB incl. snapshots) — reported by the suite, not pre-created
  by the fixture.
- Page-shape mix in the generator: ~70 % ordinary template pages,
  ~20 % listing pages, ~10 % near-duplicate cluster members (identical
  template, 1 field changed — SimHash distance ≤ 3 expected, exercising
  `nyx-crawl` dedup semantics at scale in the crawl-correctness checks).

### 2.4 Rights ledger

`bench/corpora/rights-ledger.json`: one entry per artefact (page,
golden, generated corpus, competitor raw output retained in
artefacts). Required fields for every entry:

```jsonc
{ "id": "fixture-static-001",
  "artefact": "bench/corpora/fixture-site/static-article/home.html",
  "source_type": "hand-authored|synthetic-generated|scraped-with-permission|hash-only-ref",
  "origin": "in-repo fixture (authored for NyxBench)",
  "licence": "Apache-2.0 (project fixture)",
  "permission_basis": "project-authored; no third-party content",
  "captured_at": null,               // ISO date for captures; null for authored/generated
  "robots_status_at_capture": "n/a (own fixture server)",
  "redistribution": "allowed|hash-only|internal-only",
  "sha256": "…",                     // of artefact bytes, where bytes are committed
  "takedown": "open a GitHub issue titled [rights-ledger] <id>; maintainer removes artefact + golden + manifest row in one PR and re-issues fixture100k hashes if affected" }
```

Rules, executable in the harness manifest validator (unit-tested, runs
in PR CI via `cargo test`):

1. Every manifest page/golden id resolves to a ledger entry; missing
   entry, `redistribution != "allowed"` for committed bytes, or sha256
   mismatch fails validation (`harness_error`).
2. `hash-only` entries store `sha256` + origin URL, never bytes —
   reserved for any future non-synthetic corpus (not used in v0).
3. Robots-friendly is never recorded as a redistribution licence
   (testing §3.1.4 verbatim rule).
4. Takedown path is the `takedown` field above: issue → single removal
   PR (artefact, golden, manifest row, ledger entry tombstoned with
   `redistribution: "internal-only"` replaced by a removal note) →
   corpus hashes re-issued. Median handling target: one PR, no release
   needed; nightly baselines referencing the artefact are re-issued at
   the next baseline commit (§3.6).

v0 entries are all `hand-authored`/`synthetic-generated` with
`allowed` redistribution — the ledger starts boring on purpose, so the
machinery is proven before it is load-bearing.

### 2.5 Fixture-server v1 (small, targeted upgrade — no rewrite)

Keep stdlib-only `ThreadingHTTPServer`. Changes, each motivated by a
suite above:

1. **Ephemeral port by default:** bind `("127.0.0.1", 0)` when no port
   arg is given; print one machine-readable first line
   `NYX_FIXTURE_PORT=<n>` to stdout (stderr stays human logs), so the
   harness never guesses and parallel suites never collide (§5).
   Manual use keeps `--port` override. The legacy default 8741 remains
   only as the no-arg manual behaviour if trivially preserved —
   otherwise the change is announced in `bench/README.md`.
2. **`/__healthz`** route → `200 ok`, `Cache-Control: no-store`;
   readiness = poll this, not TCP-connect folklore.
3. **Dynamic routes:** `/gen/<host>/<n>` (§2.3), `/redir/<kind>`
   (chain/loop/cross-host), `/auth-wall`, `/hostile/<kind>` (oversized
   generated body, content-type lie). All pure functions of the path —
   bytes identical every run.
4. **No directory listing** (404 for `/` unless a fixture index exists):
   directory listings are filesystem-order-dependent.
5. **Deterministic headers:** `Cache-Control: no-store` on fixture
   paths (kills conditional-GET/304 variance between runs); suppress
   mtime-derived `Last-Modified` by serving dynamic routes only for
   generated content and documenting that committed static files may
   carry checkout-mtime headers (irrelevant to replay suites, which
   read bytes from disk, §1.3).
6. **HTTP/1.1 keep-alive** (`protocol_version = "HTTP/1.1"`, always
   `Content-Length`) so connection pooling — when `nyx-fetch` lands it —
   is measurable instead of being masked by close-per-request.
7. **Multi-origin by instance:** robots variants and the 20-host
   throughput layout (§3.3) come from multiple server processes (or
   loopback-alias binds, §3.3), each with its own document root —
   one server process = one origin, matching how robots actually works.

---

## 3. Metrics and gates as executable checks

Gate tiers used throughout: **blocking** (fails the nightly job and
the release gate), **warning** (visible annotation + methodology note,
needs human sign-off at release per testing §6), **invalid** (no
evidence either way — §5 retry rules). Every gate row in
`results.json` (§1.5) carries its tier; the workflow fails iff a
blocking gate is `fail` (or second-consecutive `invalid` on a
deterministic suite).

### 3.1 Gate map: Phase 1 exit criteria 1–3 → suites

| Criterion | Suite(s) | Pass threshold (executable) | Tier / cadence |
|---|---|---|---|
| **1. Fidelity ≥ Crawl4AI-OSS** (same corpus, pinned, methodology published) | `fidelity` (embedded replay, Nyx) nightly vs golden + baseline; `competitor` (Crawl4AI, §3.5) + paired `score` weekly and at exit | Nyx mean composite (§3.2) ≥ Crawl4AI mean composite on the identical scored set, **and** ≥ on the held-out subset, **and** no scored class's Nyx mean trails Crawl4AI's by > 0.10. Also: Nyx mean ≥ committed baseline (§3.6) — a drop > 0.02 is warning (sign-off), > 0.05 is blocking. | Blocking (deterministic). Nyx-only nightly; paired comparison weekly + exit. |
| **2a. Throughput ≥ 40 pps** (NFR-3: sustained 10 min, ≥ 20 hosts, 8 workers, bench host) | `throughput` (§3.3) | Exit: median of 3 windowed runs ≥ 40.0 pages/s **and** server-ceiling preflight ≥ 120 pps (else invalid). Nightly 60 s probe: < 40 warn; > 25 % below committed baseline median → blocking regression (§3.6). | Warning nightly (shared-runner noise, §5); blocking at exit/weekly-10 min. |
| **2b. Leak-free 1 h** | `soak` (§3.3) | Interim (until S5 sets the NFR-5 number): post-warmup RSS slope < 25 MB/h, last-10-min mean RSS ≤ first-10-min mean + 10 %, FD-count slope ≈ 0 (≤ +5/h drift). Thresholds are config-file values (§1.4 `soak-v0.json`), not constants buried in code. | Warning until S5 lands the numeric NFR-5 target, then blocking. Weekly + exit. |
| **3a. 100k crawl completes** | `crawl` (§3.4) | Dataset contains exactly the generator's reachable set: `count == reachable_count` from `fixture100k.expected.json`, every url_key distinct, store `integrity_check == ok`, DB size reported vs NFR-6 < 15 GB. | Blocking. Weekly + exit (not nightly — runtime, §3.6). |
| **3b. kill-9 resume, zero duplicates** | `crawl --kill-at` (§3.4) | After SIGKILL at a deterministic item count and restart: final set == reachable set exactly (no loss **and** no duplicates — the completeness half S1's PK cannot prove), resume completes within deadline, lease reclaim bounded (§3.4). | Blocking. 2k-page variant nightly; 100k variant weekly + exit. |

### 3.2 Fidelity scoring (concrete, versioned scorer `v1`)

Normalisation (applied identically to golden, Nyx output, competitor
output — this is the single shared code path of §1.1):

1. Unicode NFC; CRLF/CR → LF; per-line trailing whitespace trimmed.
2. Runs of ≥ 3 blank lines → one blank line; document trimmed.
3. Origin stripping (e2e/score modes only): replace the run's fixture
   origin prefix (`http://127.0.0.1:<port>` etc.) with `{ORIGIN}` so
   ephemeral ports cannot move scores. Replay mode passes the fixed
   synthetic base `https://fixture.nyx.test/` to both engine and
   golden expectations, so no stripping is needed there.
4. No other rewriting. In particular **no** link-target canonicalisation
   beyond step 3 — if an engine emits tracking parameters or wrong
   relative resolution, that is scored, not forgiven.

Per-page composite `fidelity ∈ [0,1]`:

```
fidelity = 0.50 · token_edit_similarity
         + 0.20 · heading_f1
         + 0.20 · link_f1
         + 0.10 · table_cell_f1        (weights renormalised over present components)
```

- **token_edit_similarity** = `1 − lev(tokens_golden, tokens_produced) / max(len_g, len_p)`,
  tokens = whitespace-split. Word-level (not char-level) Levenshtein:
  O(n·m) over ~10³-token pages is ~10⁶ cells — trivial in Rust, and
  robust to insignificant whitespace choices an honest renderer may
  differ on. Char-level edit distance is explicitly rejected for v0:
  quadratic in bytes on 10–50 KiB pages for no discriminating gain.
- **heading_f1**: F1 over the ordered heading multiset of
  `(level, normalised-text)` pairs (normalised = lowercase, collapsed
  whitespace). Catches hierarchy destruction token similarity forgives.
- **link_f1**: F1 over the set of `(link-text, href)` pairs extracted
  from the markdown (`[text](href)`), href after step-3 stripping.
- **table_cell_f1**: F1 over pipe-table cell strings; `n/a` (weight
  redistributed proportionally) when neither side has a table.
- **boilerplate_leakage** (reported per page, **not** in composite):
  fraction of produced tokens belonging to the page's manifest
  `boilerplate_markers` set. Gate-relevant: any scored page with
  leakage > 0 in classes 1–5 is listed in methodology and counts
  toward a per-class warning — boilerplate retention is the classic
  silent quality failure a mean can hide.

Aggregates: overall mean, per-class means, tuning vs held-out means,
% pages ≥ 0.90, paired win/loss vs competitor (§3.5). Scorer unit
vectors (identical = 1.0; inserted boilerplate paragraph; heading
level flip; dropped table; link-target corruption) land with the
scorer — the scoring definition itself is tests-first, and the scorer
version (`fidelity-scorer-v1`) is stamped into every results file. A
scorer change requires re-scoring the baseline artefacts, never a
silent edit.

### 3.3 Throughput protocol and leak check

**Definition.** `pages/s = completed_pages / measured_window_secs`
where *completed* = fetched 2xx + extracted + taxonomy `ok` (failures
counted separately, never in the numerator — inflating throughput by
failing fast is the oldest bench trick there is). Window excludes
warmup; per-page latency excludes queue wait (recorded separately).

**Protocol.**

1. **Corpus/hosts.** Generated fixture (§2.3) served on-the-fly.
   ≥ 20 hosts/engine-origins: on Linux the harness binds loopback
   aliases `127.0.0.1`…`127.0.0.20` (the whole /8 is local; no sudo
   needed to bind) — one fixture-server instance (or one instance with
   host-based routing) per alias. GH `ubuntu-latest` supports this;
   macOS/Windows cells are labelled unsupported for this suite in v0
   (nightly runs Linux-only for throughput, stated in methodology).
   Each alias host gets its own `PrivateHostGrant` (host string +
   reason `"hermetic NyxBench fixture"`, §10 `net:private` machinery —
   the bench exercises the real grant path rather than bypassing SSRF).
2. **Politeness profile (published, engine-bound).** Per testing §3.2
   the throughput claim is *engine-bound*, reported separately from
   politeness-bound public runs. Against our own consenting fixture,
   robots is still honoured (Allow-all root), but the per-host delay
   floor is set to 0 ms in the bench profile (`throughput-v0.json`):
   with a 1 s/host floor, 20 hosts cap at ~20 pps by construction and
   the suite would measure the politeness knob, not the engine. The
   profile is stamped into results and methodology next to the number;
   production-default politeness behaviour is covered by unit tests
   and the robots-variant classes, not by this gate.
3. **Workers** = 8 concurrent fetchers (NFR-3), driving the crawl
   driver API (§4.2) — not `scrape_url` (§0).
4. **Warmup** 30 s or 2 000 pages (whichever first), discarded:
   connection pools, robots cache, OS page cache for templates.
5. **Window:** nightly probe 60 s (trend/warning); weekly + exit
   600 s sustained (NFR-3's "sustained for 10 min"), verdict on the
   full window, with per-10 s pps buckets recorded to expose decay
   (a leaking engine often shows up as throughput decay first).
6. **Server-ceiling preflight:** 500 raw keep-alive GETs against the
   fixture server from the harness itself, before the engine starts.
   Ceiling < 120 pps (3 × the gate) → suite verdict `invalid`
   (§5) — the fixture, not Nyx, would be the bottleneck.
7. **Host spec recording** (in every results file): runner label,
   `uname -srm`, CPU model + count (`/proc/cpuinfo` on Linux, else
   `unknown`), RAM (`/proc/meminfo`), rustc version, binary sha256,
   git sha, fixture-server version. GH-hosted runners are shared and
   variable: the methodology must print "shared CI runner" plainly,
   and the exit claim rests on median-of-3 (§3.1), not one lucky run.
   If a labelled self-hosted `nyx-bench` runner ever exists, the
   workflow prefers it and the recorded label changes — the suites do
   not otherwise change.
8. **Latencies/RSS:** per-page duration p50/p95/p99, MB RSS per page
   (sampled RSS ÷ concurrent pages — reported, not gated in v0),
   cold-start time of the driver process.

**Leak check (`soak`, 1 h).** Continuous crawl over the generated
fixture (cyclic seeds across the 20 hosts so the corpus never exhausts
or politeness-throttles). Sampled every 10 s from the driver process:
RSS (`/proc/<pid>/status VmRSS`, Linux), FD count (`/proc/<pid>/fd`),
thread count, cumulative pages, store DB bytes. Verdict inputs:
post-warmup (first 5 min discarded) linear-regression RSS slope;
last-10-min mean minus first-10-min mean; FD slope; DB bytes/page vs
NFR-6 trajectory. Pass = thresholds in §3.1 (config-published, S5-
provisional). The `samples.csv` artefact is the evidence — a verdict
without the curve is not accepted at exit review. macOS/Windows RSS
sampling is out of v0 (Linux-only suite, labelled).

### 3.4 Crawl correctness, 100k completion, and kill-9 resume

Two scales, same code path (`nyx-bench crawl`):

- **Nightly `crawl-resume-2k`:** 2 000-page generated graph, kill at
  exactly 500 dataset items.
- **Weekly/exit `crawl-100k`:** full seed from §2.3; kill variant at
  30 000 items (≈ 30 %, mid-crawl by count, not by wall-clock — time-
  based kills are irreproducible).

Procedure (S1 pattern, extended per the QA caveat in §0):

1. Spawn the **real `nyx` crawl process** (CLI subprocess mode, one
   process for the whole crawl, §1.3) against a temp store + the
   generated fixture seeds, with the bench grants (§3.3).
2. Poll the store read-only until dataset count ≥ kill threshold
   (deadline-bounded, S1's 60 s/120 s pattern scaled: deadline =
   threshold ÷ expected-rate × 10, config-published).
3. `Child::kill()` (SIGKILL on Unix; suite is `cfg(unix)` in v0 —
   Windows `TerminateProcess` semantics differ, cf. the S1 QA review;
   the Windows cell stays experimental per roadmap criterion 4 and is
   not silently claimed here). Reap. Assert store `integrity_check`
   ok; record counts/taxonomy at kill.
4. Restart the identical command (same store path, same job/dataset
   identity — the driver's resume contract, §4.2). Poll to the
   generator's `reachable_count` with deadline.
5. **Assertions:** (a) total rows == distinct `url_key` == reachable
   count — completeness *and* uniqueness, closing the S1 structural
   caveat; (b) set equality against the generator's reachable-set
   sha256 (stronger than a count: no substituted pages); (c) frontier
   empty / job terminal state; (d) resume wall-time within
   lease-TTL + margin of a no-kill control run's remaining-work time
   (lease reclaim is bounded, not instant — S1 constants apply);
   (e) fetch-attempt count from job events, if the driver records it,
   shows re-fetch ≤ in-flight-at-kill bound (no restart-from-zero).
6. Near-duplicate cluster pages (§2.3) additionally assert SimHash
   behaviour: cluster members' pairwise Hamming distance ≤ 3 via
   `nyx-crawl::simhash_of_text` over extracted text — dedup *correctness*
   evidence, not just completion.

### 3.5 Criterion 1: Crawl4AI-OSS comparison protocol

Rules of engagement are testing §3.3's; the executable form:

- **Pinning procedure (no version quoted in this plan).** At
  implementation time: resolve the current stable Crawl4AI OSS release
  from PyPI (primary source, date-stamped in the PR), write the exact
  version to `bench/harness/competitors/crawl4ai/requirements.txt`
  with `--require-hashes` if the release publishes hashes (else exact
  `==` pin + recorded `pip freeze` in every run's artefact — never a
  floating `>=`). Its browser is installed by the package's own setup
  in the CI venv; the Playwright/Chromium build string is recorded in
  results. A pin bump is a deliberate PR that re-runs the comparison
  and shows the paired diff — CI never floats to latest.
- **Same corpus, same bytes.** Identical manifest ids; identical
  served bytes (fixture sha256 asserted on the Nyx side, §2.2; the
  competitor consumes the same fixture-server URLs from the same
  server class). No page is excluded for either side after the fact.
- **Fair configuration, published.** Competitor: documented defaults,
  deviating only where the harness physically requires it (headless,
  loopback target, no proxy, fresh temp browser profile per run) —
  every deviation listed in `fairness_notes`. Nyx: production defaults
  (`only_main_content=true`, `render=never` for the HTTP scored set).
  Neither side is tuned per-page; config files are committed
  (`configs/`) and hashed into results.
- **What is compared:** markdown only, through the one scorer (§3.2),
  on the HTTP-scored classes (1–5 + good-chain). Render-required
  classes are **excluded from criterion 1 in v0** (Nyx has no render
  adapter yet; Crawl4AI's browser default would make it a
  browser-vs-no-browser comparison, which proves nothing about
  extraction fidelity). When the adapter lands, a separate
  render-subset comparison (both browser-driven) is added as its own
  reported table — never silently merged into the HTTP mean.
- **Pairing and verdict:** per-page paired scores published in
  `per-page.jsonl` (both sides); verdict per §3.1 (overall mean,
  held-out mean, per-class guard). Execution failures score 0.0
  symmetrically (§1.5). Runs are sequential on the same host (never
  parallel against each other for CPU).
- **Cadence/licence:** weekly job + exit run (§3.6), not nightly
  (browser install cost). Crawl4AI OSS is Apache-2.0 (planning
  §3.3's comparator set); its raw outputs on *our synthetic* fixture
  carry no third-party rights issue and are retained in artefacts
  under ledger ids. Paid tiers/APIs are never used.

### 3.6 CI wiring (nightly sketch)

New `.github/workflows/bench.yml`. PR CI is untouched (harness unit
tests ride `cargo test --workspace` in `rust.yml`).

```yaml
name: NyxBench
on:
  schedule:
    - cron: "17 3 * * *"          # nightly 03:17 UTC (off-peak minute)
  workflow_dispatch:
    inputs:
      profile: {type: choice, options: [nightly, weekly, exit], default: nightly}
permissions: {contents: read}
concurrency: {group: "bench-${{ inputs.profile }}", cancel-in-progress: false}
# never cancel a soak/exit run silently; queue instead

jobs:
  bench-nightly:                    # profile nightly|weekly|exit via inputs/profile
    runs-on: ubuntu-latest          # labelled bench host when one exists (§3.3)
    timeout-minutes: 90            # weekly/exit: 240 (dispatch-selected job timeout is static;
                                   # suites carry internal watchdogs well below this)
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-python@v5
        with: {python-version: "3.12"}     # fixture server + generator
      - name: Build bench + engine (release, locked)
        run: cargo build --release --locked -p nyx-bench -p nyx-cli
      - name: Generate 100k fixture manifest (2k subset for nightly profile)
        run: python3 bench/corpora/generate_fixture.py --seed 20261214 …
      - name: Run suites (harness enforces internal timeouts per suite)
        run: |
          ./target/release/nyx-bench all --profile "$PROFILE" --out bench/results/run
          # exit 1 iff a blocking gate failed (§1.5)
      - name: Publish methodology to the run summary
        if: always()
        run: cat bench/results/run/methodology.md >> "$GITHUB_STEP_SUMMARY"
      - uses: actions/upload-artifact@v4
        if: always()
        with:
          name: nyxbench-${{ github.run_id }}
          path: bench/results/run/
          retention-days: 30        # exit-profile runs: re-uploaded/kept 90 by hand (§1.2)
  bench-competitor:                 # weekly (schedule-gated) + dispatch only
    if: github.event_name == 'workflow_dispatch' || …
    timeout-minutes: 120
    steps:                          # … checkout, python 3.12, venv from pinned
                                    # requirements.txt, browser install, then:
      - run: ./target/release/nyx-bench competitor crawl4ai --manifest … --out …
      - run: ./target/release/nyx-bench score --produced …   # paired verdict (§3.5)
      - uses: actions/upload-artifact@v4 (retention 30)
```

Notes for the implementer:

- The weekly/exit profile (10-min throughput, 100k crawl + kill,
  1 h soak) cannot fit a 90 min nightly with the competitor job —
  hence separate jobs/profiles and `timeout-minutes` headroom; the
  harness's own per-suite watchdogs always fire first, so a hung
  driver becomes a taxonomy failure, not a 6 h CI burn.
- `contents: read` — CI never commits. Baselines (§3.1) live in
  `bench/corpora/baselines.json` and are updated only by a maintainer
  PR copying numbers from an artefact (fidelity means per class,
  throughput median, date, git sha, run id). Nightly reads the
  committed baseline for regression warnings (§3.1, §5); it never
  writes one.
- Re-running a failed nightly is a dispatch with the same profile;
  `cancel-in-progress: false` prevents two bench jobs from racing
  the same runner minute.

---

## 4. Sequencing: now vs driver vs render

### 4.1 Buildable now (no dependency on the in-flight backend batch)

**Slice 1 — the useful first nightly (one PR-sized batch):**

1. `nyx-bench` crate skeleton + `check-deps.py` entry + root `members`
   addition (§1.1); `taxonomy.rs`, `results.rs` (schema §1.5,
   methodology writer), `manifest.rs` with ledger validation (§2.4)
   and its unit tests.
2. `score.rs` — scorer v1 (§3.2) with unit vectors.
3. `fidelity` suite (embedded replay): reads manifest, feeds fixture
   bytes to `nyx_extract::extract` with base `https://fixture.nyx.test/`,
   scores vs goldens, writes §1.2 artefacts, gate = §3.1 regression
   row (blocking once baseline exists; first run *sets* the baseline
   by maintainer PR, and until then the suite is report-only — a
   baseline-less blocking gate would fail on its own first run).
4. Manifest + ledger + goldens for v0.0 classes 1–5, 8–11 (≈ 47
   pages, §2.2) under `fixture-site/`; the Phase 0 toy golden/test
   stays untouched in PR CI.
5. Fixture-server v1 (§2.5 items 1–5; keep-alive item 6 included —
   it is three lines) + `server-ceiling` suite: proves today, with no
   engine dependency, whether the fixture can even sustain 3 × 40 pps.
   If it cannot, that is found in week one, not at exit review.
6. CLI scrape-smoke suite (≈ 20 loopback pages through `nyx scrape
   --json` with bench grants, taxonomy assertions) — exercises the
   real fetch path nightly at trivial cost.
7. `generate_fixture.py` + `fixture100k.expected.json` (§2.3) with the
   2k nightly subset wired; 100k generation is validated (hashes) in
   CI even before any suite crawls it.
8. `bench.yml` nightly job (§3.6) running: build → fixture gen →
   fidelity (blocking vs baseline) → scrape-smoke (blocking on
   taxonomy) → server-ceiling (warning) → artifact + summary.

Slice 1 nightly contains **no placeholder suites**: throughput/crawl/
soak/competitor are simply absent until their dependencies land, and
`PHASE1.md`'s "NyxBench v0 nightly" line is updated to name exactly
what the nightly runs at each stage. A green nightly that silently
skips the hard criteria is worse than an honest partial nightly.

### 4.2 Needs the crawl driver (backend batch in flight)

Suites: `throughput` (§3.3), `crawl`/`crawl --kill-at` (§3.4),
`soak` (§3.3), crawl-correctness on pagination/listing graph.
**Driver contract the bench requires** (to be confirmed against the
backend batch; if the batch lands a different shape, this section is
amended in the same PR that lands the driver):

- Library entry (for embedded throughput): something like
  `nyx_crawl::crawl(config) -> handle` with config carrying seeds,
  worker count, per-host grants, politeness profile (incl. the §3.3
  zero-floor bench profile), store path + dataset/job identity
  (resumable), max-pages/deadline; progress via a stats snapshot or
  event channel {completed, taxonomy counts, per-page durations};
  cooperative cancellation for harness teardown.
- CLI parity (for kill-9): `nyx crawl <seeds> --store <path>
  --dataset <name> [--max-pages] [--allow-private-host …]` as one
  long-lived process whose restart with identical arguments resumes
  the same job (frontier-from-store). Today's stub prints a request
  and exits — the bench must not be written against the stub.
- Store read access for assertions: dataset count/distinct/get-by-key
  + `integrity_check` (the S1 store surface already exposes the
  pattern).
- If only the CLI lands first, embedded throughput falls back to
  one-process-per-crawl CLI mode (valid per §1.3) and the harness
  records `mode: cli-crawl` — the gate definition is unchanged.

### 4.3 Needs the render adapter (capability-off today)

Suites: render-required classes 6, 7, 12 scoring; render-subset
competitor comparison (§3.5); S4 settle-threshold measurements feed
in later. Until then those pages run in fidelity suites as
expected-outcome (`render_required`) rows only. The bench must not
report a render-page HTTP score as an engine failure, nor hide the
pages: they are counted, classified, and published every run.

### 4.4 Suggested order after Slice 1

| Step | Lands | Unblocks |
|---|---|---|
| 2 | `throughput` 60 s probe + `crawl-resume-2k` (blocking, counts-only) | Criterion 3 at small scale; first pps trend line. |
| 3 | `competitor crawl4ai` + paired `score` (weekly job) | Criterion 1's comparison half. |
| 4 | `crawl-100k` + kill-at-30k (weekly) | Criterion 3 at exit scale. |
| 5 | `throughput` 600 s + `soak-1h` (weekly/exit) | Criterion 2 at exit scale. |
| 6 | Render-subset suites | Post-adapter; criterion 5-adjacent evidence. |

---

## 5. Risks and flake controls

| Risk | Control (specific, owned above) |
|---|---|
| **Fixture-server bytes drift** (mtime headers, directory order, template edits) silently moves scores or throughput. | Replay suites read bytes from disk, never from the server (§1.3) — server flake cannot move the blocking fidelity gate. E2E suites assert per-page sha256 against the manifest (§2.2); mismatch = `harness_error`/invalid run, not an engine verdict. Server v1 (§2.5) removes listing variance and conditional-GET variance. Golden changes are review-gated (§2.2). |
| **Port allocation collisions** in CI (fixed 8741, parallel suites). | Ephemeral port 0 + `NYX_FIXTURE_PORT=` line + `/__healthz` poll (§2.5). The harness owns child processes (spawn, readiness, SIGTERM-teardown in a Drop guard); no suite hardcodes a port except manual server use. |
| **40 pps gate on shared runners is noise-dominated.** | Tiered verdicts (§3.1): nightly 60 s probe is warning-tier for the absolute bar, blocking only for a > 25 % drop vs the committed baseline median (a real regression signature, not runner weather). The exit claim needs median-of-3 × 600 s. Server-ceiling preflight (§3.3) converts "fixture too slow" from a false engine failure into an explicit `invalid`. Warmup discarded; per-10 s buckets expose decay. Warnings are annotations + methodology rows — visible, never silent; release sign-off must disposition them (testing §6's > 2 % perf-regression sign-off rule). |
| **Fixture server itself caps throughput** (stdlib Python, thread-per-connection). | Measured before gating (§3.3 step 6); keep-alive (§2.5.6); on-the-fly templates are deliberately cheap. If the ceiling check fails repeatedly, the fix is a faster fixture path (e.g. server-side template caching) — filed as fixture work, not absorbed as engine tolerance. |
| **Generator nondeterminism across environments.** | Own SplitMix64, no `hash()`, sorted iteration, LF/UTF-8 (§2.3); expected-hash assertion (`fixture100k.expected.json`) gates every run — drift is caught as invalid before any engine number is produced. Python pinned to 3.12 in CI (already the `gen` job's version). |
| **Golden overfitting / tuning to the corpus.** | Intent-authored goldens (§2.2), held-out split with its own gate (§3.1/§3.5), boilerplate-leakage reporting that a mean alone would hide (§3.2). v0 does not claim external validity (stated §2.2). |
| **Competitor install drift or failure** masquerades as a Nyx pass/fail. | Exact pin + recorded freeze (§3.5); `competitor_unavailable` is a distinct verdict — criterion 1 is then *unproven*, blocking at exit, never passed by default. Weekly cadence keeps browser-install breakage visible within days. |
| **Kill semantics differ by OS.** | Resume suite Unix-only in v0 (§3.4); Windows cell experimental per roadmap. `Child::kill()` is SIGKILL on Unix, `TerminateProcess` on Windows (S1 QA review) — the plan does not pretend otherwise. |
| **RSS sampling is Linux-only.** | Soak suite labelled Linux-only (§3.3); other OSes report `unsupported` in methodology rather than a fabricated curve. |
| **100k run cost** (time, temp disk, store size) destabilises nightly. | 100k is weekly/exit only; nightly uses the 2k profile with identical code paths (§3.4). On-the-fly fixture serving avoids ~0.5 GB of generated files per run (§2.3); store size is *measured against NFR-6*, cleaned with the temp dir. |
| **Harness bit-rot between runs.** | Workspace-member crate built by PR CI (§1.1); scorer/manifest/ledger unit tests in `cargo test --workspace`. The bench binary is also built in the nightly job from the same lockfile (`--locked`). |
| **A red nightly everyone ignores.** | Blocking deterministic gates (fidelity, resume counts, ledger) fail the job; warning-tier items (throughput probe, soak-until-S5, ceiling) annotate visibly and must be dispositioned at release. `invalid` on a deterministic suite fails after one CI retry; on timing suites it warns — flake is absorbed by tiering, not by retries-until-green. |

---

## 6. Implementation checklist (for the Slice 1 PR)

- [ ] Root `Cargo.toml`: add `bench/harness` to `members`; `scripts/check-deps.py`: add the §1.1 edge with its comment.
- [ ] `bench/harness` crate: `main.rs` clap surface (§1.2), `taxonomy.rs`, `results.rs`, `manifest.rs` + ledger validation (§2.4), `score.rs` + unit vectors (§3.2), suites `fidelity`, `server-ceiling`, `scrape-smoke`; configs under `configs/`.
- [ ] `bench/corpora/manifest.json`, `rights-ledger.json`, `baselines.json` (initially `null` baselines, filled by the first-nightly PR), fixture classes + goldens per §2.2 v0.0 counts, `generate_fixture.py` (SplitMix64) + `fixture100k.expected.json`.
- [ ] `bench/fixture-server/server.py` v1 (§2.5) + `bench/README.md` update (port behaviour, suite list, how to run one suite).
- [ ] `.gitignore`: `bench/results/*` + `!bench/results/.gitkeep`.
- [ ] `.github/workflows/bench.yml` (§3.6): nightly job live, competitor/soak jobs stubbed **absent** (added in steps 3/5 of §4.4, not as dead YAML).
- [ ] `docs/phase1/PHASE1.md` run-log entry naming exactly which suites the nightly runs post-Slice-1, with the run link.
- [ ] Verify by push + `gh run watch` (no local cargo): Rust PR jobs green incl. harness tests; first bench nightly green or honestly red with artefacts inspected.

**Open question for the backend batch** (does not block Slice 1):
the crawl driver API shape in §4.2 — library handle vs CLI-only, and
whether per-page durations/job events are exposed for §3.4 assertion
(e). The bench plan is written so either answer works; the step-2 PR
records the decision.
