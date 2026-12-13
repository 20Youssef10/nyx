# Nyx — Phase 1 execution tracker

> Phase 1 = Core engine (`docs/planning/06-delivery/roadmap.md`): "the best
> local URL→Markdown and site-crawler that exists". Entry gates are the
> spikes: **S1** (storage/execution ownership) and **S3** (CDP capability
> inventory + profile model) must exit before engine work builds on them.
> Strategy note (strategy-challenges, adopted as direction): Phase 1 ships
> as a **public 0.1** learning instrument — flipping this repo public is
> gated on the trademark clearance + Docker org registration in
> `docs/phase0/publishing-names.md`.

## Entry spikes (hard gates)

| Spike | Plan | Exit evidence required |
|---|---|---|
| S1 Storage/execution | [`spike-s1-plan.md`](spike-s1-plan.md) | `serve`+stdio+CLI on one DB under `kill -9`: zero double-fired schedules, zero duplicate dataset items, bounded `SQLITE_BUSY` |
| S3 CDP capability/profile | [`spike-s3-inventory.md`](spike-s3-inventory.md) | Capability inventory executed against a real pinned Chromium in CI; profile mechanism decided; live-view screencast ack flow proven |

S4 (render settle thresholds) and S5 (memory profile → NFR-5 target) run
*inside* Phase 1 per roadmap exit criteria 5.

## Exit criteria (roadmap Phase 1, measurable)

1. Golden corpus fidelity ≥ Crawl4AI's OSS output on the same corpus
   (both pinned versions, methodology published).
2. Throughput ≥ 40 pages/s HTTP-path on the bench host (NFR-3), leak-free 1h run.
3. 100k-page fixture crawl completes; resumes after `kill -9` with zero
   duplicate dataset items.
4. `nyx scrape https://any-docs-site` end-to-end on macOS + Linux
   (x86_64/arm64 CI cells) + WSL2 on a clean machine in < 5 minutes;
   native-Windows cells supported-or-experimental from spike evidence.
5. Render-path SSRF adversarial pack green (subresource/redirect/worker/
   WebSocket vectors); S1/S3 decisions recorded; S4 thresholds measured;
   S5 memory profile published and NFR-5 numeric target set from it.

## Workstreams (after spike gates)

- `nyx-fetch`: pooling, robots.txt, conditional GET, retries, SSRF guard,
  size guards, politeness governor.
- `nyx-render`: `BrowserRuntime` + Chromium/CDP reference adapter
  (chromiumoxide pinned `=0.9.1`, verified free of spec conflict 13 Dec 2026),
  actions v0, context recycling, **render-path filtering proxy** (all
  Chromium traffic through Nyx SSRF policy).
- `nyx-crawl`: frontier, canonicalisation, SimHash dedup, strategies
  (full/sitemap/batch/map), resume — data-model §4 mechanics as written.
- `nyx-extract` v0: sanitize → readability → markdown; ladder v0
  (css/xpath + jsonld); token estimates.
- `nyx-store` v0: SQLite + blobs + snapshots/artefacts + GC reference
  schema + durable `job_events` + lease/fencing claims.
- CLI: `scrape`, `crawl`, `map`, `doctor`, `config` on the real engine;
  first-run browser bootstrap (managed path optional, never mandatory).
- NyxBench v0 nightly: fidelity + throughput floors as release gates
  (testing-and-benchmarks §6; Phase 1 interim bar = Crawl4AI-OSS-only).

## Run log

- 13 Dec 2026: Phase 1 opened on Phase 0 exit (commit `58cb08f` + naming
  decisions + ADR stamps). S1/S3 spike plans written; no engine code yet.
