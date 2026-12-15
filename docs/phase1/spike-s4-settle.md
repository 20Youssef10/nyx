# Spike S4 — render settle thresholds (Batch D, 15 Dec 2026)

Question: after navigation, how long until page content is ready
and stable, and what poll/timeout constants should the settle
helper use?

## Helper

`ChromiumCdpRuntime::wait_for_settled_content` (crates/nyx-render):
polls `page.content()` every `SETTLE_POLL_MS` until the content is
non-empty and identical across two consecutive polls (three equal
reads), bounded by `SETTLE_TIMEOUT_MS`; on timeout the last
non-empty content is returned (extraction-quality gates upstream
decide acceptability), and an always-empty page is a
`NavigationTimeout` error.

## Measurements (s3-spike dispatches, Batch D)

Fixture `/settle` page: script sets ready text at 400 ms and
appends more text at 900 ms. Metric: `navigate()` start →
first content containing the ready marker (test polls at 50 ms).
Six dispatches, 18 reps total (runs 49427176342, 49428014339,
49429631763, 49431458593, 49432366189, 49433042170 logs):

| Dispatch | ready_ms per rep |
|---|---|
| 49427176342 | 468 / 485 / 471 |
| 49428014339 | 477 / 479 / 468 |
| 49429631763 | 474 / 471 / 465 |
| 49431458593 | 507 / 513 / 499 |
| 49432366189 | 477 / 479 / 468 (subset recorded) |
| 49433042170 | 514 / 508 / 501 |

Distribution: min 465 ms, median ≈477 ms, max 514 ms (p95 ≈ 510 ms).
Interpretation: 400 ms scripted delay + ~70–110 ms goto/load +
poll granularity (50 ms in the measuring test). Spread is ±5% —
settle time on this fixture class is dominated by page script
timers, not browser variance.

`wait_for` leg (element inserted at 800 ms by page script):
detected at 736–742 ms from wait start across runs (736 ms in
49435207166, 738 ms in 49436282465; the wait began
~60 ms after navigation in the leg sequence).

## Constants chosen (rule: poll = fine-grained vs page churn;
timeout ≈ 10× fixture p95, floored at 5 s)

- `SETTLE_POLL_MS = 100` — detection latency ≤100 ms on top of
  page-ready time; at 50 ms back-to-back `content()` calls the
  CDP round-trips would dominate CPU for no material latency win
  (fixture p95 is ~510 ms; ±100 ms is noise against real pages).
- `SETTLE_TIMEOUT_MS = 5_000` — ~10× the fixture p95 (510 ms),
  giving slow real pages an order of magnitude of headroom while
  bounding render-scrape latency; on expiry the last non-empty
  content is returned rather than failing the scrape.

Re-derive when the fixture class changes materially (new page
archetypes in the settle leg), per the rule above — not by gut feel.
