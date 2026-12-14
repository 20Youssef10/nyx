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
  `fidelity` (embedded replay vs goldens + committed baseline gate),
  `scrape-smoke` (CLI subprocess), `crawl100k` (real `nyx crawl`
  subprocess over the generated fixture, optional kill-at SIGKILL +
  identical restart, set-hash vs `fixture100k.expected.json`),
  `throughput` (in-process driver, duration window, median of reps;
  warning-tier probe by default, `--exit-mode` blocking),
  `soak` (repeated crawl-lite, RSS slope verdict, `samples.jsonl`;
  dispatch-only) and `compete` (paired Nyx-vs-competitor scoring over
  a competitor JSONL). Suites 3–6 landed in Batch C1 (14 Dec 2026).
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
- Nightly/weekly: `.github/workflows/bench.yml` — nightly 03:17 UTC
  runs fidelity-replay (blocking), scrape-smoke (blocking) and
  throughput-nightly (60s probe + 30s warmup, warning tier);
  Sun 06:17 UTC runs crawl100k-weekly (real 100000 pages, kill-at
  50000, 120-minute job timeout); Sun 07:17 UTC + dispatch runs the
  competitor job (pinned Crawl4AI 0.9.6). Artefacts retained 30 days,
  methodology appended to the step summary, per-job non-cancelling
  concurrency. PR CI compiles/tests the harness via the workspace.
  Heavy exit-evidence runs are Batch C2 (after review), not C1.
- Generated corpus (Batch C1): ONE shared model implementation in
  `fixture-server/genmodel.py` (SplitMix64, seed 20261214) imported by
  both the server `/gen/<host>/<n>` routes (`--pages/--hosts` shape,
  default 100000/20) and `fixture-server/generate_fixture.py`, which
  emits hashes only — `corpora/fixture100k.expected.json`
  (`url_set_sha256` bb00d6e0…, `content_root_hash` 01862527…).
  Reachability: seeds `(h,0)` + per-host `i→i+1` chain reaches every
  page by induction; deterministic cross-host jumps are shortcuts.
- Competitor runner: `competitors/crawl4ai_run.py` +
  `competitors/requirements.txt` (exact pin `crawl4ai==0.9.6`, probed
  PyPI 2026-12-14; header docstring carries install/run instructions
  incl. the one-time `crawl4ai-setup` browser install).
- Platform cells (`.github/workflows/rust.yml` `test-platform`,
  weekly/dispatch): linux-x86_64, linux-arm64 (`ubuntu-24.04-arm`),
  macos-arm64 (`macos-latest`), macos-x86_64 (`macos-15-intel` — a
  real executed Intel leg; GitHub still offers Intel macOS runners
  per its hosted-runner reference, fetched 2026-12-14) and
  windows-x86_64, each with an executed scrape-smoke and
  checkout→scrape timing in the job summary. `wsl2-smoke` is a
  dispatch-only probe that fails loudly (`WSL2-DISTRO-ABSENT`) when
  no distro exists on the runner.

**Still deferred (declared):** the `server-ceiling` preflight suite
(≥120 pps fixture-ceiling probe, plan §3.3 step 6) is not implemented
— the throughput suite records this as a limitation. Soak has no
schedule yet (dispatch-only; the C2 exit workflow owns it). The
heavy evidence runs themselves (100k weekly result, 3×600s exit
throughput, 1h soak, competitor pairing at exit scale) are C2.
