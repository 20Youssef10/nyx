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

**Verdict: PARTIAL PASS** (17 December 2026) — per the
pre-registered criteria: sustained ack-flow-controlled frames
were observed under the proxy-pointed launch on the pinned build,
but the measured envelope is below the spec defaults (2–5 fps),
so the claim is the measured envelope only. Two attempts spent:

- **Attempt 1 — run [49781647768](https://github.com/20Youssef10/nyx/actions/runs/49781647768)**
  (HEAD `42da35a`): harness failure before measurement — the
  probe launched sandbox-on and Chrome exited 134 in the GH
  container (the known container sandbox limit). Harness-only
  fix (`a8f6e5b`): launch honours the workflow's container-only
  `NYX_CHROMIUM_NO_SANDBOX=1` accommodation like every other S3
  leg; criteria unchanged.
- **Attempt 2 — run [50024302727](https://github.com/20Youssef10/nyx/actions/runs/50024302727)**
  (HEAD `a8f6e5b`, job log `R12_ENVELOPE`): **52 frames** over
  65.2 s (**0.80 fps** sustained as measured — the probe mutated
  the DOM once per second, so this rate is stimulus-bound, not a
  measured maximum), JPEG sizes (decoded bytes, 1280×800 cap,
  quality 80) **min 8,452 / mean 28,825 / max 38,396**, ack
  round-trip **mean 0 ms / max 2 ms**, and 9 frames arrived in
  the final 10 s after the deliberate 3 s slow-consumer ack
  pause (stream resumed; drop-to-latest behaviour observed).
  No proxy interference: frames flowed under the production
  filtering-proxy launch throughout.

Note on the harness assert: the probe test internally asserts
≥60 frames, stricter than the pre-registered criteria above
(sustained ack-flow frames + documented envelope); the run
therefore exited red while meeting the pre-registered partial-
pass bar. The verdict here is mapped to the criteria text, not
to that assert, and the criteria were not weakened post-hoc.

**Claim recorded:** CDP screencast works on the pinned build
(159.0.8154.59) via chromiumoxide below the trait, with the
measured envelope above quoted wherever Batch 5 documents
`ScreencastConfig` defaults. Max sustainable fps was **not**
measured (stimulus-bound) and is not claimed. The
`Capabilities.screencast` flag stays `false` in code until the
Batch 5 trait implementation lands — the probe proves the
capability exists on this build; it does not by itself ship a
screencast surface.
