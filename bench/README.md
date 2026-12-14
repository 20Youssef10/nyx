# NyxBench (bench/)

Public benchmark corpora and harness (testing-and-benchmarks.md). Phase 0
ships only the foundations: the fixture site (`corpora/fixture-site/`, a
static page plus two JS apps and a permissive robots.txt), the stdlib
fixture server (`fixture-server/server.py`), and the first golden pair
(`corpora/golden/toy_title.golden.txt`, exercised by
`crates/nyx-extract/tests/golden_toy.rs`).

Every corpus page must carry a rights-ledger entry (source permission,
redistribution licence, capture date, robots status) before it lands —
robots-friendly is not a redistribution licence. Phase 1 grows this into
the nightly NyxBench gates (markdown fidelity, throughput floors).

## v0 slice 1 (14 Dec 2026)

- Harness crate `harness/` (`nyx-bench`, workspace member): manifest +
  rights-ledger validation, fidelity scorer v1, failure taxonomy,
  `fidelity` (embedded replay vs goldens + committed baseline gate) and
  `scrape-smoke` (CLI subprocess) suites. Throughput/100k/soak/competitor
  suites are later slices (bench-v0-plan §4.4) and are absent on purpose.
- Corpus: `corpora/manifest.json` — **16 pages: 14 scored** (static-article
  ×3, docs ×3, listing-template ×3, product-jsonld ×2, pagination ×3)
  **+ 2 render-required** (the Phase 0 JS apps). Goldens in
  `corpora/golden/` are intent-authored references, never extractor
  snapshots. `baselines.json` is populated from the first fidelity run
  (49272082702, all means 1.0) and the regression gate is armed and
  passing (49272921198) — see the notes in that file for the
  skeleton-corpus caveat.
- Fixture server v1 (`fixture-server/server.py`): ephemeral port with a
  `NYX_FIXTURE_PORT=<n>` stdout line, HTTP/1.1 keep-alive, no directory
  listing, `/__healthz`, deterministic dynamic routes (`/gen/<host>/<n>`
  SplitMix64 pages, redirect chain/loop, auth wall, hostile routes,
  robots modes). Usage:
  `python3 bench/fixture-server/server.py [--robots-mode MODE]`.
- Nightly: `.github/workflows/bench.yml` (03:17 UTC + dispatch) runs
  fidelity-replay (blocking vs baseline) and scrape-smoke (blocking
  taxonomy); artefacts retained 30 days, methodology appended to the
  step summary. PR CI compiles/tests the harness via the workspace.

**Not yet delivered (declared, plan §4.4 later slices):** the
`server-ceiling` suite (≥120 pps preflight, §3.3 step 6) and the 100k
generator (`corpora/generate_fixture.py` + `fixture100k.expected.json`)
do not exist yet — the `/gen/<host>/<n>` serving routes are in place,
but reachable-set hash validation lands with the crawl suites.
Throughput, crawl-100k/kill-9, soak and competitor suites are likewise
absent until their slices land; the nightly above is exactly
fidelity-replay + scrape-smoke and nothing more.
