# Spike S3 — CDP capability inventory & profile model (Phase 1 entry gate)

**Question.** What can the v1 reference adapter (Chromium via CDP) honestly
support behind the engine-agnostic `BrowserRuntime` trait — per capability,
per pinned Chromium version — and which profile-persistence mechanism does
v1 use? (ADR-0004; browser-sessions-spec; roadmap Phase 1 entry gate.)

## Fixed inputs (verified 13 Dec 2026)

- Driver crate: **chromiumoxide `=0.9.1`** (crates.io max stable of the
  spec's pinned 0.9.x line; declares rust-version 1.85). Pre-1.0 with a
  quiet spell in 2026 — ADR-0004's "pin exactly, budget to vendor" applies.
- Launch modes (never mandatory download): managed pinned runtime
  (Nyx-signed manifest) / operator-installed browser (system mode,
  `nyx doctor` discovery) / remote `wss://` CDP endpoint (owner allow-list).
  Golden/determinism gates always use managed builds.

## Capability inventory (execute against a real Chromium in CI)

For each row: probed result (works / works-with-caveats / unsupported),
chromiumoxide API used, and the `BrowserRuntime::capabilities()` flag it
sets. Unsupported must surface as `configuration_required`, never degrade.

| Capability | Trait flag | Probe sketch |
|---|---|---|
| Navigate/load, multiple contexts, context recycling | `navigate` | contexts in one process; recycle after N navigations; crash-respawn |
| Trusted input (click/fill/keys) | `input` | `Input.dispatch*` vs synthetic JS; focus/IME edge cases |
| One-shot screenshot (viewport/full-page/clip) | `screenshot` | PNG bytes path to blob store (binary leg already proven in S2) |
| Screencast streaming + per-frame ack (live view) | `screencast` | CDP `Page.startScreencast` ack flow over ticketed WS `/v1/sessions/{id}/view`; single input owner |
| Network interception + HAR capture | `intercept` | Fetch domain harness = the future render-path filtering proxy |
| PDF printing | `pdf` | `Page.printToPDF` availability (v2 per ADR-0004 amendment — inventory only) |
| Cookies + localStorage restore | `profiles` (partial) | The **only** v1 profile claim; verify across restarts |
| IndexedDB restore | `profiles` (experimental) | Probe; stays unclaimed unless robust |
| Downloads, dialogs, multi-frame/OOPIF, workers | (phase by phase) | Record limits; workers/WebSocket vectors feed the SSRF adversarial pack |

## Profile-model decision (output of this spike)

Options to evaluate with evidence, then decide in ADR-0004's wake (amendment
or follow-up ADR at Phase 1 exit):

1. **Per-profile `user-data-dir`** (dedicated browser process per
   credentialed profile — already normative for isolation) vs
   **browser-context storage-state export/import** (portable, but only
   cookie+localStorage is claimable today).
2. Credential storage: passphrase-sealed vault v1 (security spec §5);
   profiles never share a process with credentialed work and never mount
   over external endpoints without attestation.

## Live-view transport (confirm, don't redesign)

WebSocket `WS /v1/sessions/{id}/view` with short-lived per-session ticket,
binary screencast frames + JSON control, single input owner. The spike
confirms CDP screencast ack cadence and frame-size behaviour on the pinned
build; CLI `session watch` remains v1.1.

## Render-path SSRF gate (security review M1, 14 Dec 2026)

`nyx-render`'s Chromium adapter launched with `--no-sandbox` and
`navigate: true`, with no scheme/IP policy — Chromium does not inherit
the fetch SSRF guard, so that wiring would have given hostile pages
free DNS/private-range egress from the browser process. Decision (per
security review F-07/M1, normative): **navigation stays
capability-off** in the shipped adapter until the Nyx filtering proxy
(or CDP Fetch interception, fail-closed) exists:

- `ChromiumCdpRuntime::launch` starts the browser (sandbox on) with
  **all capabilities `false`**; `navigate` returns
  `UnsupportedCapability` for http/https URLs and
  `NavigationFailed` for other schemes (http/https allow-list only).
