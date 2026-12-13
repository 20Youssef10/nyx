# Nyx — Browser Sessions & Actions Specification

> The interactive half of the engine: CDP sessions, the deterministic action language,
> persistent profiles, the agent element API, live view/HITL, and recording. This is the
> surface that replaces Browser Use / Stagehand / Steel-cloud for self-hosters. Decision
> context: ADR-0004 (CDP-direct), ADR-0008 (stealth plugin boundary).

---

## 1. Session model

### 1.1 Lifecycle

```
create ─▶ active ─▶ paused (idle TTL) ─▶ active (touch) ─▶ closed
                │                                    │
                └── crashed ─▶ auto-respawn (state replay where safe)
```

- **create:** `session.create(engine="chromium", profile?, budget?, render_config?)` — `engine` names the runtime adapter (`chromium` = CDP reference adapter; `firefox`/`webkit` = BiDi adapters when shipped; unknown engines fail `configuration_required`) → context (isolated
  cookies/localStorage/indexedDB) inside the browser pool; external endpoint (`cdp_endpoint` on Chromium adapters; the adapter-equivalent endpoint field elsewhere)
  attaches to a remote browser instead (fleet interop — Steel-style remote browsers work
  unmodified).
- **TTL & GC:** idle TTL default 10 min (pauses → frees context memory); hard TTL 2h;
  both configurable per principal budgets; closing persists profile delta when
  `save_profile=true`.
- **Crash resilience:** context supervisor respawns the browser process and replays the
  action log since last checkpoint **where inputs can be re-resolved** (actions carry `checkpoint: true`
  markers at navigation boundaries; credential fills require a fresh origin-bound lease and are never replayed from stored values — replay is best-effort, not magically idempotent); unrecoverable → session `failed` with partial HAR +
  action log preserved for debugging.

### 1.2 Isolation

- One browser context per session for anonymous/public work, no cross-context cookie/storage bleed (CDP
  `Browser.createContext` equivalents). **Credentialed profiles never share a browser process with other principals** — they run process-per-profile (see §4; Spike S3 decides the persistence mechanism).
- Context recycling: pool replaces crawl-render contexts after `max_context_lifecycle` navigations (default
  50) or memory ceiling — prevents the classic long-lived-browser leak/staleness failure.
- Profiles are principal-scoped (ACL): an agent principal cannot mount a profile it was
  not granted, even on the same server.

## 2. Action language (deterministic primitives)

Declarative JSON (or YAML in CLI scripts). Every action returns `ActionResult` (status,
elapsed, screenshot ref optional, elements affected, error code).

### 2.1 Core actions

| Action | Arguments | Notes |
|---|---|---|
| `navigate` | url, timeout | sets session origin; records redirect chain |
| `click` | target, mode: `dom`|`coord` | dispatches trusted CDP input events (not synthetic JS clicks — better fidelity for interactive apps; **no stealth claim**: CDP input remains detectable, and evasion lives only in the v2 erebus sidecar) |
| `fill` | target, value | replaces input value with proper event sequence (input/change) |
| `type` | target, text, interval_ms | human-rate typing option (`interval_ms`) |
| `select` | target, value|label|index | |
| `hover` / `scroll` | target / to: top|bottom|selector, amount | scroll waits for lazy-load settle |
| `press_key` | key, modifiers | |
| `wait_for` | selector|text|time|network-idle|url-change, timeout | network-idle = inflight < N for M ms |
| `extract` | schema, strategy | runs the extraction ladder on current DOM |
| `screenshot` | full|element, format | artifact refs |
| `pdf` | format opts | |
| `evaluate` | js | page-eval under the separate `session:evaluate` grant scope; **denied by default in credentialed profiles**; result JSON-serialized, no ambient Node |
| `set_cookie` / `get_cookies` | … | profile-aware |
| `assert` | condition (selector visible, text present, url matches) | scriptable invariants; failure = hard stop |
| `checkpoint` | — | marks replay-safety boundary |

### 2.2 Selectors / targeting

`target` accepts, in priority order:

1. CSS (`css:` prefix implied), XPath (`xpath:`)
2. **Indexed element refs** (`ref:n12`) — the agent-friendly API: Nyx exposes the page's
   interactive element list with stable per-navigation indices (`ref:42`), mirroring the
   DOM-distillation idea of Browser Use but as a *deterministic* primitive: `session_act`
   with `ref:42` does not need an LLM to interpret the DOM, and the refs come from Nyx's
   own DOM snapshot — cheap, consistent, testable.
3. Text anchors (`text:"Sign in"`, regex with `rx:`), ARIA/semantic (role, label).
4. Coordinate mode (`coord:`) with viewport semantics documented.

**Auto-wait:** every targeting action applies implicit waiting (element attach + stable
viewport) with timeout; no explicit sleep scripts needed for the common cases.

### 2.3 Agent mapping (the Stagehand/act-observe-extract equivalents)

- **`observe`** ≈ Nyx `session_act` with `{"list": true}` → the indexed interactive
  elements with tags (input/button/link/select) and text — cheap, no LLM required.
- **`act("click the login button")`** ≈ optional semantic resolver: Nyx matches the NL
  phrase against element text/role/aria (local heuristic, no LLM) → deterministic
  click; falls back to LLM strategy if user configured — same ladder philosophy as
  extraction.
- **`extract(schema)`** ≈ the extraction ladder on the live DOM (identical machinery as
  page extraction; `strategy_chain` recorded).

This is the deliberate differentiator vs Browser Use: the deterministic path is the
default; LLM-in-the-loop is opt-in and costed. An agent that *knows* what to click
pays zero tokens; an agent that must discover the page can still ask for help.

