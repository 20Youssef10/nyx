# Nyx — Phase 1 execution tracker

> Phase 1 = Core engine (`docs/planning/06-delivery/roadmap.md`): "the best
> local URL→Markdown and site-crawler that exists". Entry gates are the
> spikes: **S1** (storage/execution ownership) and **S3** (CDP capability
> inventory + profile model) must exit before engine work builds on them.
> Strategy note (strategy-challenges, adopted as direction): Phase 1 ships
> as a **public 0.1** learning instrument — flipping this repo public is
> gated on the trademark clearance in
> `docs/phase0/publishing-names.md`.

## Entry spikes (hard gates)

| Spike | Plan | Exit evidence required | Status (14 Dec 2026) |
|---|---|---|---|
| S1 Storage/execution | [`spike-s1-plan.md`](spike-s1-plan.md) | `serve`+stdio+CLI on one DB under `kill -9`: zero double-fired schedules, zero duplicate dataset items, bounded `SQLITE_BUSY` | Implemented. Exit criteria proven for double-fire, bounded `SQLITE_BUSY` and fencing; the kill-9 criterion is partially proven per the QA structural caveat (see [`reviews/qa-s1-review.md`](reviews/qa-s1-review.md)) — the `(job_id, url_key)` primary key makes duplicates structurally impossible, so the test proves no loss, lease reclaim and cross-process commit visibility rather than resume behaviour alone. Evidence recorded in `spike-s1-plan.md`. |
| S3 CDP capability/profile | [`spike-s3-inventory.md`](spike-s3-inventory.md) | Capability inventory executed against a real pinned Chromium in CI; profile mechanism decided; live-view screencast ack flow proven | Gate A filtering proxy landed and proven on pinned Chrome-for-Testing 159.0.8154.59 (navigate claimed only while the pinning proxy lives; security re-review NO-GO → containment → Gate A, see inventory). Remaining inventory rows (input/screenshot/screencast/profiles/PDF, worker/SW/WS classes beyond those probed, sandbox-on cell) still unprobed; Gate B (M-E…M-I) remains before Phase 1 exit. |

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

**Phase 1 exit declared 15 Dec 2026** by orchestrator arbitration on the evidence table below (criteria: 1 met; 2 met-with-residual; 3 met; 4 met-with-residual; 5 met-with-residual), following security Gate B closeout (criterion 5 green as scoped; UDP residual accepted with documentation) and QA Phase 1 closeout sign-offs.

### Exit-evidence table (Batch C2, 14 Dec 2026)

