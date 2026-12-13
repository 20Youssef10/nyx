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
(`=0.9.1`, rust-version 1.85); no adapter code yet.
