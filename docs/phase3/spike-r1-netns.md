# Spike R1 — netns UDP containment (Phase 3 Batch 0, pre-registered)

> **Status:** PRE-REGISTERED 16 December 2026 — criteria below were
> copied verbatim from `architecture.md` §7.1 **before** any Batch 0
> run. Verdict section appended after the dispatch run; the criteria
> here are not edited afterwards.
> **Question (architecture.md §7.1):** can the Linux
> network-namespace isolation already implemented
> (`ChromiumCdpRuntime::launch_isolated_linux`: named netns + veth
> pair, proxy on the host veth end, peer-only accept, no default
> route inside) contain **UDP** egress (WebRTC STUN/ICE, QUIC) that
> the filtering proxy cannot see? Phase 1.5 R1 record: host-side
> setup proven in the GH container; Chrome-in-netns launch not
> achieved (DevTools launch timed out across 7 mechanism iterations;
> wrapper stderr capture + host-side DevTools forwarder were the
> named next steps).

## Pre-registered criteria (verbatim from architecture.md §7.1, plus the Batch 0 brief)

- **Pass:** zero host-observed non-proxy UDP egress across all
  trials **including** WebRTC paths, with the positive control
  showing the test can observe leaks. Then `network_isolated` may
  be claimed for isolated launches (Linux cells only, per-cell
  evidence). Batch 0 form (chief brief): zero host-observed
  non-proxy UDP egress across **3 trials** including
  WebRTC/QUIC triggering pages, with a positive control proving
  leaks are observable.
- **Fail:** disposition stands as-is — sessions claim
  TCP/HTTP(S)/WS proxy containment only; the UDP residual is
  documented in session docs/`doctor`; `network_isolated` stays
  false; the weekly spike leg stays red-on-UDP by design.
  Fail-closed launch behaviour (never silently unisolated when
  isolation was requested) is unchanged either way. **Anything
  other than the pass row is a fail** (Batch 0 brief), except:
- **Environment-incapable (its own verdict, never read as pass):**
  e.g. the GH container cannot launch Chrome in the netns (Phase 1
  precedent). In that case the record states the exact blocker and
  what environment could prove it, and the TCP-only claim +
  `network_isolated = false` non-claim are explicitly reaffirmed.

## Method (architecture.md §7.1, as executed)

1. Launch-path diagnosability fix first (time-boxed): the netns
   wrapper now tees Chrome stderr to `chrome.stderr` in the wrapper
   dir and the isolated-launch error path surfaces its tail, so a
   launch failure names its blocker instead of a bare timeout.
2. Positive control: unisolated (production proxy-pointed) launch
   on the same triggering page must produce host-observed direct
   UDP packets at the counting listener — attribution anchor
   proving leaks are observable (Phase 1 lesson). The listener
   first sanity-counts a direct packet it sends itself.
3. Counting-UDP leg per trial: host-side UDP listener (host netns,
   all interfaces) counts packets; inside each isolated launch,
   triggering page runs a WebRTC STUN/ICE attempt
   (`RTCPeerConnection` with the listener as STUN server) and a
   QUIC/WebTransport attempt; host-observed hits during the window
   must stay at the pre-trigger count.
4. Repeat N=3 trials (fresh isolated launch each).

Honesty notes recorded at pre-registration: the production launch
switches disable the `Quic`/`WebTransport` features and set
`force-webrtc-ip-handling-policy=disable_non_proxied_udp` (both
launch paths), so the QUIC leg is attempted under disabled-feature
switches and zero packets there is partly switch-attributable —
the netns is defence in depth for that leg, and the positive
control rests on the WebRTC leg (Phase 1 observed 6 direct STUN
packets from the unisolated path despite the switches). The
listener observes packets addressed to it; STUN/QUIC attempts
target the listener address in the host netns, so any packet that
escapes the namespace toward that address is counted.

## Environment

- GitHub Actions `s3-spike.yml` (weekly + dispatch precedent),
  `ubuntu-latest`, pinned Chrome-for-Testing build
  `159.0.8154.59` (in-tree pin, sha256 asserted by the workflow),
  `NYX_CHROMIUM_NO_SANDBOX=1` (container-only, as Phase 1).

## Verdict

_Pending dispatch run (recorded 16 December 2026, before the run)._