Evidence runs: bench-exit
[49360512047](https://github.com/20Youssef10/nyx/actions/runs/49360512047)
(one heavy dispatch: crawl100k ✓, competitor ✓, soak ✓,
throughput-exit ✗ gate); platform dispatches of `rust.yml`
[49348725889](https://github.com/20Youssef10/nyx/actions/runs/49348725889) /
[49352888422](https://github.com/20Youssef10/nyx/actions/runs/49352888422) /
[49357147813](https://github.com/20Youssef10/nyx/actions/runs/49357147813).
Shake-outs before the heavy dispatch caught and fixed one real driver
bug (dataset append after frontier completion lost items in the kill
window; reordered to append-before-complete, `250c393`,
re-proven 200/200 in [49346812254](https://github.com/20Youssef10/nyx/actions/runs/49346812254)).

| # | Criterion | Evidence (numbers) | By the numbers |
|---|---|---|---|
| 1 | Fidelity ≥ Crawl4AI OSS (same corpus) | Nyx mean **0.7614** vs Crawl4AI 0.9.6 **0.6353** (14 scored pages, 0 failures either side); held-out 0.7727 vs 0.6799 (3 pages); per-class all pass (worst margin pagination 0.7414 vs 0.5307); paired 14W/0L/0T. Run 49360512047 competitor-exit (identical to shake-out 49344708617 — deterministic corpus/scorer). | **Met** |
| 2 | Throughput ≥ 40 pps (NFR-3) + leak-free 1h | Attempt 1 (C2): exit median-of-3 **33.51 pps** — below gate (warmups ~105 pps decaying as store grew). Remediation (C2-fix, `787a6cc`): single-transaction page completion, seq counters (no `MAX(seq)` scans), WAL `synchronous=NORMAL`, order-matching claim index. Attempt 2 rerun (throughput-exit only, [49389886051](https://github.com/20Youssef10/nyx/actions/runs/49389886051)): median **86.28 pps** (85.79/86.28/86.57, 600s windows, 0 failed) — gate pass. Phase timings (new instrumentation): fetch 488,361 ms, store 6,781,097 ms (93% of phased worker-ms; blob fsync + serialised writes remain the bottleneck), extract 0 ms (*truncation artefact*: per-call `as_millis()` drops sub-ms extractions — understated, not literally free), other 0. Leak (C2 soak): 522,254 pages/1h, RSS 14.9→16.8 MiB, slope **0.005 MiB/min**, growth **+0.37 MiB** — leak-free. R3 optimisation (batched claims/events, folded tx enqueue, rename-only blobs): rerun [49545561782](https://github.com/20Youssef10/nyx/actions/runs/49545561782) median **154.93 pps** (reps 154.9/155.5/154.5); phase split per page ≈ blob 22.1 / claim 17.9 / tx 7.8 worker-ms (store 38% of phased time). | **Met with documented residual** (shared-runner bench host; store write path remains the standing bottleneck at ~30 worker-ms/page; attempt 1 recorded unmet) |
| 3 | 100k crawl + kill-9 resume, zero duplicates | 100,000 dataset items = 100,000 pages = 100,000 distinct URLs; observed `url_set_sha256` **bb00d6e0… matches** `fixture100k.expected.json`; SIGKILL at exactly 50,000 items (frontier done=50,000), identical restart exit 0, frontier drained (0/0/100k/0), integrity ok, 0 failed. Suite wall 6,546s. Run 49360512047 crawl100k-exit. | **Met** |
| 4 | Scrape e2e macOS+Linux (x86_64/arm64) + WSL2 < 5 min clean machine | Executed cells (tests+build+fixture scrape-smoke, marker+200): linux-x86_64 ✓, linux-arm64 ✓, windows-x86_64 ✓, macos-x86_64 (`macos-15-intel`) ✓, **macos-arm64 ✓** (C2-fix dispatches [49405748397](https://github.com/20Youssef10/nyx/actions/runs/49405748397) 313s and 49408950630 — after multiple ~15-min queue cancellations in C2, hence repeated dispatches). First-step-after-checkout→scrape-ok wall (includes full workspace tests+build, stricter than the install path): linux-x86_64 157s, linux-arm64 164s, windows 263s, macos-arm64 313s, macos-x86_64 581s (scrape step itself 37s; slow Intel test compile dominates). **WSL2**: mechanism proven end-to-end (install → rustup → build → scrape marker, dispatch [49439059288](https://github.com/20Youssef10/nyx/actions/runs/49439059288)); on the measured 9p source-build path the clock was 7m10s (build 5m59s), and on a distro-native filesystem clone (**[49531919821](https://github.com/20Youssef10/nyx/actions/runs/49531919821)**) clone→scrape is **192s** (clone 2s, build 1m56s) — under 5 min. Release-binary path also proven: `release-smoke` dispatch [49543408093](https://github.com/20Youssef10/nyx/actions/runs/49543408093) downloaded the ubuntu artifact and scraped in 1s (smoke-step clock). | **Met with documented residual** (WSL2 <5min met on native-fs clone path; 9p source-build path exceeds it)
| 5 | Render SSRF pack; S4/S5 | Gate B wiring landed (Batch D): audit persistence, per-navigation grants/robots/deadlines/budgets/profiles, actions v0, CLI `--render`; spike legs (49433042170): SW/popup/iframe/hostname/actions/profile PASS, **counting-UDP FAIL** (6 direct UDP packets under every switch set tried — `disable_non_proxied_udp`, `default_public_interface_only`, and the full `WebRtc*` family-off set, runs 49433042170/49435207166/49436282465; M-K containment open, switch-hunting stopped per disposition in spike-s3-inventory.md), sandbox-on container exit 101 (environment finding). S4: settle constants from measurements (ready p95 ≈510 ms fixture; poll 100 ms, timeout 5 s — `spike-s4-settle.md`). S5: extract-memory profile measured (peak ≈11.2× doc size + ~6 MiB base); **NFR-5 numeric bound set** in product-spec §6.1 (≤8 MiB + 16× size ≤10 MiB). Remaining: UDP containment, shared-worker/downloads/prerender/preconnect/cookie legs, M-I PR-gate promotion. | **Met with documented residual** |

Phase 1 exit is **not** declared; arbitration follows QA/security
review of this evidence. Criterion 4's WSL2 <5min clock (9p mount) and criterion 5's UDP
containment remain open items (native macos-arm64 cell passed in
C2-fix dispatches; WSL2 mechanism proven in final dispatch).

## Workstreams (after spike gates)

- `nyx-fetch`: pooling, robots.txt, conditional GET, retries, SSRF guard,
  size guards, politeness governor.
- `nyx-render`: `BrowserRuntime` + Chromium/CDP reference adapter
  (chromiumoxide pinned `=0.9.1`, verified free of spec conflict 13 Dec 2026),
  actions v0, context recycling, **render-path filtering proxy** (all
  Chromium TCP/HTTP(S) traffic through Nyx SSRF policy; UDP/WebRTC
  egress is a documented residual).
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
- 14 Dec 2026: Phase 1 implementation batches landed by the backend lead:
  S1 store spike (`nyx-store`) plus QA P0 closers (multi-Store races,
  stale-token fencing, idempotency isolation after watermark reset and
  mid-retry busy recovery — see `docs/phase1/reviews/qa-s1-review.md` and
  the evidence recorded in `spike-s1-plan.md`); `nyx-fetch` security
  M1–M11 overhaul (grant-scoped private hosts, complete deny list,
  peer-verified pinned-IP connect, single deadline, RFC 9309 robots);
  `nyx-render` Chromium/CDP adapter skeleton kept capability-off pending
  the render-path filtering proxy (M1); `nyx-extract` v0; `nyx-crawl`
  core (frontier, canonicalisation, dedup, strategies, resume); and CLI
  `scrape` wiring on the real engine (per-host private grants, robots
  override flags, trust banner, error/exit mapping). Phase 1 exit is
  **not** declared.
- 14 Dec 2026: Dependency upgrade — sqlx 0.8.6 → 0.9.1 and MSRV floor
  raised to 1.94 (RUSTSEC-2026-0459 cleared; `libsqlite3-sys` 0.40.0;
  `msrv` CI job added).
- 14 Dec 2026: Final green runs at `c25ece3` — Rust
  [49199873694](https://github.com/20Youssef10/nyx/actions/runs/49199873694)
  (including the `msrv` job) and Security
  [49199873632](https://github.com/20Youssef10/nyx/actions/runs/49199873632),
  both green.
- 14 Dec 2026: **Batch 1** — `nyx-store` v0 (versioned schema migrations
  v1→v2, content-addressed blob store, durable frontier
  enqueue/claim/complete reusing the S1 lease/fencing/busy-retry
  patterns), `nyx-crawl` sequential driver (`run_crawl`: canonicalise →
  claim → SSRF-guarded fetch with shared robots cache → snapshot +
  extract + SimHash → fencing-guarded completion → scoped link
  enqueue; stop-at-`max_pages` and resume across invocations proven by
  loopback integration tests with zero refetch), and real `nyx crawl`
  CLI wiring (`crawl_seeds`, `$NYX_DB`/`~/.nyx/nyx.db`). Rust
  [49254558032](https://github.com/20Youssef10/nyx/actions/runs/49254558032)
  incl. `msrv` green (`--locked`); Security
  [49254557990](https://github.com/20Youssef10/nyx/actions/runs/49254557990) green.
- 14 Dec 2026: **CI diet**: per-push/PR Rust gate is now lint + msrv +
  ubuntu test + gen; macOS (10× minutes)/Windows (2×) legs moved to a
  weekly `test-platform` job (schedule + dispatch only — platform
  cells are Phase 1 exit evidence, not per-push gates); Security
  workflow path-filtered to lockfile/workflow changes + weekly sweep;
  pip caching on install jobs (npm caching skipped: no lockfile
  committed). Rationale: the 3-OS per-push matrix plus source-built
  cargo-audit exhausted the private-repo Actions quota within days.
  At commit time this was quota-blocked (`Cargo.lock` re-commit,
  `baselines.json` population and the first bench nightly all awaited
  a green run). *Verified same day after quota returned:* the first
  diet run [49268488355](https://github.com/20Youssef10/nyx/actions/runs/49268488355)
  was lint-red (unused harness import, fixed in `6c051c1`) with the
  diet structure itself behaving (platform skipped); the diet was
  verified green at
  [49272003852](https://github.com/20Youssef10/nyx/actions/runs/49272003852)
  (`--locked`, platform skipped) and again at HEAD. Lock harvested
  and committed (`9cc65a1`);
  bench nightly [49272921198](https://github.com/20Youssef10/nyx/actions/runs/49272921198)
  green with the baseline gate armed and passing (all means 1.0 on the
  skeleton-identical slice-1 corpus — alignment evidence, not external
  validity).
- 14 Dec 2026: **Batch 2** — NyxBench slice 1 (harness crate, scorer v1
  with QA P0/P1 fixes, fixture server v1, 14-scored-page corpus +
  ledger, nightly fidelity-replay + scrape-smoke, committed baselines)
  and the render-path **Gate A filtering proxy** (resolve-once +
  pinned-IP enforcement for all TCP/HTTP(S) browser egress, dynamic
  navigate capability, audit callback; Fetch interception removed as
  superseded), proven on pinned Chrome-for-Testing 159.0.8154.59 in
  the `s3-spike` workflow
  [49281713186](https://github.com/20Youssef10/nyx/actions/runs/49281713186)
  (SHA-256 asserted; positive control + zero denied hits incl.
  worker/WebSocket probes). Security verdict + Gate A/B lists recorded
  in `spike-s3-inventory.md`; Gate B (M-E…M-I) remains before Phase 1
  exit. Phase 1 exit is **not** declared.
- 14 Dec 2026: **Closeout sign-offs** — security Gate A closeout
  (`reviews/security-gatea-closeout.md`): Gate A closed enough;
  `navigate=true` acceptable behind the `nyx-render` library boundary
  (no production callers), with exactly six wiring blockers before
  CLI/server/MCP use (§6 of that report: audit persistence, per-
  navigation grants, robots+contexts, deadlines+accounting, coverage
  probes incl. hostname-DNS and counting-UDP, config gating +
  sandbox-on cell). QA closeout (`reviews/qa-closeout-review.md`):
  bench slice signed as honest partial nightly and spike evidence
  signed as documented, residuals recorded. Residual fixes landed:
  loopback-only proxy bind, mandatory audit incl. navigate-refusal
  events, WebRTC switches (effectiveness unproven, documented),
  strengthened spike assertions (run
  [49292002887](https://github.com/20Youssef10/nyx/actions/runs/49292002887)
  green). Phase 1 exit is **not** declared.
- 14 Dec 2026: **Batch A** — extraction ladder v0 in `nyx-extract`
  (`extract_record`: css/xpath/jsonld/auto over JSON Schema with
  `x-css`/`x-xpath`/`x-jsonld`/`x-jsonld-type` extension keys — the
  convention the spec left open, documented in code; minimal XPath
  subset; JSON-LD @type-matched projection; missing-stays-missing
  validation, confidences css 1.0 / xpath 0.9 / jsonld 0.98) and CLI
  completion: real `extract` (file or URL, `--schema`/`--strategy`),
  real `map` (+ `--out`), real `doctor` (config/storage integrity/
  browser discovery/network posture; hard failures only), and
  `config get|set|profile` over `~/.nyx/nyx.toml` (flat key=value:
  db/timeout_ms/user_agent actually read; corrupt file exits 6).
  Rust [49328464080](https://github.com/20Youssef10/nyx/actions/runs/49328464080)
  green (`--locked`, platform skipped per diet); Security
  [49328464182](https://github.com/20Youssef10/nyx/actions/runs/49328464182)
  green (fired by the lockfile change). Phase 1 exit is **not**
  declared.
- 14 Dec 2026: **Batch B** — `RobotsCache` internally synchronised
  (interior `Mutex`, clone-out reads, no lock across network fetches;
  semantics preserved) and the crawl driver parallelised:
  `cfg.workers` tasks share `Arc<Store>`/`Arc<RobotsCache>`/politeness
  reservations and atomic counters seeded from the durable frontier;
  quiescence-checked termination (fresh counts, never claim-`None`
  alone); dataset append on every completed page
  (`--dataset`, default job id) and CLI `--workers` with dataset stats
  in `--json`. Proven by loopback integration tests: 30-page graph
  exactly-once at 4 workers (server hits/pages/snapshots/dataset all
  30, second run fetches 0), parallel resume across a `max_pages`
  stop, politeness spacing, plus the Batch 1 sequential suite at
  `workers=1`. A frontier-starvation bug the msrv runner exposed
  (done-gated link enqueue truncating the graph at the boundary) was
  fixed by gating enqueue on depth/scope only. Rust
  [49333813126](https://github.com/20Youssef10/nyx/actions/runs/49333813126)
  green (`--locked`, platform skipped per diet). Phase 1 exit criteria
  2–3 (throughput/100k at scale) remain ahead — this lands the
  concurrency those suites need, not the measurements. Exit is
  **not** declared.
- 14 Dec 2026: **Batch C1** — bench completion suites + platform cells
  (code and workflows only; heavy exit-evidence runs are C2 after
  review). Deterministic 100k fixture: ONE shared Python model
  (`bench/fixture-server/genmodel.py`, SplitMix64 seed 20261214)
  imported by both server `/gen` routes and
  `bench/fixture-server/generate_fixture.py` (hashes only;
  `fixture100k.expected.json`: `url_set_sha256` bb00d6e0…,
  `content_root_hash` 01862527…; per-host chain from `(h,0)` seeds
  reaches every page, cross-host jumps are shortcuts). Suites:
  `crawl100k` (real CLI subprocess, stable `--job-id`, SIGKILL-at-count
  + identical restart, set-hash/integrity assertions over new store
  read-backs), `throughput` (in-process, driver-deadline window,
  median-of-reps, warning probe / blocking `--exit-mode`),
  `soak` (crawl-lite loop, 10s RSS samples, published leak constants,
  warning tier until S5), `compete` (shared-scorer pairing vs pinned
  Crawl4AI 0.9.6 runner, PyPI-probed 2026-12-14). Workflows:
  `bench.yml` adds throughput-nightly, crawl100k-weekly (Sun 06:17,
  real 100k, kill-at 50000, 120m) and competitor (Sun 07:17 +
  dispatch) with per-job non-cancelling concurrency; `rust.yml`
  test-platform gains labelled linux-arm64/macos-arm64/macos-x86_64
  (`macos-15-intel`, real exec leg) cells with executed scrape-smoke
  and checkout→scrape timing, plus a dispatch-only `wsl2-smoke`
  probe that fails loudly when no distro exists. Supporting plumbing:
  driver cooperative deadline, CLI crawl `--job-id`/grants/
  `--politeness-delay-secs`, server `--pages/--hosts`. One small
  nightly-path dispatch proved the wiring (bench
  [49342182817](https://github.com/20Youssef10/nyx/actions/runs/49342182817)
  success; throughput probe 115.01 pps over a 5s window, warning tier
  — a wiring proof, **not** criterion-2 exit evidence). Rust
  [49341546626](https://github.com/20Youssef10/nyx/actions/runs/49341546626)
  green at the workflow commit. Remaining for C2: weekly 100k result,
  3×600s exit throughput, 1h soak, competitor exit pairing, platform
  cell results. Phase 1 exit is **not** declared.
- 14 Dec 2026: **Batch C2** — exit-evidence runs executed (see the
  evidence table above for per-criterion verdicts). Shake-outs first:
  weekly small dispatch caught a crawl kill-window dataset-loss bug
  (fixed `250c393`, re-proven), competitor path passed first try,
  120s soak shake clean. Platform: linux-x86_64/linux-arm64/
  windows-x86_64/macos-x86_64 cells pass with executed scrape;
  macos-arm64 infra-cancelled twice at runner queue; WSL2 absent on
  GH windows runners (`WSL2-DISTRO-ABSENT` ×3). Heavy bench-exit
  [49360512047](https://github.com/20Youssef10/nyx/actions/runs/49360512047):
  crawl100k exactly 100k with set-hash match after SIGKILL at 50,000;
  competitor Nyx 0.7614 vs Crawl4AI 0.6353 (14W/0L); soak slope
  0.005 MiB/min over 522k pages; throughput median-of-3 33.51 pps
  **below** the 40 gate (systemic decay with store growth; no rerun
  under the one-heavy-dispatch brief — recorded for arbitration).
  macOS test portability fix (`e1dab81`, 127.0.0.2 bind) and smoke
  wait robustness (`84c2525`) landed en route. Phase 1 exit is
  **not** declared pending arbitration after QA/security review.

- 15 Dec 2026: **Batch C2-fix** — throughput remediation + platform
  retries. Store write path restructured (`787a6cc` + test fixes):
  `seq_counters` (backfilled), single-transaction `complete_page`,
  WAL `synchronous=NORMAL` (no spec mandates FULL; data-model WAL +
  transaction + blob-fsync-before-commit requirements preserved),
  claim indexes (EXPLAIN-pinned `SEARCH … USING COVERING INDEX
  idx_frontier_claim_order`), and `CrawlStats` phase timings
  (fetch/extract/store/other, CLI `--json` + bench methodology).
  Throughput-exit rerun [49389886051](https://github.com/20Youssef10/nyx/actions/runs/49389886051):
  median **86.28 pps** ≥ 40 gate (was 33.51); store phase dominates
  phased worker-ms (93%), extract reads 0 by `as_millis()` truncation.
  Platform: macos-arm64 **passed** ([49405748397](https://github.com/20Youssef10/nyx/actions/runs/49405748397),
  49408950630) after repeated queue cancellations; all five native
  cells now have executed scrape evidence. WSL2 (superseded by the Final-containment entry above; Batch D attempts recorded here for sequence): `install_distro`
  path installs Ubuntu-24.04 reliably (exit 0 ×4) but in-distro
  build/scrape was not reached across four harness-transport
  failures (incl. one false-green caught in-log and fixed) —
  stopped and recorded rather than thrashing further dispatches.
  Phase 1 exit is **not** declared pending arbitration.

- 15 Dec 2026: **Final containment** — Item 1 (M-K UDP): three
  switch sets measured on the counting-UDP leg, all 6 direct STUN
  packets (`disable_non_proxied_udp` 49433042170,
  `default_public_interface_only` 49435207166, full `WebRtc*`
  family-off + policy 49436282465; cmdlines verified). Switch
  research: `force-webrtc-ip-handling-policy` is the documented
  override (content_switches.cc); no master WebRTC-disable
  switch/feature exists. Disposition: switches kept, hard assert
  kept (weekly spike red on this leg by design), residual written
  plainly in `spike-s3-inventory.md` — TCP/HTTP(S)/WS containment
  only; WebRTC UDP not contained on Chrome 159. Item 2 (WSL2):
  `--cd` landing worked (49436743844 reached cargo build, failed
  only on missing `cc`); with build-essential bootstrap, dispatch
  [49439059288](https://github.com/20Youssef10/nyx/actions/runs/49439059288)
  is fully green — in-distro rustup+build+scrape marker OK,
  workspace→scrape 7m10s (build 5m59s from the 9p mount).
  Phase 1 exit is **not** declared pending arbitration.

- 15 Dec 2026: **Batch D** — Gate B render wiring, actions v0,
  Spike S4/S5, final WSL2 attempt. WSL2: derive-in-distro attempts
  failed (automount/glob miss, then `wsl.exe` arg-splitting syntax
  error) — stopped at the brief's 2-dispatch cap; install itself
  remains proven, in-distro scrape unproven (criterion 4 partial
  stands, wording for arbitration). Gate B: `RenderPolicy`/
  `LaunchConfig`, file+bounded audit sinks, robots pre-check,
  deadlines/page+byte budgets with counting tunnels, `stats()`,
  ephemeral/persistent profiles, actions v0, settle helper, and
  real `nyx scrape --render always|auto` (exit 3 + hint absent
  browser; file audit). Spike dispatches 49427176342 →
  49433042170 progressively: settle measured (465–514 ms),
  SW/popup/iframe/hostname/actions legs pass, profile
  localStorage persistence passes on final run, **counting-UDP
  fails substantively (6 direct UDP packets — WebRTC switch
  disproven; M-K open)**, sandbox-on container failure as
  expected. `input`/`screenshot` capabilities claimed on leg
  evidence; `profiles` stays false (cookies unprobed). S4
  constants set from measurements (`spike-s4-settle.md`); S5
  profile measured and NFR-5 numeric bound set (product-spec
  §6.1; `spike-s5-memory.md`). Phase 1 exit is **not** declared
  pending arbitration.

- 15 Dec 2026: **Final hardening** — Gate B closeout residuals
  fixed (audit single-write/rotation accounting, retained bounded
  fallback with truthful dropped counter, Allow grant attribution,
  exact CLI→render grant narrowing, overall navigation deadline
  incl. settle budget, distinct `BudgetExceeded` surfacing,
  synchronous ephemeral-profile cleanup) and QA items landed
  (popup/iframe attempt-evidence legs, editorial fixes, adopted
  verdict wordings above). Final verification spike
  [49445434849](https://github.com/20Youssef10/nyx/actions/runs/49445434849):
  **red-on-UDP-only by design** — all other legs pass (Gate A
  segments, settle 485/472/471 ms, popup/iframe attempt-evidenced,
  hostname, actions, profile PASS; SW recorded UNPROBED this run,
  PASS in 49432366189/49433042170); counting-UDP hard-fails with
  6 direct packets (unchanged assert); sandbox-on exit 101
  (container finding). Exit declared above on this evidence.

- 15 Dec 2026: **Phase 1.5 residuals** — R1 netns containment
  implemented but not achieved in the GH container (host-side
  setup proven; Chrome-in-netns DevTools launch times out —
  see inventory netns disposition; `launch_isolated_linux` fails
  honestly, `network_isolated` unclaimed; UDP residual stands).
  R2 WSL2 native-fs clone→scrape **192s** (build 1m56s vs 5m59s
  on 9p) and release-smoke downloaded-binary scrape in 1s
  ([49543408093](https://github.com/20Youssef10/nyx/actions/runs/49543408093)).
  R3 store optimisation: median throughput **154.93 pps**
  ([49545561782](https://github.com/20Youssef10/nyx/actions/runs/49545561782),
  was 86.28); blob/tx/claim split recorded in the artefact.
  R4 SW leg polls registration.active/controller at 30s
  (intermittent container start timeouts remain recorded
  UNPROBED when they occur).
