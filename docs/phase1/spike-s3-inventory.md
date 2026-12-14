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
capability-off per M1); **14 Dec 2026 (Batch 2 Step 1): CDP Fetch
interception implemented and proven against pinned Chrome-for-Testing
159.0.8154.59 in the `s3-spike` workflow (run 49262816387 green) —
`navigate` capability claimed on the enforced path only; all other
inventory rows still unprobed.**