### 2.4 Script example (CLI YAML)

```yaml
# login-and-collect.yaml — session script
profile: shop-admin          # persisted, encrypted
budget: {pages: 40, minutes: 10}
on_failure: checkpoint_rollback
steps:
  - navigate: https://shop.example.com/admin
  - checkpoint
  - fill: {target: "css:#user", value: "${NYX_USER}"}   # env-substitution, never literals
  - fill: {target: "css:#pass", value: "${NYX_PASS}"}
  - click: {target: "text:Sign in"}
  - wait_for: {selector: "css:.dashboard", timeout: 5000}
  - assert: {selector_visible: "css:.dashboard"}
  - click: {target: "text:Orders"}
  - extract:
      schema: orders-schema.json
      strategy: auto
      into_dataset: shop-orders
  - screenshot: {full: true, name: evidence}
```

Secrets never appear in scripts or action logs (env substitution at runtime; logs record
`value: <redacted>`).

## 3. Live view, human-in-the-loop, recording (Studio)

- **Live view:** CDP screencast (adaptive JPEG quality, ~2–5 fps by default, 10 max; per-frame ack flow-control) via
  Studio WebSocket (`WS /v1/sessions/{id}/view`, short-lived per-session ticket); input bridge lets a human click/type into the same session (CDP input
  events) under a **single-input-owner** rule (while a human owns input, agent actions are rejected with `conflict`, never interleaved) — HITL takeover, like Steel's session viewer, but self-hosted and free.
- **Watch mode (CLI, v1.1):** `nyx session watch <id>` renders low-fps ASCII/frame thumbnails in
  TTY for quick debugging.
- **Recording:** every session can record the action log + HAR; `nyx session export
  --script` turns a recorded interactive session into an editable YAML script — the
  no-code path from "watched a human do it once" to "scheduled automation".
- **Evidence mode:** screenshots + action log + HAR bundled as a hash-manifested evidence bundle
  (sha256 manifest over the bundle; digital signatures are a v2 decision once key management exists — a hash manifest alone is integrity metadata, not a signature) — for QA/audit workflows that need proof of what the agent did.

## 4. Profiles & credentials

- Profiles: versioned encrypted blobs (cookies, localStorage, IndexedDB, cache prefs) —
  snapshot-on-close storage (**mechanism decided by Spike S3**: per-profile `--user-data-dir` processes vs. in-process context restore with a defined storage export/import protocol; until the spike exits, only cookie + localStorage restore is claimed and IndexedDB/cache-prefs restore is experimental); mountable by sessions of authorized principals.
- Credentials vault (v1 minimal): encrypted key-value store (**passphrase-sealed in v1; OS keychain backend in v2** — FR-26); `fill_credential` action with alias resolution bound to **principal + alias + exact origin + session**, one-time and invisible to the agent (script says `cred:shop-admin/
  user`, vault resolves at runtime, value never enters scripts/logs/artifacts).
- Anti-lock-on heuristics (honest v1 scope): consistent UA/TZ/locale per profile; login
  walls detected and reported. Advanced fingerprint spoofing lives in the stealth plugin,
  not core (ADR-0008).

## 5. Network & privacy controls per session

- Egress policy (normative): **all** Chromium traffic — documents, subresources, workers, WebSockets, redirects — traverses the Nyx filtering proxy (or CDP Fetch interception, fail-closed), which enforces scheme/host/IP policy (`security-and-compliance.md` §3) incl. `allow_private_hosts`, and accounts requests/bytes to principal budgets. Navigation schemes are http/https only (`data:`/`blob:` are subresource-only).
- Request interception: blocklists (ads/trackers default-off, selectable lists), resource
  budget caps (max MB per session), media suppression for speed (`block: img,video`).
- CORS/origin isolation preserved (pages stay in their origins); `evaluate` cannot read
  cross-origin DOM (browser-enforced, Nyx doesn't bypass).
- HAR capture: always-available flag; captures pass a deny-by-default redactor (request **and** response `Cookie`/`Authorization`/`Set-Cookie` headers, cookie arrays, bodies, query secrets, URL credentials) by
  default; raw capture requires the owner principal + audit stamp (`--raw-har`) and is unavailable to agent principals.

## 6. Failure semantics

| Failure | Behavior |
|---|---|
| Element not found before timeout | `element_not_found` with page state dump (element list + screenshot ref) — actionable, not "assertion failed" |
| Navigation error (DNS/TLS) | `navigation_failed` with cause; retry ladder on transient codes |
| Action timeout | `action_timeout`; script continues/stops per `on_failure` policy |
| Budget exhausted | hard stop with `budget_exceeded`, session saved, artifacts preserved |
| Browser crash | supervisor respawn + checkpoint replay (§1.1) |
| Human takeover | co-control allowed; action log marks actor `human` vs `principal` — audit-grade distinction |

## 7. What stays out of core (explicit boundaries)

- **Page content never authorises anything.** Instructions embedded in fetched/rendered pages are untrusted data (`source_trust`): they cannot approve tool calls, credential fills, scope grants, private-host access or `evaluate`. Nyx's contribution is actor-attributed audit (`human` vs principal), budgets and hard stops; confirmation policy for consequential agent actions belongs to the host agent.

- No CAPTCHA solving (plugin adapters only, opt-in, audit-stamped).
- No proxy spoofing (proxy *routing* — choosing an egress — is fetch-layer configuration any **operator** may set, subject to policy and grant scopes;
  may set; *fingerprint spoofing* is plugin territory).
- No click-farm patterns, no anti-detection defaults, no "human emulation" theater: typing
  intervals exist as options for users with legitimate compatibility reasons, not as a
  stealth claim.
