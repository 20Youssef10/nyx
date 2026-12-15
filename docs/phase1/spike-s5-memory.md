# Spike S5 — memory profile → NFR-5 numeric target (Batch D, 15 Dec 2026)

Question (roadmap criterion 5): measure the HTTP-path extraction
pipeline's memory profile per page-size class and set the numeric
NFR-5 peak-working-set target from the measurements.

## Method

- Suite: `nyx-bench extract-memory` (warning-tier nightly job
  `extract-memory-nightly` in `bench.yml`). Child-process-per-size/
  per-rep (`extract-memory-worker` hidden subcommand of `nyx-bench`):
  each measurement is a fresh process, so peaks are not contaminated
  by prior documents. Sizes 128 KiB / 1 MiB / 5 MiB / 10 MiB of
  generated article HTML, median of 3 reps.
- Metric: Linux `VmHWM` (peak RSS) read by the worker from
  `/proc/self/status` after extraction. Unavailable off-Linux
  (reported honestly; the nightly runs on `ubuntu-latest`).
- Pipeline measured: `nyx-extract` DOM pipeline (`scraper`-based,
  `only_main_content=true` default). **DOM-only profile**: no
  streaming (lol_html) comparison baseline is measured — the
  comparison remains a Phase 3 profiling option, stated plainly
  rather than implied.
- Evidence run: bench dispatch
  [49426443059](https://github.com/20Youssef10/nyx/actions/runs/49426443059)
  (nightly profile; `extract-memory-nightly` job, ubuntu-latest,
  AMD EPYC 9V45, 4 vCPU shared runner).

## Measured profile (median of 3)

| Document size | Median peak RSS | Reps (KiB) | Peak ÷ size |
|---|---|---|---|
| 128 KiB | 7,748 KiB (7.6 MiB) | 7748 / 7684 / 7760 | 60.5× (baseline-dominated) |
| 1 MiB | 17,644 KiB (17.2 MiB) | 17712 / 17644 / 17500 | 17.2× |
| 5 MiB | 63,524 KiB (62.0 MiB) | 63524 / 63184 / 63588 | 12.4× |
| 10 MiB | 120,784 KiB (118.0 MiB) | 120616 / 120784 / 120832 | 11.8× |

Derived model: incremental slope between the 1 MiB and 10 MiB
classes is (120,784 − 17,644) KiB ÷ (10,485,760 − 1,048,576) B
≈ **11.2 KiB peak per KiB of document** (DOM tree + owned strings +
extraction working set). Intercept ≈ 6 MiB (process baseline:
binary, allocator arenas, small-doc DOM), consistent with the
128 KiB class (7.6 MiB ≈ 6 + 0.125×11.2 ≈ 7.4 MiB).

Run-to-run spread is tiny (<1% between reps), so the slope is a
stable property of the DOM pipeline on this corpus class, not
runner noise. Caveat: the generated corpus is one repeating article
template; pathologically nested or entity-heavy real pages can
exceed this slope — the bound below carries headroom for that.

## NFR-5 numeric target (set from these measurements)

Peak working set (VmHWM, release binary, HTTP extraction path,
single page in a fresh process):

> **≤ 8 MiB + 16 × document size** for documents up to 10 MiB.

Rationale: measured slope 11.2× with intercept ~6 MiB; the bound
rounds the intercept up to 8 MiB and the multiplier to 16×
(~43% headroom over measured slope), absorbing template/runner
variance while still catching a regression that pushes the DOM
pipeline past ~1.4× its current slope. At the largest measured
class the bound gives 168 MiB against a measured 118 MiB.
Documents above 10 MiB are outside this profile (the fetch size
guard caps bodies well below that in the shipped fetch defaults);
extrapolation beyond 10 MiB is linear per the bound formula.

The pre-existing interim soak clause (retained heap growth
< 1 MB/page in soak) is unchanged and remains the leak gate; the
soak evidence (Batch C2: +0.37 MiB RSS growth over 522k pages)
satisfies it by three orders of magnitude.

## Verification going forward

`extract-memory-nightly` (warning tier) re-measures per size class
every nightly; a median crossing the NFR-5 bound is a methodology
warning for human triage (the suite reports, the bound judges).
Re-deriving the bound requires a deliberate spec edit with new
measurements, exactly as done here.
