# Probe R12 — CDP screencast capability (Phase 3 Batch 0, pre-registered)

> **Status:** PRE-REGISTERED 16 December 2026 — criteria below were
> copied verbatim from `architecture.md` §7.2 **before** any Batch 0
> run. Verdict section appended after the dispatch run; the criteria
> here are not edited afterwards.
> **Question (architecture.md §7.2):** does CDP screencast
> (`Page.startScreencast` + per-frame ack, via chromiumoxide below
> the trait) work under the proxy-pointed launch on the pinned
> build, at what envelope?

## Pre-registered criteria (verbatim from architecture.md §7.2)

- **Pass:** sustained frames with ack flow-control on the pinned
  build, no proxy interference, documented envelope (fps/size/
  latency numbers in the evidence record). Then `screencast` may
  be claimed for that adapter/build and Batch 5 builds §6 on it.
  Batch 0 form (chief brief): sustained ack-flow-controlled CDP
  screencast frames under filtering-proxy-pointed launch on the
  pinned Chromium build, measured fps/size envelope.
- **Fail:** `screencast` stays false; Batch 5 ships the §6.4
  degradation (ticket machinery + screenshot-poll view, live
  frames `configuration_required`).
- **Partial pass** (works, envelope below spec defaults): claim
  with the measured envelope written into `ScreencastConfig`
  defaults; docs quote measured numbers only.

## Method (architecture.md §7.2, as executed)

Launch via `ChromiumCdpRuntime` (proxy-pointed, as in production)
→ navigate fixture → register a `Page.screencastFrame` event
listener → `Page.startScreencast` (JPEG, quality 80, max
1280×800, every-nth-frame 1) → drive DOM mutation + scroll once
per second → collect frames for ~65 s, acking every frame
(`Page.screencastFrameAck`) and timing ack round-trips →
deliberately slow consumer sub-leg (acks withheld ~3 s mid-run;
stream must resume afterwards) → `Page.stopScreencast`. Recorded:
frame count, sustained fps over the collection window, per-frame
byte sizes (base64-decoded length estimate: min/max/mean), ack
round-trip latency (mean/max), frames before/after the
slow-consumer pause. Pass bar for this probe: ≥60 frames across
the window with frames still arriving after the pause (sustained,
ack-flow-controlled); envelope numbers themselves are reported,
not thresholded beyond that bar.

## Environment

- GitHub Actions `s3-spike.yml` (weekly + dispatch precedent),
  `ubuntu-latest`, pinned Chrome-for-Testing build
  `159.0.8154.59` (in-tree pin, sha256 asserted by the workflow,
  same build as Spike S3 legs), `NYX_CHROMIUM_NO_SANDBOX=1`
  (container-only, as Phase 1).

## Verdict

_Pending dispatch run (recorded 16 December 2026, before the run)._