- `--no-sandbox` exists only as the explicit container opt-in
  `launch_no_sandbox`, documented as a risk acceptance for
  containerised deployments — never the default, never presented as
  safe for untrusted rendering.
- No rendered-output claims are made by the shipped binary: CLI
  `scrape` still reports the honest HTTP-slice `render_reason`
  (capability-off is therefore user-visible behaviour, not a silent
  substitution). The inventory rows below remain unprobed until a
  pinned Chromium executes them in CI behind the filtering proxy.

### Update 14 Dec 2026 (Batch 2 Step 1): CDP Fetch interception chosen and proven

**Path taken: CDP Fetch interception** (not the local proxy fallback).
Probes of chromiumoxide 0.9.1 docs (14 Dec 2026) found a clean surface:
the generated Fetch domain types exist (`EnableParams`,
`EventRequestPaused`, `ContinueRequestParams`, `FailRequestParams`,
`RequestPattern` in `chromiumoxide_cdp::browser_protocol::fetch`), and
`Page::execute` (generic CDP commands) plus
`page.event_listener::<EventRequestPaused>()` provide the hook points —
no `BrowserConfig` builder changes needed. The local `--proxy-server`
fallback was therefore not required.

Implementation (`nyx-render`): `navigate` creates a blank page, enables
Fetch interception (`Fetch.enable`, `url_pattern "*"`), spawns the
per-page listener task, and only then navigates — there is no
navigation path that bypasses classification. Every paused request
(main navigation, redirects, subresources, workers) is resolved once,
classified by the pure `policy_decision` function (scheme allow-list +
`nyx-fetch` SSRF classifier + exact-host `PrivateHostGrant`s, default
deny), and continued or failed closed (`BlockedByClient`). DNS/policy
errors fail closed too. `capabilities.navigate` is now `true` on the
launched adapter (claimed only because interception is mandatory in
`navigate`); all other capabilities remain `false` until probed.
`launch_with_policy` / `launch_no_sandbox_with_policy` accept grants;
plain `launch` grants nothing (private render targets denied).

