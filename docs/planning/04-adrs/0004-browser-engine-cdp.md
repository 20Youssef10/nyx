# ADR-0004: Engine-agnostic browser runtimes — Chromium via CDP as the reference adapter; no Node/Playwright runtime dependency

- **Status:** Accepted (13 Dec 2026, Phase 0 gate — S2 green on CI, run 49159276378)
- **Date:** 2026-12
- **Deciders:** Nyx project owner + planning suite

## Context

Rendering is required for JS-heavy pages. The field's approaches:

- Firecrawl: Node + Playwright control plane — brings the full Node dependency tree,
  one runtime per render worker, cold starts, and a wrapper-library release cycle
  (Playwright protocol changes track *their* cadence, not ours).
- Crawl4AI/Browser Use: Python Playwright — same pattern, plus the documented
  "provision Chromium (~2GB+ RAM)" setup experience.
- Steel (open-source steel-browser) proves the alternative: a server that manages
  Chromium over **raw CDP** and exposes a thin API; any Playwright/Puppeteer client can
  attach via the standard CDP WebSocket URL. Their FAQ confirms interop works via plain
  CDP.
- Research notes CDP-specific detection vectors exist (CDP runtime objects, timing
  anomalies), but those are *stealth* concerns — and stealth is deliberately plugin
  territory (ADR-0008), not a reason to choose the substrate.

Nyx's constraints: single Rust binary (ADR-0001/0003) with no Node sidecar; fleet
interop (attach to remote browsers); future browser-runtime flexibility (including
patched runtimes inside the stealth plugin).

## Decision

**Nyx's browser layer is engine-agnostic: any browser engine can drive it.** `nyx-render` defines a protocol-free capability trait (`BrowserRuntime`: navigate / act / extract / screenshot / intercept / HAR / screencast, plus PDF (v2) and profiles (mechanism pending Spike S3; only cookie+localStorage restore is claimed until then) — each adapter declares **probed** capabilities per engine version, unsupported capabilities fail honestly with `configuration_required` rather than being assumed, and **no CDP, BiDi or Playwright types leak above the trait**). Adapters are separate implementations: **Chromium via raw CDP** (chromiumoxide-style driver over WebSocket) is the v1 reference adapter; **Firefox/WebKit via WebDriver BiDi** adapters and out-of-process driver adapters (e.g. a Playwright-driver sidecar) plug in behind the same trait without touching the engine above. An unsupported capability on the selected engine fails honestly (`configuration_required`), never silently.

1. **Launch or attach (three modes — downloading a browser is never mandatory).** Managed: spawn a pinned Chromium from `~/.nyx/runtimes/` (Nyx-signed manifest, `security-and-compliance.md` §2). System: launch or attach the operator's **installed** Chrome/Chromium/Edge (discovered by `nyx doctor` or explicit `browser_path`; its version is stamped in every artefact's provenance, and golden/determinism gates always use managed builds).
   Remote: connect to any `ws://…` CDP endpoint (own grid, remote fleet, or a
   Steel-style service) — session specs accept `cdp_endpoint` only from an **owner-configured allow-list** (authenticated `wss://` off-loopback; loopback attachment is an owner-only `session:cdp` capability; credentialed profiles are never loaded into external browsers without operator trust attestation), making interop a first-
   class mode rather than an afterthought.
2. **Contexts, not processes, are the concurrency unit**; context recycling after
   `max_context_lifecycle` pages (browser-sessions-spec §1.2) to avoid long-lived-
   browser rot.
3. **Trusted input events** via CDP `Input.dispatch*` (not synthetic JS events) —
   better fidelity for interactive apps, independent of page JS (CDP input remains
   detectable; this is a fidelity choice, not a stealth claim — evasion lives only
   in the erebus sidecar, ADR-0008).
4. **HTTP-first crawl economics** (Spider's insight): plain HTTP fetch is the default
   path; rendering engages per `render: never|auto|always` — auto uses signals (empty
   content, SPA markers, meta/headers, JS-required content) — so politeness and
   throughput are not sacrificed to a browser per page.
5. The driver layer is a **trait** (`BrowserRuntime`) so alternative runtimes
   (Firefox/WebKit via **WebDriver BiDi** adapters — a separate protocol, not a CDP dialect — and patched Chromium builds supplied by the
   stealth plugin) plug in as separate adapter crates without touching the engine above. The trait is shaped by **capabilities**, not by any one engine's protocol objects (no CDP targets/sessions, BiDi modules or Playwright types above the trait), and every adapter must pass the same Spike S3 contract inventory (contexts/profiles, interception, HAR, screencast ack flow, PDF, downloads, dialogs, multi-frame) with support reported honestly per capability. Adapters register their capabilities at startup in the binary composition root (`nyx-cli`); core crates depend only on the trait.

## Consequences

**Positive:**

- Zero Node/Playwright/Puppeteer runtime in the stack: single-binary purity holds;
  cold-start and memory characteristics stay Rust-controlled.
- Attach-any-CDP interop: users with existing browser fleets (or remote-browser
  services) use Nyx as the engine on top — a distribution advantage no incumbent
  engine offers locally.
- We track Chromium's protocol, not a wrapper's release cycle; the driver surface we
  depend on (CDP) is stable, well-documented, and versioned by the browser itself.
- HAR capture, request interception, screencast, PDF — all first-class CDP features we
  need for sessions/Studio/evidence — are directly exposed.

**Negative / risks:**

- CDP is lower-level than Playwright's API: more protocol work for us (frames, service
  workers, downloads, dialogs). Mitigation: the surface we need is well-bounded
  (navigation, input, DOM, network, screencast, PDF, cookies, contexts); chromiumoxide
  covers the bulk; the gap list is produced by **Spike S3** (Phase 1 entry) as a published CDP capability inventory against the pinned Chromium. chromiumoxide is pinned exactly (0.9.x; pre-1.0, quiet since Apr 2026) with a budgeted vendor/fork escape hatch behind the trait.
- Playwright *compatibility* for migrating users: covered by exposing a standard CDP attach endpoint for Playwright/Puppeteer `connectOverCDP` (officially "significantly lower fidelity" than the Playwright protocol; Chromium-only, launch-args-sensitive)
  subset (FR-9, v2, spike-gated) — a CDP endpoint, not a runtime dependency and **not** a Playwright wire-protocol clone.
- Chromium protocol churn across major versions: pinned runtimes + per-version adapter
  tests in CI against Chromium stable/beta (NFR-10).

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| Node/Playwright sidecar service (Firecrawl pattern) | Second runtime; dependency tree; wrapper release cycle; breaks single-binary and complicates security surface |
| Python Playwright | Violates ADR-0001 (Python is SDK-only); same sidecar problems |
| chromedp/Go | Language already decided (ADR-0001); Rust CDP ecosystem adequate |
| WebKitGtk/headless-only stack | Chromium's ubiquity (and the site-compatibility reality that target sites are tested against Chrome) makes it the correct default runtime; other engines remain pluggable runtimes, not the default |

## References

- `../01-research/competitive-analysis.md` §6 (Steel CDP interop precedent), Part 2
  (substrate table)
- `../03-specs/browser-sessions-spec.md` (the CDP consumer surface)
- `../03-specs/architecture.md` §2 (`nyx-render`), §5 (browser pool model)
- ADR-0001, ADR-0003, ADR-0008