CI execution cell: `.github/workflows/s3-spike.yml` (dispatch + weekly
Mon 04:17 UTC; deliberately out of PR CI) downloads **Chrome-for-Testing
159.0.8154.59 (Stable channel)** —
`https://storage.googleapis.com/chrome-for-testing-public/159.0.8154.59/linux64/chrome-linux64.zip`
(version + URL are the pin; the distribution publishes no `.sha256`
companion — HTTP 404 verified 14 Dec 2026 — the workflow prints the
zip's sha256, observed `90a50ae501264dcba9ebacf3986475a8ca4fc42c455d06e431da85bea4cca423`)
and runs `launch_and_navigate_real_chromium --ignored`.

Evidence (runs against the pinned build):
[49261432170](https://github.com/20Youssef10/nyx/actions/runs/49261432170)
— Chrome zygote exits 134 in the GH container (“No usable sandbox”):
the documented container case for `--no-sandbox`, hence the spike
cell's `NYX_CHROMIUM_NO_SANDBOX=1` opt-in (throwaway CI container only).
[49262087271](https://github.com/20Youssef10/nyx/actions/runs/49262087271)
— page loaded under interception, but the first assertion design was
flawed: `page.content()` serialises blocked tags' own markup, so
“content absent” cannot prove blocking. The test now uses a counting
server on ungranted `127.0.0.2` as the denied subresource target.
[49262816387](https://github.com/20Youssef10/nyx/actions/runs/49262816387)
— **green**: granted loopback navigation loads; denied subresources
(img + script to `127.0.0.2`) produce **zero hits** on the counting
server (failed before any connection); direct navigation to the
denied host is refused with `NavigationFailed` and the previous page
survives.

What this proves: Fetch-domain interception pauses and policy-gates
main-resource and subresource requests pre-connection, and the shared
SSRF classifier (mixed-answer/always-deny/grant rules) applies
identically on the render path. What it does **not** prove: workers,
WebSockets, redirects during load (redirect *responses* also pause —
covered by design, not yet exercised), screencast, input, profiles,
PDF, downloads — every other inventory row below remains unprobed,
and `navigate` is the only capability claimed.

### Security re-review verdict (14 Dec 2026, Batch 2 follow-up)

Full review: `docs/phase1/reviews/security-render-review.md`.
**Verdict: NO-GO for `navigate=true` as a security-bearing capability;
GO for retaining the Batch 2 work as implementation-in-progress
behind the `nyx-render` library boundary.** The green run above
(49262816387) keeps its evidentiary value within stated limits — it
proves page-session Fetch interception failed img/script subresources
pre-connection on one fixture — with these limits now explicit:
no positive control (the counting server was never shown to register
a hit when allowed), sleep-based completion (fixed 500ms wait), and
no coverage of workers/service workers/WebSockets/popups/prerender/
OOPIF, DNS-rebinding TOCTOU (policy decided on Nyx's resolver answer;
Chromium re-resolves freely after `continueRequest`), or DoH.

Containment (same day): `capabilities.navigate` reverted to `false`
on **every** launch path (`launch`, `launch_with_policy`,
`launch_no_sandbox*`) and `navigate()` refuses honestly until Gate A
lands; overclaiming doc comments corrected to the exact scope above.

**Gate A — before any CLI/server/MCP wiring or external
`navigate=true` claim (M-A…M-D):**

- M-A: close DNS TOCTOU — filtering proxy with resolve-once/pin
  (preferred; also solves M-B) or proven host-resolver-rules design;
  disable DoH in all launch variants; rebinding counting-server test.
- M-B: prove or enforce full target coverage (auto-attach workers/SW/
  OOPIF/popups/prerender with per-session arming fail-closed, or
  browser-level disablement) with counting-server contract tests
  (worker fetch, WS handshake, `window.open`, iframe, redirect).
- M-C: listener lifecycle — register before `Fetch.enable` with a
  readiness barrier; monitor task health in `capabilities()` and
  pre-navigation checks; close superseded pages; arming failures are
  navigation errors, never silent task exit.
- M-D: strengthen the spike test (positive control, deterministic
  completion signal instead of sleep, redirect/worker/WS cases) and
  assert the pinned Chrome SHA-256 in the workflow.

**Gate B — before Phase 1 exit (render wired into sessions/scrape),
recorded only at this stage (M-E…M-I):**

- M-E: per-navigation/session-scoped grants with surface audit stamps;
  consider origin-scoped (scheme/host/port) grants for IP-literal
  hosts; document the punycode requirement for grant hosts.
- M-F: no-sandbox only via operator config grant + startup warning +
  audit event + `nyx doctor` reporting; env var confined to
  tests/CI; add a sandbox-on CI cell.
- M-G: navigation deadline + bounded policy concurrency;
  request/byte accounting into budgets; deny-reason logging.
- M-H: robots pre-check for rendered navigations; per-principal
  browser contexts (no shared cookie/cache bleed); decide
  `intercept` capability semantics vs internal Fetch use.
- M-I: promote the s3 cell to a required gate for render-touching
  PRs once wired; complete the inventory exit criteria below
  honestly — every still-unprobed row keeps its flag `false`.

### Gate A implementation (14 Dec 2026, Batch 2 Step 2): proxy pinning proven

Design (review R-01, option (a)): a local Nyx filtering proxy owned by
`nyx-render` is now the single enforcement point. Chromium is launched
with `--proxy-server` pointing at it (bound to the machine's
non-loopback local IP — Chrome implicitly bypasses proxies for
loopback targets, which spike run 49279648693 proved empirically:
zero proxy decisions while denied traffic flowed direct), the
loopback bypass is removed (`<-loopback>`), and DoH/browser resolvers
are disabled (`DnsOverHttps,AsyncDns,BuiltInDnsClient` +
`--disable-dns-over-https`). The proxy resolves each CONNECT /
absolute-URI target **once**, classifies with the shared `nyx-fetch`
SSRF classifier under exact scheme+host+port `RenderGrant`s (blank
reason = no grant), **connects to a pinned validated IP** (never
re-resolves), then tunnels or forwards. Every decision (allow/deny)
is emitted through the runtime's audit callback, including the
sandbox-downgrade startup warning. `capabilities.navigate` is
dynamic: claimed only while the proxy task is alive; proxy death
fails navigation closed. Superseded pages are closed explicitly.
CDP Fetch interception was **removed**: the proxy supersedes it — a
check-then-continue design re-resolves in Chromium (TOCTOU R-01) and
covers only the page session (R-02), while the proxy pins and sees
all TCP egress classes (workers, WebSockets via CONNECT/upgrade,
popups/OOPIF) because the browser itself is pointed at it.

Delivery bug found by spike evidence (run 49281207742, `/proc`
cmdline dump): chromiumoxide prepends `--` to every config arg, so
our `--proxy-server=…` arrived as `----proxy-server=…` and was inert
(zero audit decisions, denied hits landing). Fixed by passing bare
`name=value` switch bodies; the green run's cmdline shows the correct
`--proxy-server=http://10.1.0.97:44483`.

Evidence: [49281713186](https://github.com/20Youssef10/nyx/actions/runs/49281713186)
**green** on pinned Chrome-for-Testing 159.0.8154.59 with the zip
SHA-256 now **asserted** in-workflow (`90a50ae5…a423`, `sha256sum -c`
OK). The strengthened test proves: positive control (granted
same-origin worker's fetch to the formerly-denied host succeeds and
registers hits — attribution anchor the previous run lacked), denied
img/script/worker-fetch/WebSocket produce **zero** new hits on the
counting server with deterministic settle (worker/ws state polling,
no fixed sleep), direct denied navigation refused, and proxy death
drops the capability claim + fails navigation closed.

Still not proven (unchanged): redirect-to-private *during* load,
service-worker network paths, prerender/speculation, preconnect
socket pooling, robots pre-check for rendered navigations (Gate B
M-H), per-principal contexts (M-H), request/byte accounting (M-G).
Gate B items M-E…M-I above remain Phase-1-exit blockers and are not
implemented by this step. The sandbox-on launch path still has no CI
cell (M-F); the spike cell's `--no-sandbox` remains container-only.

### Gate A residual fixes (14 Dec 2026, security re-review follow-up)

Security re-review (`reviews/security-render-gatea-review.md`) verdicts
M-A…M-D partially closed; residuals landed as follows
(M-J/M-K/M-L are the review's additions to Gate A):

- **M-J (G-01, loopback bind):** the proxy now binds `127.0.0.1` only
  (never a LAN address), drops non-loopback peers in the accept loop,
  and keeps `<-loopback>` as defence in depth. The earlier LAN bind
  rested on run 49279648693, which predated the bare-switch fix — its
  `<-loopback>` arrived mangled (`----proxy-bypass-list`) and inert,
  so it never tested the bypass removal. Loopback bind is hermetically
  asserted and proven end-to-end in run 49292002887 (cmdline:
  `--proxy-server=http://127.0.0.1:37005`).
- **M-K (G-05, UDP/WebRTC):** launch switches added and **verified on
  the wire** in run 49292002887's cmdline dump:
  `--force-webrtc-ip-handling-policy=disable_non_proxied_udp` and
  `DnsOverHttps,AsyncDns,BuiltInDnsClient,WebTransport,Quic` in
  `--disable-features`. Effectiveness against actual UDP egress is
  **not** proven (no counting-UDP probe yet) — recorded as residual:
  non-TCP egress remains the documented uncovered family; claim
  language is scoped to TCP/HTTP(S) proxy coverage.
- **M-L (G-02/G-03/G-06):** audit is mandatory — every launch
  constructor takes a `PolicyAudit` (no unaudited variants;
  `discarding_audit()` exists only as an explicit choice); sandbox
  downgrade is its own `SandboxDisabled` audit event; header-reject
  paths (EOF/timeout/oversize) audit `Deny`. Parser: origin-form
  dropped (fail closed — browsers send absolute-form/CONNECT to a
  proxy), duplicate/mismatched `Host` rejected, forwarded `Host`
  rewritten to the classified authority, empty hosts rejected.
  Lifecycle: connection tasks tracked in a `JoinSet` (proxy death
  aborts in-flight tunnels), proxy aborted on config-build errors
  (no detached listener), accept-loop backoff (25ms) instead of
  busy-spin.
- **M-A rebinding evidence:** the resolver is not injectable without
  refactoring the proxy loop, so no alternating-answer integration
  test was added. Mechanism argument stands as evidence: fresh
  resolution per connection at the proxy, classification and pinned
  connect on the identical answer slice, no cache, no fallback —
  plus a successive-answer unit test (`proxy_policy_rebinding_successive_answers`:
  public answer allows, private answer for the same host denies).
- **M-D strengthening (run 49292002887, green):** positive control
  again first (worker fetch `ok`, ≥4 evil hits incl. the WS CONNECT,
  ≥1 recorded `Allow`); denied img/script/worker-fetch/WS zero hits
  with ≥2 recorded `Deny` decisions naming the denied host; redirect
  to the denied host *during* load denied at the proxy with zero
  hits; direct denied navigation asserted **before** proxy death
  (policy-cause label `blocked by render policy`, previous page
  survives via the new pre-check-before-close ordering); proxy-death
  segment correctly labelled (polled capability drop, refusal cause
  `render proxy unavailable`). Chromium arg delivery note: switches
  are passed bare (`name=value`) because chromiumoxide prepends
  `--` (cmdline-verified), and `user_data_dir` uses the dedicated
  builder field (chromiumoxide's own later `--user-data-dir` would
  otherwise override an args-passed one).

### Gate B wiring + Batch D legs (15 Dec 2026)

Gate B wiring landed in `nyx-render`/`nyx-fetch`/`nyx-cli` (Batch D
Step 2): persistent bounded audit sinks (`FileAuditSink` JSONL with
10 MiB single-archive rotation; bounded ring recorder;
`discarding_audit` doc(hidden) test-only), `RenderPolicy`/
`LaunchConfig` (exact grants re-evaluated per navigation, robots
override, deadlines/budgets), robots pre-check for main
navigations (`nyx_fetch::check_robots`, shared cache; subresource
robots remains the crawler's job), per-navigation deadline
(default 30 s), page/byte budgets with counting tunnel pump,
`stats()` accounting, ephemeral/persistent profiles with
drop-cleanup, actions v0 (`click`/`fill`/`wait_for`/`screenshot`),
and real `nyx scrape --render always|auto` CLI wiring (exit 3 +
hint when no browser; file audit at `<state>/render-audit.jsonl`).

Spike dispatches this batch (in order): 49427176342 (SW leg race in
the test harness; settle measured), 49428014339 (SW start timeout
blocked later legs), 49429631763 (hostname leg sandbox bug in test),
49431458593 (actions pass; profile leg empty-storage), 49432366189
(SW pass; profile still empty), **49433042170 (final)**: settle
reps 514/508/501 ms, `SW_LEG_PASS`, popup/iframe zero-hit,
hostname grant/deny, actions legs (click/fill/wait_for 739 ms/PNG),
`PROFILE_LEG_PASS` (localStorage survives same-dir relaunch after
close + lock wait), **counting-UDP leg FAILED substantively**:
WebRTC produced 6 direct UDP packets to the counting listener
(baseline 1) despite `disable_non_proxied_udp` — the M-K switch is
**disproven** for STUN-class UDP in Chrome 159 on this runner; the
leg remains a hard assert so the weekly spike stays red on this
finding until a real UDP containment lands. Sandbox-on attempt:
exit 101 (zygote `No usable sandbox!` FATAL) — environment finding
as expected; sandbox-on remains unproven in CI containers.

Capabilities after Batch D: `navigate`, `input`, `screenshot`
**claimed** (actions legs passed in 49431458593/49432366189/
49433042170; flip landed in `1eae603`). `profiles` stays **false**
(localStorage persistence observed passing intermittently in container runs — PASS in 49433042170/49435207166, UNPROVEN in 49436282465 — flag stays false; cookie persistence unprobed, and
the field's claim bundles both). `screencast`, `intercept`, `pdf`
stay false.

### Final hardening verification run (49445434849, 15 Dec 2026)

Post-Gate-B-closeout hardening (audit single-write/rotation
accounting, Allow grant attribution, exact CLI→render grant
narrowing, overall navigation deadline incl. settle budget,
budget-error surfacing, CLI synchronous ephemeral cleanup;
popup/iframe attempt-evidence legs). Result: **red-on-UDP-only
by design** — control/enforced/direct/redirect segments pass;
settle 485/472/471 ms; SW leg recorded `SW_LEG_UNPROBED`
(container start timeout, intermittent across runs — PASS
recorded in 49432366189/49433042170); popup + iframe legs pass
with page-flag attempt evidence and proxy Deny-delta asserts;
hostname-DNS grant/deny pass; actions legs pass
(`wait_for` 729 ms, PNG verified); profile leg PASS
(localStorage relaunch survival); counting-UDP hard-fails with
6 direct packets (unchanged assert). Sandbox-on step exit 101
(container zygote finding, unchanged). Workflow conclusion:
failure (the UDP leg alone).

### Network-namespace containment attempt (Phase 1.5 R1, 15 Dec 2026)

Implemented `launch_isolated_linux` (Linux-only; honest
`UnsupportedCapability` elsewhere; never silently unisolated when
requested): named netns + veth pair (10.99.0.0/30) created host-side
with sudo fallback, proxy bound to the host veth end accepting only
the peer, peer moved into the named netns, lo/peer configured via
`ip netns exec`, Chrome launched through a wrapper that nsenters a
sleeper holding the namespace (no default route inside; only the
proxy veth is reachable). `Capabilities.network_isolated` claims
true only after setup + launch succeed.

Spike dispatches and findings (isolated leg; brief cap was 6
mechanism iterations, exceeded by one — recorded honestly):
49521663497 `unshare -Urmn` uid_map Operation not permitted (and
plain `unshare -n` lacks privilege as the runner user);
49523801691 wrapper-chain websocket timeout;
49526295026 sleeper-pid scan miss (`/proc/<pid>/netns` is
`net:[inode]`, not the named path);
49527259497 inode-scan miss (sudo child hierarchy);
49528197831 pidfile sleeper works, then DevTools connection
refused (Chrome binds its own loopback inside the ns);
49530006117 stderr URL rewrite routed to stdout (chromiumoxide
reads the DevTools line from stderr) — timeout, empty stderr;
49531342978 sed output redirected to fd 2 — still timeout with
empty stderr (Chrome-in-netns startup not diagnosable from the
chromiumoxide error surface; candidate causes: PAM/sudo session
inside wrapper, Chrome network-service init with no default route).

Disposition: **STOPPED at the dispatch cap.** Host-side setup
(netns add, veth, peer move, lo/peer config, sleeper pidfile) is
proven working in the GH container; Chrome-in-netns launch via
the wrapper is not. `launch_isolated_linux` remains behind its
honest failure mode (errors surface as `BrowserGone`, never a
silent unisolated launch) and `network_isolated` stays false in
production claims. Next attempt should capture wrapper/Chrome
stderr to a file in the wrapper dir and surface it in the launch
error, and/or use a host-side DevTools port forwarder instead of
stderr rewriting. UDP containment remains **not achieved**;
TCP/HTTP(S)/WS containment via the filtering proxy is unchanged.

### UDP containment attempts (final, 15 Dec 2026)

Research (Chromium source, fetched 15 Dec 2026):
`kForceWebRtcIPHandlingPolicy` (`--force-webrtc-ip-handling-policy`,
content_switches.cc) is the documented IP-handling override
(also aliased `--webrtc-ip-handling-policy`); `--disable-webrtc-
encryption` is ignored on stable/beta; **no master WebRTC-disable
switch or feature exists** in the Dec 2026 Chromium switch/feature
database (1549 switches / 5088 features surveyed) — only the
`WebRtc*` tuning-feature family. WebTransport/QUIC disable via
`--disable-features=WebTransport,Quic` is present on every cmdline.

Attempts (counting-UDP leg: loopback STUN listener, sanity packet
baseline 1; WebRTC packet delta must be 0):

| Switch set | Spike run | WebRTC packets |
|---|---|---|
| `disable_non_proxied_udp` (Batch D baseline) | 49433042170 | **6** |
| `default_public_interface_only` | 49435207166 | **6** |
| `disable_non_proxied_udp` + full `WebRtc*` feature family `--disable-features` | 49436282465 | **6** |

All switch sets verified present on the dumped Chrome cmdline.
Disposition (per final-containment brief): switch-hunting stops.
The launch keeps `disable_non_proxied_udp` + the family list
(present, harmless), and the counting-UDP leg keeps its hard
assert — the weekly spike stays red on this leg intentionally
until a real containment lands. **Render path guarantees
TCP/HTTP(S)/WebSocket containment through the filtering proxy;
WebRTC UDP egress is NOT contained on Chrome 159.0.8154.59 by any
available switch set.** No documentation may claim otherwise.

Still unprobed after Batch D (verbatim residual list): shared-
worker egress (dedicated-worker *fetch* and service-worker fetch
are proven; shared workers unprobed), downloads,
prerender/speculation, preconnect socket pooling, OOPIF beyond the
dynamic-iframe leg (cross-origin subframe documents unprobed),
cookie persistence (localStorage intermittent-pass, see above), WebRTC/WebTransport UDP
**containment** (probed: direct UDP observed — switches
insufficient; M-K open), sandbox-on launch in CI (container
zygote failure is an environment finding, not a pass), per-principal
contexts beyond per-launch process isolation (M-H context API
unprobed), `intercept` flag semantics undecided (unused by the
proxy design). Gate B items M-E…M-I are implemented at the
library/CLI wiring level except the UDP containment (M-K), the
M-I promotion of this cell to a required PR gate for
render-touching changes (still dispatch/schedule-only by design),
and server-mode trusted-host conditions (unchanged from Gate A §1).

## Exit criteria

- [ ] Inventory table completed with per-capability evidence (CI run links,
      pinned Chromium + chromiumoxide versions recorded).
- [ ] `Capabilities` defaults per adapter are data-driven from the probe —
      no capability flag true without a passing contract test.
- [ ] Profile mechanism decided and recorded (cookie+localStorage claim
      stands until the mechanism proves more).
- [ ] Managed-runtime manifest shape sketched (name, version, URL, sha256,
      signature) for the Phase 1 bootstrap work — signing key ceremony is
      Phase 4, checksums until then (NFR-9).

**Status:** planned 13 Dec 2026; chromiumoxide pin verified
(`=0.9.1`, rust-version 1.85). Adapter code landed (Phase 1 skeleton,
capability-off per M1). **14 Dec 2026 (Batch 2): Fetch-interception
spike proven (49262816387), then security re-review NO-GO →
containment (`navigate=false` everywhere) → Gate A filtering proxy
implemented, Fetch interception removed (proxy supersedes), proven
green on pinned Chrome-for-Testing 159.0.8154.59 with asserted
SHA-256 (run 49281713186): `navigate` claimed only while the pinning
proxy is alive. Gate A residuals landed same day (loopback-only bind
M-J, mandatory audit + parser/lifecycle hardening M-L, WebRTC
switches verified on cmdline with UDP-effectiveness residual M-K;
spike run 49292002887 green). All other inventory rows still
unprobed; Gate B (M-E…M-I + M-J/M-K/M-L leftovers) remains before
Phase 1 exit. **15 Dec 2026 (Batch D): Gate B wiring landed
(policy/robots/budgets/audit/actions/CLI render); spike legs
49433042170 pass except counting-UDP (direct UDP observed —
M-K containment open) and sandbox-on (container environment
finding). `input`/`screenshot` capabilities claimed on leg
evidence; `profiles` stays false (cookies unprobed).**
