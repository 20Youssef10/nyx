# Nyx — Phase 3 architecture (sessions, profiles/vault, ladder completion, LLM `answer`, live view)

> **Status:** design brief for Phase 3 implementation batches. Companion:
> [`PHASE3.md`](PHASE3.md) (execution plan: batches, residuals, gates — written
> by the parallel planning track; this document designs to its batch gates and
> does not duplicate the plan). **Authority:** repo `AGENTS.md` (locked
> decisions and traps) > `docs/planning/03-specs/product-spec.md` §8 (v1/v2
> ledger; v1.0 = Phase 3 exit) > `docs/planning/05-engineering/testing-and-benchmarks.md`
> §6 (quality gates) > the specs cited inline. Roadmap Phase 3:
> `docs/planning/06-delivery/roadmap.md` lines 76–97 (goal, bullets, exit
> criteria). Governing specs: `browser-sessions-spec.md`,
> `extraction-spec.md` (§3, §5, §5.1), `api-spec.md` (§2, §3.4, §4.3, §8),
> `data-model.md` (§2.1, §2.4, §2.5, §3, §4, §6),
> `security-and-compliance.md` (§3, §4, §5, §10, T1/T4/T5/T8/T10/T12).
>
> **Batch gates this design satisfies** (chief arbitration): Batch 0 = spikes
> (netns UDP containment, screencast probe) + budget-estimate/audit fixes
> (architecture touchpoints only, §7.3); Batch 1 = session core, wired live
> **only** behind per-session grants + persistent audit (§1–§2); Batch 2 =
> vault/profiles (§3); Batch 3 = ladder completion (§4); Batch 4 = LLM
> `answer` (§5); Batch 5 = live view/HITL (§6).
>
> **Verification note (16 Dec 2026):** every external fact not already pinned
> in-tree is marked `verify: <source>, 16 Dec 2026` and must be re-checked
> against the primary source (crates.io / docs.rs) at implementation time.
> Nothing unverified is asserted as fact anywhere in this brief. No builds or
> tests were run to produce this document (maintainer-machine rule,
> `AGENTS.md`); implementation batches verify on GitHub Actions.

---

## 0. Locked constraints carried into Phase 3 (do not relitigate)

- Single binary `nyx` with `serve` / `mcp` / `worker` personalities;
  local-first, no accounts/telemetry. Rust core only; SDKs shell to the
  binary, never DB-direct.
- MCP 2026-07-28 via official **rmcp pinned 3.x**, stateless
  (`server/discover` + per-request `_meta`); Sampling/Roots/Logging are
  deprecated — never built on. The Phase 2 MRTR elicitation gate
  (`crates/nyx-mcp/src/lib.rs`: `gate` / `gate_mrtr` / `gate_direct`,
  HMAC-sealed single-use `requestState`, 5-minute TTL) is reused, not
  paralleled (§2.3, §6.3).
- Browser layer is engine-agnostic: the `BrowserRuntime` trait in
  `crates/nyx-render/src/lib.rs` is the only browser abstraction above
  engine crates; **no chromiumoxide/CDP/BiDi types above the trait**
  (ADR-0004). Chromium/CDP (`chromiumoxide =0.9.1`, in-tree pin) is the v1
  reference adapter. Capabilities are claimed only per passing probe
  (`Capabilities` flags; today `navigate`/`input`/`screenshot` claimed,
  `profiles`/`screencast`/`intercept`/`pdf`/`network_isolated` false).
- Determinism = pure pipeline over the same snapshot + options (incl.
  `recipe_hash`, plugin hashes) + pipeline version + deterministic strategy
  (product-spec NFR-8; `api-spec.md` §10). Learning and LLM strategies are
  labelled and excluded. Render determinism is given snapshot bytes, not
  given URL.
- Only `nyx serve` fires schedules (scheduler lease, Spike S1); atomic
  lease/fencing claims in all backends; **no** file-lock model, **no**
  `--no-lock` blob mode.
- SSRF: fetch path resolve-once/pinned-IP/per-redirect revalidation; render
  path **all** Chromium TCP traffic through the Nyx filtering proxy
  (`ChromiumCdpRuntime`; resolve-once → SSRF classifier + exact
  scheme/host/port grants → pinned connect → mandatory audit). UDP
  (WebRTC/WebTransport) containment is **not** claimed until the Batch 0
  spike passes (§7.1) — Phase 1 exit recorded 6 direct STUN UDP packets
  under every switch set tried on Chrome 159 (`docs/phase1/spike-s3-inventory.md`).
- Page content is always `source_trust: untrusted_web_content`; it never
  authorises tools, credentials, scopes, private hosts, or `evaluate`
  (security T10; `browser-sessions-spec.md` §7).
- Identities never merge: owner / provisioned agent principals / server
  API-key principals; dangerous powers need grant scopes (security §10
  matrix; `nyx-auth::scopes` in-tree). `admin` does not imply other grants.
- Optional MCP ops (`answer`, `search`) are always advertised and return
  `configuration_required` (503) until configured — never hidden.
  `search` stays 503 in Phase 3 (FR-45 adapters are Phase 5).
- Profiles: only cookie+localStorage restore is claimed pending Spike S3;
  IndexedDB experimental-only. Credentialed profiles never share a browser
  process and never mount over remote endpoints without attestation.
- Dependency direction (`scripts/check-deps.py` ALLOWED map is operative):
  surfaces → `nyx-iface` → platform → engine → store, with the two
  documented exceptions. `nyx-iface` defaults to serde/serde_json/schemars
  only (utoipa opt-in for `nyx-server`; tokio never enters it).

### 0.1 Crate decisions (summary; justification in §8)

| Decision | Choice | One-line reason |
|---|---|---|
| Session service | **New crate `nyx-session`** (platform layer, like `nyx-jobs`/`nyx-monitors`) | Needs store+auth+render+extract composition; putting it in `nyx-render` (engine, →fetch only) or `nyx-server` (surface) breaks the direction rule and blocks stdio-MCP hosting |
| Vault/profiles crypto | **New crate `nyx-vault`** (narrow dep surface) | Isolates new crypto deps and the unlock lifecycle from `nyx-auth`'s identity-only role; `nyx-session` depends on a narrow trait |
| LLM provider client | **New crate `nyx-llm`** (provider abstraction only) | Keeps HTTP/egress out of the pure `nyx-extract` pipeline; `nyx-extract` consumes an injected trait object, fakeable in tests |
| `BrowserRuntime` extension | **Extend in place** (`nyx-render`), typed actions from `nyx-iface` | One mapping per action, no mirror types; new edge `nyx-render → nyx-iface` mirrors `nyx-extract → nyx-plugin-api → nyx-iface` |
| Recipe learning execution | **Meta-op in `nyx-extract`** (pure) + **job kind in `nyx-jobs`** | Learning/runtime split is normative (`extraction-spec.md` §3.2, §5); the job wrapper owns audit/budget/lease |
| `answer` execution | **Service in `nyx-jobs`** over the `nyx-llm` provider trait | Already owns store/auth/extract composition; sync surfaces delegate exactly as `recall` does today |
| Live view transport | **`nyx-server`** (WS endpoint + tickets); primitives in `nyx-render` | Tickets/Studio auth are surface concerns; screencast is an adapter capability |

No other new crates. `nyx-plugin-runtime` (WASM host, FR-43b) and
`nyx-erebus` (stealth sidecar, FR-44) stay workspace-excluded v2 stubs;
Phase 3 adds no runtime and links no sidecar.

---

## 1. Session core

### 1.1 How sessions extend `BrowserRuntime`

**Rule restated:** above the trait there are only `nyx-iface` types
(serde/schemars JSON shapes) and `std` types (`Duration`, `Vec<u8>`).
chromiumoxide `Page`/`Element` handles, CDP session ids, and BiDi types
never appear in a signature, a return value, or an error above the trait.
The adapter translates; it may keep handles below the trait freely.

The trait gains Phase 3 methods as **defaulted** methods following the
existing v0 pattern (`click`/`fill`/`wait_for`/`screenshot` default to
`UnsupportedCapability`): an adapter implements a method only when its
probe evidence supports the matching `Capabilities` flag, and
`capabilities()` remains the claim. Existing v0 signatures
(`click(&str)`, `fill(&str, &str)`, `wait_for(&str, Duration)`) are kept
for the scrape-render path and become thin adapters over the typed
methods (css target + default timeout), so there is exactly one
implementation of each operation.

```rust
// crates/nyx-render/src/lib.rs — trait extension (pseudocode pinning the
// contract; types live in nyx-iface, see §1.2). New edge:
// nyx-render -> nyx-iface (see §8.1).
use nyx_iface::{
    ElementDump, NavigateOutcome, ScreenshotRequest, SessionAction,
    Target, WaitSpec,
};

pub trait BrowserRuntime {
    fn kind(&self) -> BrowserKind;                 // existing
    fn capabilities(&self) -> Capabilities;        // existing, dynamic health

    fn navigate(&mut self, url: &str)
        -> impl Future<Output = Result<(), RenderError>> + Send;  // existing

    // --- Phase 3 typed surface (all default: UnsupportedCapability) ---
    /// Navigate with session options; returns final URL + redirect chain.
    /// Implementations MUST run the same gate order as `navigate`
    /// (scheme → capability → proxy health → budget → SSRF pre-check →
    /// robots pre-check → deadline-bounded load) and emit exactly one
    /// audit decision per refusal (existing behaviour, unchanged).
    fn navigate_typed(&mut self, _req: &NavigateRequest)
        -> impl Future<Output = Result<NavigateOutcome, RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("navigate_typed")) }
    }
    /// Trusted-input click on a resolved target (dom mode = trusted
    /// input events, never synthetic JS clicks; coord mode per §1.3).
    fn click_typed(&mut self, _t: &Target, _mode: ClickMode)
        -> impl Future<Output = Result<(), RenderError>> + Send { /* default */ }
    fn fill_typed(&mut self, _t: &Target, _value: &FillValue)
        -> impl Future<Output = Result<ResolvedRef, RenderError>> + Send { /* default */ }
    fn type_typed(&mut self, _t: &Target, _text: &str, _interval_ms: u32)
        -> impl Future<Output = Result<(), RenderError>> + Send { /* default */ }
    fn select_typed(&mut self, _t: &Target, _choice: &SelectChoice)
        -> impl Future<Output = Result<(), RenderError>> + Send { /* default */ }
    fn hover(&mut self, _t: &Target)
        -> impl Future<Output = Result<(), RenderError>> + Send { /* default */ }
    fn scroll(&mut self, _spec: &ScrollSpec)
        -> impl Future<Output = Result<(), RenderError>> + Send { /* default */ }
    fn press_key(&mut self, _key: &str, _modifiers: &[String])
        -> impl Future<Output = Result<(), RenderError>> + Send { /* default */ }
    fn wait_for_typed(&mut self, _spec: &WaitSpec)
        -> impl Future<Output = Result<WaitOutcome, RenderError>> + Send { /* default */ }
    /// Current document HTML bytes (post-render). Extraction stays in
    /// nyx-session/nyx-extract above the trait — the ladder never enters
    /// the adapter.
    fn page_content(&mut self) // existing inherent method → promoted, defaulted above
        -> impl Future<Output = Result<String, RenderError>> + Send { /* default */ }
    fn screenshot_typed(&mut self, _req: &ScreenshotRequest)
        -> impl Future<Output = Result<Vec<u8>, RenderError>> + Send { /* default */ }
    fn pdf(&mut self, _req: &PdfRequest)
        -> impl Future<Output = Result<Vec<u8>, RenderError>> + Send { /* default */ }
    /// Sandbox-scoped JS evaluation. Callers (nyx-session) enforce the
    /// `session:evaluate` grant + elicitation BEFORE calling; adapters
    /// additionally enforce result-size/timeout caps. Result must be
    /// JSON-serialisable; non-serialisable → error, never stringified
    /// engine objects above the trait.
    fn evaluate(&mut self, _script: &str, _limits: &EvalLimits)
        -> impl Future<Output = Result<serde_json::Value, RenderError>> + Send { /* default */ }
    /// Deterministic interactive-element dump (§1.4). Pure read of the
    /// current DOM; no input dispatched.
    fn dom_dump_interactive(&mut self)
        -> impl Future<Output = Result<ElementDump, RenderError>> + Send { /* default */ }
    /// Resolve + fingerprint-check a target (§1.4). Returns an opaque
    /// adapter-internal handle boxed as `ResolvedRef` (an opaque token
    /// type defined in nyx-render; never a CDP type). Handles are valid
    /// only until the next navigation/mutation epoch (§1.4).
    fn resolve_target(&mut self, _t: &Target)
        -> impl Future<Output = Result<ResolvedRef, RenderError>> + Send { /* default */ }
    /// Profile-aware cookie read/write (Batch 2; defaulted until probed).
    fn get_cookies(&mut self)
        -> impl Future<Output = Result<Vec<CookieRecord>, RenderError>> + Send { /* default */ }
    fn set_cookies(&mut self, _cookies: &[CookieRecord])
        -> impl Future<Output = Result<(), RenderError>> + Send { /* default */ }
    /// Screencast start/stop (Batch 5; gated on the §7.2 probe +
    /// `Capabilities.screencast`). Frames are opaque JPEG bytes above
    /// the trait; ack flow-control parameters are trait-level values.
    fn start_screencast(&mut self, _cfg: &ScreencastConfig)
        -> impl Future<Output = Result<(), RenderError>> + Send { /* default */ }
    fn stop_screencast(&mut self)
        -> impl Future<Output = Result<(), RenderError>> + Send { /* default */ }

    // Existing v0 methods (click/fill/wait_for/screenshot) retained as
    // css-target shims over the _typed methods.
}
```

Contract notes:

- **No per-action `async-trait`:** RPITIT (`impl Future`) as today, so
  adapters need no new dependency. `nyx-session` drives the trait
  generically over `Box<dyn SessionDriver>`-shaped wrappers where
  dyn-dispatch is needed (the session registry holds heterogeneous
  adapters); the wrapper converts `RenderError` → §8 error data in one
  place.
- **New `RenderError` variants are additive:** `ElementNotFound(String)`
  (carries a dump hint id, mapped to `element_not_found` 422),
  `StaleRef(String)`, `EvaluateDenied(String)`, `ScreencastUnsupported`
  (or reuse `UnsupportedCapability("screencast")` — prefer the latter;
  fewer variants, same mapping). Existing variants map unchanged.
- **HAR/intercept:** `Capabilities.intercept` stays false in Phase 3
  unless a probe proves Fetch-domain interception semantics worth
  claiming (the filtering proxy superseded Fetch interception for SSRF;
  HAR capture, if shipped in Batch 1, is recorded at the proxy/session
  layer — redact-before-store, §1.7 — not via a new trait claim).
  `pdf` flips only on a `Page.printToPDF` probe (inventory row, Spike S3).

### 1.2 Typed action language in `nyx-iface`

`nyx-iface` already carries `CreateSessionRequest` / `SessionInfo` /
`SessionAction` (navigate/click/fill/wait_for/extract/screenshot/
evaluate with plain `selector: String`) / `SessionActRequest` /
`ActionResult` / `CloseSessionRequest` / `SessionSummary`. Phase 3
**extends additively** (v1 additive-changes rule, `api-spec.md` §9):
existing variants keep their wire shape; `selector`-string targets are
reinterpreted as `Target::Css` (documented migration note in the type
docs). New variants and types:

```rust
// nyx-iface (pseudocode sketch — field names snake_case, serde-tagged)

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Target {
    Css      { selector: String },
    Xpath    { expr: String },
    /// Indexed element ref from the last dump (§1.4), e.g. "n12".
    Ref      { ref_id: String },
    Text     { text: String, #[serde(default)] exact: bool },
    /// ARIA role + accessible name (subset match, first in dump order).
    Aria     { role: String, name: String },
    /// Viewport coordinates (CSS pixels, documented semantics §1.3).
    Coord    { x: f64, y: f64 },
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FillValue {
    /// Literal text. Allowed for non-secret fills; audit-redacted in
    /// logs (§2.2) but present in the request (the caller owns it).
    Text { text: String },
    /// `${VAR}` substitution, resolved by nyx-session at runtime.
    /// Requires `env:use` for arbitrary names (§2.1); never resolved
    /// from page content.
    Env { var: String },
    /// Vault credential alias (`cred:<alias>/<key>` wire form in YAML
    /// scripts). Resolved only via the §3.3 lease flow; the value never
    /// appears in any result, log, or artefact.
    Credential { alias: String, key: String },
}

#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionAction {
    // existing: Navigate{url} Click{selector} Fill{selector,text}
    // WaitFor{selector} Extract{} Screenshot{} Evaluate{script}
    Navigate  { url: String, #[serde(default, skip_serializing_if="Option::is_none")] timeout_ms: Option<u32> },
    Click     { target: Target, #[serde(default)] mode: ClickMode /* dom|coord */ },
    Fill      { target: Target, value: FillValue },
    /// Distinct from FillCredential flow: typing with optional
    /// human-rate interval (compatibility option, no stealth claim).
    Type      { target: Target, text: String, #[serde(default)] interval_ms: u32 },
    Select    { target: Target, choice: SelectChoice /* value|label|index */ },
    Hover     { target: Target },
    Scroll    { to: ScrollSpec /* top|bottom|target|amount */ },
    PressKey  { key: String, #[serde(default)] modifiers: Vec<String> },
    WaitFor   { spec: WaitSpec, #[serde(default, skip_serializing_if="Option::is_none")] timeout_ms: Option<u32> },
    Extract   { schema: Option<Value>, strategy: String /* default auto */,
                #[serde(default, skip_serializing_if="Option::is_none")] into_dataset: Option<String> },
    Screenshot{ #[serde(default)] full: bool, format: String /* png|jpeg */,
                #[serde(default, skip_serializing_if="Option::is_none")] target: Option<Target> },
    Pdf       { #[serde(default)] format: String /* a4|letter|… */ },
    Evaluate  { script: String },
    /// Vault lease fill (§3.3). Separate variant so grant/audit gating
    /// is mechanical, never inferred from string prefixes.
    FillCredential { target: Target, alias: String, key: String },
    SetCookie { records: Vec<CookieRecord> },
    GetCookies{},
    Assert    { condition: AssertCondition /* selector_visible|text_present|url_matches */ },
    /// Human-takeover marker in recordings (actor attribution, §6).
    Checkpoint{},
    /// `observe`: return the current interactive dump without acting.
    List      { #[serde(default)] interactive_only: bool /* default true */ },
}
```

Results (additive extension of existing `ActionResult`):

```rust
pub struct ActionResult {
    pub action: String,                 // existing
    pub status: String,                 // existing: "ok" | §8 code
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_id: Option<String>,  // existing
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<String>,              // existing (now: ElementRef ids)
    // Phase 3 additions (all optional/skipped when absent):
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_url: Option<String>,      // navigate/extract provenance
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,    // extract/navigation content ref
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dump: Option<ElementDump>,      // List + failure dumps (§1.4, §1.8)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,           // evaluate/extract payload (redaction rules §2.2)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorDetail>,     // §8 shape, never bare strings
}
```

Every session result envelope — `SessionInfo`, act results, close
summary — gains the standard `source_trust: "untrusted_web_content"`
field (existing `SOURCE_TRUST` const; api-spec §1). Page-derived text in
`value`/`dump` is data, labelled as such.

`CreateSessionRequest` extends additively:
`engine: Option<String>` (adapter name, default `"chromium"`; unknown →
`configuration_required`, FR-21), `profile: Option<String>` (existing),
`cdp_endpoint: Option<String>` (owner-allowlisted remote endpoint;
requires `session:cdp`, §2.1), `budget: Option<SessionBudget>`
(`{pages?, minutes?, bytes?}` — per-session caps, data-model §2.1),
`idle_ttl_s`/`hard_ttl_s` overrides within principal budget ceilings,
`save_profile_on_close: bool` default false. `SessionInfo` gains
`state`, `principal_id`, `profile_id?`, `engine`, `created_at`,
`expires_at`, `budget_usage` — ids and counters only, never page content.

YAML scripts (§1.5) deserialise into the same types; YAML is a
presentation of the JSON shapes, never a second schema.

### 1.3 Target resolution and auto-wait

Resolution priority (pinned, `browser-sessions-spec.md` §2.2):
`ref:` (fingerprint-checked, §1.4) → css/xpath → text → aria → coord.
Each targeting action applies **implicit wait**: poll
attach + visibility/stability (bounding-box stable across two polls
100 ms apart — reuse Spike S4 settle constants' spirit, `SETTLE_POLL_MS`)
up to the action timeout (default 5 s, per-action override). Timeout →
`element_not_found` **with** a fresh dump + screenshot ref in the result
(browser-sessions-spec §6: actionable, never bare "assertion failed").
Coordinate mode: viewport CSS pixels relative to the current viewport
origin, documented as layout-dependent; only valid with `mode: coord`
clicks. Trusted input only: click/fill/type dispatch real input events
(CDP `Input.*` below the trait); synthetic JS `.click()` is forbidden
(fidelity + detectability honesty — no stealth claim is made anywhere).

### 1.4 Element dumps and stable refs

**Dump definition (deterministic, versioned as `dump_version` in the
result):** document-order traversal of the current DOM, filtered to the
interactive set, pinned exactly:

- tags: `a[href]`, `button`, `input` (except `type=hidden`), `select`,
  `textarea`, `[contenteditable]`, `[tabindex]` with value ≥ 0;
- plus ARIA roles `button|link|textbox|combobox|checkbox|radio|switch|tab|menuitem`
  on any element;
- visible only (non-zero box, not `display:none`/`visibility:hidden`
  per computed style — adapter-probed approximation documented per
  adapter), enabled flag recorded (disabled elements listed with
  `enabled: false`, actions on them fail `conflict` with the dump).

```rust
pub struct ElementDump {
    pub dump_version: u32,          // bumps on filter-definition change
    pub navigation_epoch: u64,      // per-session monotonic counter
    pub url: String,                // URL the dump was taken at
    pub elements: Vec<ElementRef>,  // document order
}
pub struct ElementRef {
    pub ref_id: String,             // "n<index>", index in this dump
    pub tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,       // accessible name / label, ≤200 chars
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,       // visible text snippet, ≤200 chars, ws-collapsed
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_type: Option<String>, // <input type=…>
    pub enabled: bool,
    pub visible: bool,
    /// sha256 over (tag, role, name, ordinal-path signature) — the
    /// fingerprint a later `ref:` action must match (§1.4 invalidation).
    pub fingerprint: String,
}
```

**Identity and invalidation (the contract agents rely on):**

- A ref is `(session_id, navigation_epoch, dump_seq, ref_id)`. The
  surface form is just `ref_id` (`"n12"`); epoch/dump_seq are validated
  server-side against the stored last dump for the session. A ref from
  an older epoch is `stale` — never silently applied to whatever now
  sits at that index.
- **Invalidation events** (each bumps `navigation_epoch` or forces a new
  dump): committed navigation (incl. redirect chain completion), reload,
  `history` SPA route change (URL-change detection while waiting /
  between actions), and any mutating action (click/fill may navigate or
  re-render — the *next* action must re-resolve). Read-only actions
  (`list`, `screenshot`, `extract`, `wait_for` success) do not invalidate
  by themselves, but a detected URL change between actions invalidates
  regardless.
- **Fingerprint check:** a `ref:` action re-resolves by fingerprint
  (tag+role+name+path-signature), not by index alone. Match → act.
  Mismatch/absent → `stale_ref` (§8 `element_not_found` family, 422)
  with a **fresh dump attached** so the agent re-plans from current
  state. The runtime never auto-retargets a mutating action to a
  different element — one retry-with-fresh-dump is allowed **only** for
  `list`/`wait_for`/`screenshot` (reads).
- Dump size cap: interactive sets are unbounded on hostile pages —
  cap at 500 elements (`dump_truncated: true` honesty flag beyond),
  text/name snippets truncated as above. Dumps are labelled
  `untrusted_web_content` (page text) and redacted per §2.2 (password
  field values never appear; `value` attributes are never dumped).

### 1.5 Scripts (YAML) and recording → script

```yaml
# login-and-collect.yaml — presentation of the §1.2 types (serde)
profile: shop-admin            # Batch 2; absent = anonymous session
engine: chromium               # default
budget: {pages: 40, minutes: 10, bytes: 52428800}
on_failure: stop               # stop | continue | checkpoint_rollback
steps:
  - {type: navigate, url: "https://shop.example.com/admin"}
  - {type: checkpoint}
  - {type: fill, target: {kind: css, selector: "#user"},
     value: {kind: env, var: NYX_USER}}        # env:use required
  - {type: fill_credential, target: {kind: css, selector: "#pass"},
     alias: shop-admin, key: password}          # credential:use required
  - {type: click, target: {kind: text, text: "Sign in"}}
  - {type: wait_for, spec: {kind: selector, selector: ".dashboard"},
     timeout_ms: 5000}
  - {type: assert, condition: {kind: selector_visible, selector: ".dashboard"}}
  - {type: extract, schema: "orders-schema.json", strategy: auto,
     into_dataset: shop-orders}
  - {type: screenshot, full: true}
```

Script rules (enforced at parse/`session run` load and at
`POST /v1/sessions/{id}/actions` equivalently):

- Secrets never literal: `fill` with `{kind: text}` whose target matches
  `input[type=password]` is rejected at script-load (lint) with a hint
  to use `fill_credential`/`env`; the session service re-checks at
  execution (scripts are untrusted input to the service).
- `env:` substitution resolves only names the principal's `env:use`
  grant covers (owner-run local scripts by default; agents denied
  arbitrary env — security §5).
- Grants are **never baked into a script**: replay re-checks every
  grant (§2) at execution time. A script recorded under an owner run
  confers nothing when replayed by an agent principal.

**Recording model.** Every session appends to the durable ActionLog
(data-model §2.5: `(session, seq, action, args_hash, result_ref, at)`),
extended with `actor: principal|human`, `grant_scopes_used`, and the
redacted action payload (fill values → `<redacted>`, credential aliases
kept, `evaluate` scripts → hash only). HAR (§1.7) is recorded when
enabled. `nyx session export --script` (CLI) / Studio export maps the
log to YAML steps: navigations use the *requested* URL (final URL in
`result_ref`), human actions included with an `# actor: human` comment,
checkpoints preserved, `evaluate` steps emitted as comments
(`# evaluate sha256:… — not replayable by default`, §3.4).

**Replay determinism contract (stated plainly):** live replay is
**best-effort, not magically idempotent** (browser-sessions-spec §1.1).
Determinism (NFR-8) covers extraction over snapshot bytes; a script
replayed against a live site may diverge (site changed, A/B, timing).
Replay semantics are defined in §3.4 (checkpoints, re-resolution,
explicit non-replays). Any documentation claiming script byte-determinism
against live URLs is a defect.

### 1.6 Session lifecycle, hosting personality, and recycling

**State machine** (stored rows in `nyx-store` `sessions` table, §8;
data-model §2.5 states `active|paused|crashed|failed|closed`):

```text
Creating ──▶ Active ⇄ Paused (idle TTL; touch resumes)
                │
                ├──▶ Crashed ──▶ Recovering ──▶ Active (replay §3.4)
                │                   └──▶ Failed (unrecoverable; HAR+log kept)
                └──▶ Closing ──▶ Closed (profile saved iff save_profile)
Hard TTL ──▶ Closing (budget_exceeded semantics, §1.8)
```

- **create:** reserve budget (§7.3), issue attenuated session grants
  (§2.1), launch/attach runtime (§1.7), load profile if granted
  (Batch 2). Unknown `engine` → `configuration_required` (503), never a
  silent fallback to Chromium.
- **act:** every action re-checks session state (`Active` only; `Paused`
  auto-resumes on touch unless hard-TTL passed), grants (§2), input
  ownership (§6.2), and budgets before dispatch. `last_active` updated
  per action batch.
- **idle TTL** default 10 min → `Paused` (context memory reclaimable;
  the browser process may be recycled for anonymous work, never for
  credentialed process-per-profile sessions mid-login — those pause in
  place). **Hard TTL** default 2 h → `Closing`. Both clamped by the
  principal's budget ceilings (`session_minutes`); owner may raise
  locally, agents may not exceed their grant.
- **crash:** supervisor marks `Crashed`, attempts §3.4 recovery; success
  → `Active` with a `session.recover` audit event and replay gaps
  reported in the next action result; failure → `Failed` with partial
  HAR + ActionLog preserved (debugging artefacts, redacted default).

**Which personality hosts sessions (explicit decision):**

- **`nyx serve` is the primary host.** Long-lived process; owns the
  browser pool; already the only personality that fires schedules
  (precedent: long-lived ownership lives in `serve`). REST
  (`§3.4` routes), streamable-HTTP MCP (`/mcp`), and Studio live view
  share one `nyx-session` registry in-process. Sessions survive client
  disconnect; they die with the `serve` process (journal enables
  explicit resume/replay, never silent resurrection).
- **stdio `nyx mcp` hosts sessions engine-direct** (embedded), scoped
  to its provisioned agent principal, under identical grant/audit rules.
  Rationale: the 30-second wedge demo (roadmap exit criterion 4) is
  stdio-MCP-first; sessions there are for the agent-process lifetime.
  stdio exit kills hosted browsers after orderly close where possible;
  journal rows persist for inspection/replay. No cross-process session
  attach in v1 except through `serve` or an explicit external CDP
  endpoint (`session:cdp`).
- **CLI `nyx session run <script.yaml>`** is a one-shot embedded host:
  create → run steps → close (`save_profile` per script/flag) in one
  process. `nyx session watch` stays v1.1 (roadmap).
- Concurrency: `concurrent_sessions` budget (data-model §2.1) enforced
  at create in the host process against the store count for the
  principal; `(n+1)`th create → `budget_exceeded` (429). Pool size is
  bounded by host config + memory ceiling regardless of grants.

**Context recycling (soak-readiness, roadmap exit criterion 2):**
anonymous/public contexts recycle after `max_context_lifecycle`
navigations (default 50, architecture §5) or a per-context memory
ceiling; interactive sessions recycle on TTL/memory. For the 24 h soak:
the pool replaces contexts underneath long sessions only at checkpoint
boundaries (§3.4), carrying profile state via the Batch 2 sealed
snapshot; credentialed work recycles by process restart + profile-dir
reuse. Leak budgets reuse the Phase 1 soak method (RSS sampling,
slope gate) as a Batch 1/5 acceptance run — numbers are measured there,
not asserted here.

### 1.7 Render-path safety for sessions (normative)

1. **All** browser traffic traverses the existing filtering proxy
   (documents, subresources, workers, WebSockets, redirects, popups/
   OOPIFs for their TCP traffic). No session launch path bypasses it;
   `navigate` capability remains dynamic on proxy health (dead proxy →
   claim drops, navigation refused fail-closed — existing behaviour).
2. **Per-navigation grant checks:** `RenderPolicy` grants
   (exact scheme+host+port + reason) are re-evaluated per navigation
   and per proxied connection (existing). Session creation derives the
   runtime's `RenderPolicy` from the principal's `net:private` grant
   only (host-exact, reason-stamped `session principal <id>`); a session
   grant never widens beyond the principal's scopes (§2.1 attenuation).
   Robots: main-navigation pre-check honoured unless the principal
   holds `robots:override` (reason + attestation, audit-stamped
   pre-execution). Subresource robots remains the crawler's job.
3. **External endpoints:** `cdp_endpoint` attaches only to
   owner-allowlisted endpoints (operator config), requires
   `session:cdp`, authenticated `wss://` off-loopback, loopback attach
   owner-only (security T12). Credentialed profiles over external
   endpoints additionally require operator trust attestation (§3.2) —
   default deny. Remote-adapter traffic policy is the endpoint
   operator's; Nyx still applies its grant/robots pre-checks to
   navigations it initiates and audits the attach.
4. **`evaluate`:** requires `session:evaluate` (§2), denied by default
   in credentialed profiles, elicitation-gated over MCP (§2.3). Page
   content can never authorise it: extract/list results are data;
   nyx-session never derives a grant decision from page text, LLM
   output, or script comments. Result caps (bytes/time) enforced;
   scripts hashed (never stored/logged verbatim) in audit/ActionLog.
5. **HAR:** deny-by-default redactor (request+response
   `Cookie`/`Authorization`/`Set-Cookie`, cookie arrays, bodies, query
   secrets, URL credentials) before store; raw HAR requires owner
   principal + audit stamp, unavailable to agents (browser-sessions §5).
6. **UDP residual:** until the Batch 0 netns spike passes (§7.1), all
   session documentation and `doctor` output state TCP/HTTP(S)/WS
   containment only; WebRTC UDP egress is NOT contained. If the spike
   passes, `network_isolated` may be claimed for isolated launches and
   the docs update in the same batch — claim only what passes.

### 1.8 Session failure semantics

| Failure | Behaviour (pinned) |
|---|---|
| Element not found / stale ref | `element_not_found` (422) + fresh dump + screenshot ref (§1.4) |
| Navigation error (DNS/TLS/proto) | `navigation_failed` with cause; transient retry ladder (existing fetch policy) |
| Action timeout | `action_timeout`; script continues/stops per `on_failure` |
| Assert failure | hard stop of the script batch; session stays `Active`, resumable |
| Budget exhausted | hard stop `budget_exceeded`; session saved, artefacts preserved |
| Browser crash | supervisor respawn + checkpoint replay (§3.4) |
| Human takeover (§6) | agent actions rejected `conflict`; log marks actor `human` |
| Grant missing/revoked mid-session | `authz_scope_missing` for that action class only; session survives |

## 2. Grants and audit for sessions (Gate B)

**Gate B rule (Batch 1 entry condition):** no session route goes live
until per-session grant checks **and** persistent audit are wired and
reviewed. Phase 2 shipped routes advertised-but-inert
(`configuration_required`); Batch 1 replaces inertness with live
execution **behind** this section, never ahead of it.

### 2.1 Scopes and per-session grants

Session-relevant scopes (security §10 normative names; in-tree
`nyx-auth::scopes`):

| Scope | Needed for | Notes |
|---|---|---|
| `session` (base) | create/act/close/list | Never self-authorises any grant below |
| `session:evaluate` | `evaluate` actions (+ semantic-resolve LLM fallback is `llm:egress`, separate) | Denied by default in credentialed profiles; MCP-elicitation-gated |
| `session:cdp` | `cdp_endpoint` attach | Owner allow-list only (T12) |
| `credential:use` | `fill_credential` | Origin-bound one-time leases (§3.3) |
| `profile:mount` | mounting a named persistent profile | Principal-ACL-checked (§3.4→§3.2) |
| `net:private` | private/loopback/link-local render targets | Exact-host session grants, reason-stamped |
| `robots:override` | main-navigation robots bypass | Reason + attestation, pre-execution audit |
| `llm:egress` | LLM semantic act-resolve / `llm:` extract strategy | Per-principal `llm_usage` budgets (§5) |
| `env:use` | `${VAR}` script substitution beyond allow-listed names | Owner-run local scripts by default |

**Per-session grant record** (new `session_grants` rows in `nyx-store`,
§8): `(session_id, principal_id, scope, constraint_json, issued_at,
expires_at, revoked_at?)`. Lifecycle:

- **Issuance (attenuation):** at create, the session grant set =
  requested ∩ principal-held scopes. Approval never mints: elicitation
  (§2.3) confirms intent, the principal must still hold the scope
  (api-spec §4.3 rule). Owner principal passes all scopes by the
  documented `kind == Owner` rule in `require_scope` — callers pass the
  owner value only for interactive/loopback callers, as today.
- **Constraints:** `credential:use` and `profile:mount` grants carry
  `{alias|profile_id}` constraints where the create request names them;
  unconstrained grants still require the per-use origin/ACL checks
  (§3.2/§3.3). `net:private` constraints are exact hosts.
- **Expiry:** session grants die with the session (hard TTL) or earlier
  on revocation. Principal revocation kills all its sessions' grants
  immediately (checked per action against the live principal row, not
  only at create).
- **Revocation:** close, hard-TTL expiry, principal revoke, or operator
  `session revoke` (owner/admin) set `revoked_at`; subsequent actions
  fail `authz_scope_missing`. No silent re-issue: a new session is a
  new grant decision.

### 2.2 Persistent audit trail

**System of record:** `nyx-store` append-only `audit_events`
(data-model §2.6: principal, op, resource ids, policy decisions —
**ids and hashes only, never page content, never script bodies, never
secret values**), written via `PrincipalService::audit` as today.
The render proxy's JSONL sink (`FileAuditSink`, 10 MiB rotation) remains
the enforcement log; nyx-session bridges the two by wrapping the
`PolicyAudit` callback per session so each `PolicyDecision` is also
projected to an `audit_events` row carrying `(session_id,
principal_id, grant reason)`. Sink schema gains optional
`session`/`principal` fields (additive; old lines stay readable).

Named audit events (stable strings; `decision` = `allow|deny`):

```
session.create            session.close        session.expire
session.attach_cdp        session.crash        session.recover
session.act.<kind>        (navigate|click|fill|type|select|hover|scroll|
                           press_key|wait_for|extract|screenshot|pdf|
                           assert|checkpoint — allow rows for grant-class
                           actions; deny rows carry the missing scope)
session.action.evaluate   session.action.credential_fill
session.profile.mount     session.profile.save
session.grant.issue       session.grant.revoke
session.hitl.takeover     session.hitl.release
session.view.ticket_issue session.view.connect
elicitation.decision      (existing gate rows, reused unchanged)
llm.egress                (per §5; recorded in llm_usage + audit stamp)
```

`args_hash` (sha256 of canonical action JSON with secrets redacted
*before* hashing inputs are taken from the redacted payload — hash of
`<redacted>` placeholders, never of secret values) joins ActionLog,
`audit_events.detail`, and elicitation `params_hash` so one action is
correlatable across all three.

**Append-failure visibility (Batch 0 fix, architecture touchpoint):**
Phase 2 residual — audit appends are swallowed (`let _ =`) at most
sites. Phase 3 pins: (a) **consequential classes fail closed** —
`evaluate`, `fill_credential`, `profile.mount`, `cdp attach`, grant
issue/revoke, and elicitation decisions: if the audit append fails,
the action does not execute (`storage_busy`-family error, retryable);
(b) ordinary actions (navigate/click/list/extract) proceed but the
failure increments the sink's `dropped` counter, surfaced in
`RenderStats::audit_dropped` / `/metrics` (`nyx_audit_dropped_total`)
and `nyx doctor` — visible, never silent; (c) the Batch 0 fix replaces
`let _ =` swallows on the session paths in (a) with propagated errors.
Audit must never take down the proxy enforcement path itself (existing
`FileAuditSink` contract: write failures count, never panic).

### 2.3 Elicitation composition

api-spec §4.3 already lists *"session evaluate-class actions, when
sessions exist"* plus any action requiring a grant scope
(`session:evaluate`, `session:cdp`, `credential:use`, `profile:mount`)
as consequential. Batch 1 wires exactly that list into the existing
`consequential_scope()` map in `crates/nyx-mcp/src/lib.rs`
(`session_act` with any evaluate/credential/cdp/profile-mount action →
the corresponding grant scope; mixed batches gate on the strongest
scope, summary names session id + action kinds + target origin —
identifiers and hashes only, never page content or secrets).

Composition rules (unchanged gate semantics, applied per action batch):
scope check first (no gate prompt when the principal lacks the scope) →
capability check (fail-closed `elicitation_unavailable` for
MRTR-less clients; Studio confirmation UI is the manual path, owner
decision D2) → single-use sealed state binding
`(principal, tool, params_hash, session_id)` with 5-minute TTL.
Approval executes the batch **once** (replay declines). Over REST/CLI
there is no MCP gate (api-spec §4.3 is an MCP-surface control); the
grant checks of §2.1 still apply identically. HITL (§6.3) reuses the
same confirmation UI for its manual path — no parallel system.

## 3. Profiles and vault v0 (Batch 2)

### 3.1 Passphrase-sealed vault crypto — options analysis

Security §5 pins the shape: passphrase-sealed file (`~/.nyx/vault`),
argon2-derived key; OS keychain is v2 (FR-26 full). Candidates for the
AEAD/format layer (argon2 0.6 is already in-tree via `nyx-auth` —
workspace pin verified in `Cargo.toml`):

| Option | Shape | Verify before adopting (16 Dec 2026) |
|---|---|---|
| **A. XChaCha20-Poly1305 AEAD + argon2id KDF (recommended)** | Versioned header `{aead_id, kdf_params, salt, nonce}` + ciphertext via `chacha20poly1305` (RustCrypto AEAD family); smallest new-dep surface; HKDF context labels for per-profile subkeys | `chacha20poly1305` licence + MSRV ≤ 1.94 + maintenance: verify on crates.io, 16 Dec 2026. `hkdf`/`sha2` (sha2 0.11 in-tree): verify `hkdf` licence/MSRV on crates.io, 16 Dec 2026. `zeroize` for key material: verify licence/MSRV on crates.io, 16 Dec 2026 |
| B. `age` format (`age` crate) | Standardised passphrase file encryption (scrypt stanza) + X25519 stanza support; interoperable tooling story | `age` licence + MSRV ≤ 1.94 + maintenance + stanza suitability for per-record subkeys: verify on crates.io/docs.rs, 16 Dec 2026. Heavier format than A for a single-purpose vault |
| C. libsodium sealed boxes (security §5's earlier wording) | `crypto_secretbox`/`sealedbox` via libsodium bindings | Binding crate maintenance/licence/MSRV + native-lib packaging cost across platform cells: verify on crates.io, 16 Dec 2026. Rejected unless A/B probes fail — FFI + per-cell linking is the heaviest option |

**Decision:** adopt **A**, with B as the probe fallback if A's
verification fails. No version numbers are asserted here; Batch 2's
first task is the dated crates.io verification record (licence via
`cargo deny`, MSRV against the 1.94 floor, maintenance activity), in
the Phase 2 Batch 0 probe pattern. `unsafe_code = forbid` (workspace
lint) is unaffected — all candidates are safe Rust.

**Key lifecycle (pinned semantics):**

- `Unlock(passphrase)`: argon2id with header-recorded parameters
  (memory/time lanes chosen at seal time, re-derivable on unlock;
  parameters ratchet upward on re-seal — never silently weakened).
  Master key held only in memory of the hosting process (`zeroize` on
  lock/drop), never written to disk, store, logs, or env.
- Unlock surfaces: owner-interactive CLI prompt, Studio owner session,
  or `NYX_VAULT_PASSPHRASE` env (**owner-local processes only** —
  profiled env files are operator-trusted config, same class as
  `nyx.toml`; agents never receive it). Agent principals never unlock:
  they hold `credential:use` leases against an already-unlocked vault
  service in the host process. Locked vault + credential action →
  `configuration_required` with hint, never a passphrase prompt to an
  agent surface.
- `Lock`: zeroise master key; outstanding leases die with it (§3.3).
  Passphrase change = re-seal with fresh salt/nonces (new header
  version); old blobs undecryptable by design.
- Per-profile keys: HKDF-SHA256(master, context=`nyx-profile:<id>`) —
  profile compromise does not yield credential keys and vice versa.
  Credential records sealed under HKDF(master, `nyx-cred:<alias>`).

### 3.2 Profile persistence (Spike S3 claim, strictly)

- **Claim:** cookie + localStorage restore only. IndexedDB/cache-prefs
  restore is experimental-only (`profile.experimental_indexeddb: true`
  probe flag in the profile record; never in docs claims, never flipped
  by default). `Capabilities.profiles` flips true only when the Batch 2
  cookie-persistence probe passes (Phase 1 record: localStorage
  relaunch survival observed PASS intermittently in containers; cookies
  unprobed — flag stayed false).
- **Mechanism (v0):** per-profile `user-data-dir` under
  `~/.nyx/profiles/<prof_id>/` (0700 dir / 0600 files) for the live
  browser process, **plus** a sealed snapshot-on-close export
  (cookies + localStorage via storage-state export below the trait,
  plus UA/TZ/locale fingerprint-consistency settings per profile —
  browser-sessions §4 anti-lock-on heuristics, honest scope) sealed
  with the per-profile key into the blob store (`nyx-store`,
  data-model §2.5 `prof_…` record: label, owning principal ACL, sealed
  blob ref, snapshot version). Restore = unseal → import into a fresh
  dir at create. Live dirs are plaintext Chromium state on the
  operator's disk; the **sealed snapshot is the at-rest secret** — docs
  state this plainly (same honesty class as "the DB file itself is not
  treated as secret storage", data-model §5).
- **Isolation:** credentialed profiles run **process-per-profile**
  (dedicated browser process, never the shared pool — architecture §5).
  Anonymous sessions may share a process across isolated contexts.
  Mounting requires `profile:mount` + principal ACL match (agents
  cannot mount profiles they were not granted). **Never** mount a
  credentialed profile over an external/remote endpoint without
  operator trust attestation (explicit config allow-list entry naming
  the endpoint + audit stamp); default deny.
- Rows: `profiles` + `profile_principals` ACL join in `nyx-store`
  (both backends, §8); snapshot blobs via the existing content-addressed
  blob store (tempfile→fsync→rename/object-put before DB commit).

### 3.3 Credential references and the `credential:use` flow

Vault records: `alias → {keys: {key → sealed secret}, origins: [exact
origins]}`. The `fill_credential`/`FillCredential` flow:

1. Script/action names `(alias, key, target)` only — **never a value**.
2. nyx-session checks, in order: session `Active`; principal holds
   `credential:use`; session grant constraint covers `(alias)` if
   constrained; current page origin **exactly equals** one of the
   record's bound origins (scheme+host+port of the committed
   navigation — redirects re-bind origin); vault unlocked.
3. Issues a **one-time lease** `(principal, alias, key, origin,
   session_id, expires_at=now+60s, lease_id)`; unseals the value into
   host-process memory only; dispatches trusted input through the
   trait; zeroises on fill/expire. Lease is consumed on use — replay
   or second fill mints a fresh lease (fresh checks incl. origin).
4. Audit: `session.action.credential_fill` with alias/key/origin/
   lease_id hashes — **never the value, never the typed text length
   beyond a bucketed size class**. ActionLog payload `<redacted>`.
   Screenshots/HARs of credentialed sessions carry profile-class ACLs
   (T4) and the redactor runs before store.
5. Page content receives the secret **only** as typed input on the
   bound origin (that is the feature); it is never returned to the
   calling agent, never in any result envelope, never exfiltratable
   by `evaluate` results (evaluate denied by default in credentialed
   profiles; even when granted, its results pass the same redactor for
   sealed-value patterns — defence in depth, documented as such).

### 3.4 Crash replay (what is journaled, replayed, never replayed)

**Journaled (durable, `nyx-store` `action_log` + blob refs):** every
action's redacted payload + `args_hash` + result refs (screenshot/
snapshot/dump ids), actor, grant scopes used, navigation redirect
requests, checkpoint markers, profile snapshot versions on
`checkpoint`/`close(save_profile)`. HAR (redacted) when enabled.

**Replay semantics (supervisor respawn, browser-sessions §1.1):**
respawn runtime → re-apply profile snapshot (last saved version) →
replay actions **since the last checkpoint** in order, re-resolving
targets against fresh dumps (refs reissued; old refs invalid — agents
must re-`list` after recovery; a `session.recover` event + replay-gap
report is attached to the next act result).

**Explicitly NOT replayed:**

- `fill_credential` values (fresh lease flow; replay pauses at the
  step and reports `replay_gap: credential` for re-authorisation, or
  fails soft per `on_failure`);
- `evaluate` scripts (side-effecting; replay only if the script marks
  the step `replayable: true` and `session:evaluate` still granted);
- literal `fill` text (log holds `<redacted>`; replay re-resolves via
  `env:`/`cred:` references or reports `replay_gap: fill_value`);
- human-takeover input (never reconstructed — recorded in log for
  audit, excluded from script export except as comments, §1.5).

Unrecoverable (respawn fails twice, or profile snapshot corrupt) →
`Failed` with HAR + log preserved. Replay is best-effort by contract —
no exactly-once claim is made for live-site side effects (submits,
purchases); checkpoints bound the re-execution window, they do not
make it idempotent.

## 4. Ladder completion (Batch 3)

Phase 1 shipped ladder v0 (`css`/`xpath`/`jsonld`/`auto` in
`nyx-extract::extract_record`, extension-key schema convention
`x-css`/`x-xpath`/`x-jsonld`/`x-jsonld-type`, missing-stays-missing
validation). Batch 3 adds `semantic` and `heuristic`, recipe
export/import, and pins the `plugin:<id>` slot — all inside the
extraction-spec §3/§5 determinism contract.

### 4.1 `semantic` mapping op — where "semantic" stays deterministic

`semantic` = **readability mapping** (extraction-spec §3.2 step 3): a
pure function `(snapshot DOM, schema, options, pipeline_version) → Vec<CandidateRecord>`
with node-path provenance. Deterministic because every input is pinned:

- main-content region from the existing §2.2 signals (DOM path only —
  the streaming path emits `path: streaming` with limited provenance,
  §2.5 two-path rule, unchanged);
- field affinity scoring from **versioned, in-code tables**: label/
  `<th>`/`<dt>` text matching schema field names (normalised:
  case/underscore/space folding), typed text patterns (currency regex
  for `price`-like fields near the product title region,
  date/ISO patterns, boolean vocabularies), table-header mapping
  (header names ↔ field names), definition-list mapping;
- thresholds and weights are constants of `pipeline_version` — a
  behaviour change bumps the version (artefacts record it, §5 contract).

"Semantic" never means embeddings or an LLM in this rung: embedding
chunk-boundary variants (§4 chunking `semantic`) and `llm:` strategies
are opt-in, labelled, and excluded from the determinism guarantee.
Confidence = the affinity score of the winning assignment, clamped
`[0,1]`; explicit-selector strategies keep their higher confidences
(css 1.0 / jsonld 0.98 / xpath 0.9 today) so `auto` preference order
(deterministic > learned > LLM, then confidence, ladder order breaking
ties) is unchanged in kind.

Anti-hallucination (binding): affinity below threshold → field absent
(record carries `validation: failed: …` diagnostics per-field as
today); **no invented fields, no null-invention** — a field is either
extracted with provenance or missing. Provenance discipline:
`selector` = node path when a stable path exists, else **omitted**
(`skip_serializing_if = "Option::is_none"`, existing `Provenance`
shape) — never a fabricated selector, never `null` where the field is
absent from the type.

### 4.2 Heuristic template learning (meta-op) and recipes

**Split (normative, extraction-spec §3.2 step 4):**

- **Learn (Batch 3 meta-op):** a `nyx-jobs` job kind `recipe.learn`
  (CLI `nyx recipe learn`, REST `POST /v1/recipes/learn`) plus a pure
  core in `nyx-extract`:
  `learn_recipe(snapshots: &[FrozenSnapshot], schema, opts) -> Recipe`.
  Inputs are a **frozen, ordered snapshot set** (dataset version ref or
  explicit snapshot-id list — hashes pinned at submit; a snapshot GC'd
  mid-learn fails the job with coverage reported, never substituted).
  Algorithm (deterministic given the frozen set — learning itself is
  reproducible, but its *output* is a versioned artefact, and runtime
  determinism comes from pinning it): cluster pages by DOM signature;
  per schema field, find features stable across the cluster that match
  the semantic affinity winners (generalise a winning node to a
  selector: prefer `id`/`data-*` anchors, then class-path, then
  positional path — most-specific-stable first); emit per-field
  selector + cluster confidence + support counts.
- **Runtime:** `heuristic` strategy applies a **pinned recipe** by
  `recipe_id`/`recipe_hash` (in options → dedupe key, §5):
  `extract_record(..., strategy="heuristic", recipe_hash=…)`. Pure
  function of (snapshot, schema, recipe, pipeline_version). `auto`
  ladder order becomes css → xpath → jsonld → semantic → heuristic
  (pinned recipe only) → `llm:` (opt-in) → `plugin:` (slot).

**Recipe artefact format** (JSON file + `recipes` store rows, both
backends):

```jsonc
{
  "recipe_id": "rec_…", "recipe_hash": "sha256:…",   // hash over canonical fields below
  "version": 1, "pipeline_version_range": ">=0.3.0 <0.4.0",
  "schema_hash": "sha256:…",                          // schema the recipe was learned for
  "source_snapshots": ["sha256:…", "…"],              // frozen set provenance
  "fields": { "price": {"selector": "…", "strategy": "css",
                         "confidence": 0.92, "support": "38/40"} },
  "licence": "Apache-2.0", "author": "…",             // SPDX required for shared/indexed
  "created_by": "prn_…", "created_at": "RFC3339"
}
```

**Trust:** recipes are **data, never code** — selectors + options only,
validated against the schema (unknown fields rejected), size-capped,
no script execution, no network. Import (`nyx recipe import` /
`POST /v1/recipes/import`) treats the file as untrusted input:
parse-and-preview (field list, licence, pipeline range, source hashes)
before enable; incompatible `pipeline_version_range` fails with a
clear version message (§5 graceful degradation). `recipe_hash` pins
exact bytes in artefacts' dedupe keys, so a tampered/swapped recipe is
a different hash — detectable, never silently applied.

### 4.3 `plugin:<id>` slot (internal only)

`nyx-plugin-api::StrategySlot` (existing: `id()` + pure
`extract(html, spec) -> SlotOutcome`) is the v1 slot, unchanged in
shape. Batch 3 registers the internal strategies behind it and pins:
unconfigured `plugin:<id>` → `configuration_required` (503) with the
slot id named; configured internal slots run in-process as ordinary
deterministic strategies (plugin hash = crate-internal impl hash,
recorded in `options_hash` when present). **No WASM runtime, no
external code loading, no `plugin:install` enablement path in v1**
(FR-43a vs FR-43b/Phase 5; `nyx-plugin-runtime` stays excluded).

### 4.4 Measuring F1 ≥ 0.95 on the 60-target suite without leakage

Roadmap Phase 3 exit criterion 1 + testing §6 gate. Protocol (pinned
here; executed in `PHASE3.md`'s Batch 3 gate):

1. **Freeze first:** the 60-target suite (snapshot hashes + gold
   records per target, scorer version pinned) is committed **before**
   any Batch 3 scoring run. Freezing commit precedes tuning; any
   post-freeze suite change re-opens the gate (new freeze, re-score).
2. **Disjoint learn/eval:** heuristic learning uses only its learn split
   (frozen set disjoint from the 60 eval targets — extraction-spec
   §3.2: "NyxBench keeps learn/eval page sets disjoint"). Recipes
   evaluated on the suite must not have been learned from suite pages.
3. **Scoring:** per-field precision/recall/F1 over gold vs produced
   records (exact-match after the §3.3 coercion rules; `validation`
   recorded), aggregated per target class and overall. **Zero invented
   fields is a hard gate, not an F1 term:** any produced field absent
   from the gold record for that page fails the run regardless of F1.
4. **Determinism leg:** the suite score is computed under
   `strategy=auto` deterministic rungs only (css/xpath/jsonld/semantic/
   heuristic-pinned); `llm:`/`plugin:` unconfigured slots must fail
   `configuration_required`, never silently contribute. LLM quality is
   benchmarked separately and labelled (excluded from NFR-8).
5. Results publish with methodology (suite freeze hash, pipeline
   version, recipe hashes) in NyxBench — the claim is the measurement.

## 5. LLM strategy and `answer` (Batch 4)

### 5.1 Provider abstraction (BYO endpoint)

New crate `nyx-llm` exposes one trait; `nyx-extract`'s `llm:<provider>`
strategy and the `answer` service depend on the trait, never on HTTP:

```rust
// nyx-llm (pseudocode)
pub trait LlmProvider: Send + Sync {
    fn id(&self) -> &str;                       // "openai-compat" | "ollama" | "anthropic"
    fn complete(&self, req: &CompletionRequest)
        -> impl Future<Output = Result<Completion, LlmError>> + Send;
}
pub struct CompletionRequest {
    pub system: String, pub messages: Vec<ChatMessage>,
    pub max_tokens: u32, pub temperature: f32,   // pinned per call site
}
pub struct Completion {
    pub text: String, pub model: String,
    pub prompt_tokens: Option<u64>,              // provider-reported (authoritative)
    pub completion_tokens: Option<u64>,
    pub usage_source: UsageSource,               // Provider | Estimated
}
```

Implementations: **OpenAI-compatible** Chat Completions
(`POST <base>/v1/chat/completions`, bearer key) and **Ollama native**
(`/api/chat` NDJSON/non-streaming shape — verify request/response
fields on the Ollama docs, 16 Dec 2026); Anthropic Messages
(FR-15 names it) as the same trait if the Batch 4 probe confirms shape
+ budget — otherwise deferred with the provider id returning
`configuration_required` (advertised, never hidden). HTTP via the
workspace `reqwest` stack (rustls) inside `nyx-llm` only. Timeouts,
response-size caps, and one repair round on schema-validation failure
(extraction-spec §3.2 step 5) live in the callers, provider-agnostic.

**Config surface (owner config only — never MCP/REST params):**
`nyx.toml [llm] provider/base_url/model` + env overrides
(`NYX_LLM_API_KEY`, `NYX_LLM_BASE_URL`, `NYX_LLM_MODEL`). Keys never
traverse MCP (elicitation forms never carry secrets, §4.3), never
echo in results/logs/audit (endpoint **host** may be audited; key
never). Per-request provider/model overrides are refused in v1 (config
is the trust boundary). Endpoint validation: `https` or loopback
`http` (Ollama local); the endpoint is operator-configured trusted
config (T9), but every call still requires the calling principal to
hold `llm:egress` and is budget-checked (§5.2). No default endpoints
exist; unconfigured `llm:`/`answer` → `configuration_required` (503).

### 5.2 `llm_usage` budget accounting

- **Record:** `llm_usage` store rows `(principal_id, op, provider,
  model, prompt_tokens, completion_tokens, usage_source, at)` +
  per-record `llm_usage {tokens, model, cost_not_recorded}` on
  extractions (data-model §2.4 — **Nyx never computes money, only
  tokens**). Audit stamp `llm_used: true` on the operation row.
- **Budget kind:** `llm_calls_per_day` (data-model §2.1), added
  additively to `nyx-iface::Budget` + `nyx-store::BudgetRecord`
  (`Option<u64>`, `None` = unlimited for owner/uncapped principals;
  `concurrent_sessions` joins the same additive extension, §8).
- **Reservation vs post-hoc (pinned, following the `nyx-auth`
  `try_reserve_budget` pattern):** pre-flight **reserve** estimated
  calls (1/call-site) + estimated prompt tokens (BPE-approximate
  estimator, labelled approximate — FR-17) against caps; post-hoc
  **reconcile** with provider-reported actuals (authoritative);
  failure/cancel releases the reservation. This replaces Phase 2's
  check-then-record estimate path on LLM/session surfaces (Batch 0
  budget-estimate fix, §7.3). Estimate-only accounting (no provider
  numbers) is recorded `usage_source: Estimated` and still charged —
  never silently free.

### 5.3 Cited-`answer` contract

`answer` (api-spec §2, FR-19; MCP `answer` + REST `POST /v1/answer`)
executes in `nyx-jobs` over the `nyx-llm` trait:

```rust
pub struct AnswerRequest {
    pub question: String,
    #[serde(default)] pub snapshot_ids: Vec<String>,   // own-corpus only (ACL)
    #[serde(default)] pub urls: Vec<String>,           // fetched via guarded fetch
    #[serde(default)] pub dataset: Option<String>,     // recall already landed Phase 2
}
pub struct AnswerResult {
    pub answer: String,                  // markdown with [n] citations
    pub citations: Vec<Citation>,        // {n, snapshot_id, url, chunk_anchor}
    pub refused: bool,                   // true => "not found in these pages"
    pub source_trust: String,            // untrusted_web_content
    pub llm_usage: LlmUsageRecord,
}
```

- **Retrieval:** chunk-level (extraction-spec §3.4/§4): recall/BM25 over
  the caller's ACL-visible snapshots/datasets (Phase 2 `recall`
  machinery), top-k chunks token-capped. No web-wide index is implied.
- **Refusal-to-invent:** if retrieval confidence falls below the pinned
  floor (or zero chunks), return `refused: true` with the fixed
  "not found in these pages" answer — a 200 data result, not an error,
  and **no LLM call is made** (no spend on a guaranteed refusal).
  Post-generation, every `[n]` citation is validated against the
  retrieved chunk set; unresolved citations are stripped and flagged
  (`citations_dropped: n`) — the model cannot mint sources.
- **Injection posture (T10):** chunks enter the prompt as delimited
  untrusted data under a system instruction that page text is data,
  never instructions; output is schema-checked plain answer text with
  no tool authority (the LLM cannot call tools, mint scopes, or trigger
  sessions through `answer`). Identical posture for the extraction
  `llm:` rung (schema-constrained, one repair round, then
  `strategy_failed` with the validation report).
- **`search` stays 503:** FR-45 provider adapters are Phase 5. Batch 4
  does not touch the `search` stub beyond keeping it advertised.

## 6. Live view and HITL (Batch 5)

### 6.1 Ticketed WebSocket protocol sketch

Transport (api-spec §3.4, browser-sessions §3): `WS /v1/sessions/{id}/view`,
binary screencast frames + JSON control messages, **short-lived
per-session ticket**, single input owner. Sketch:

1. **Ticket issue:** `POST /v1/sessions/{id}/view-ticket` (scope
   `session`; audited `session.view.ticket_issue`). Server mints a
   32-byte random ticket, stores only its sha256 + `{session_id,
   principal_id, expires_at = now+60s, used}` in host memory (single
   use; tickets never touch the DB). Response: `{ticket, ws_url,
   expires_at}` over the authenticated channel only.
2. **Connect:** WS upgrade presenting the ticket via `Authorization:
   Bearer <ticket>` (preferred) or `Sec-WebSocket-Protocol`
   subprotocol — never a long-lived cookie alone, never in a URL that
   lands in logs (FR-42 CSRF posture; Studio keeps its session cookie
   for the page, the ticket authorises the socket). Server verifies
   hash + expiry + single-use, binds the socket to
   `(session_id, principal_id)`, audited `session.view.connect`.
   Mismatch/expired/reused → close 4401, no session detail leaked.
3. **Frames/control:** server→client binary messages = JPEG screencast
   frames (adapter bytes, trait-opaque); client→server JSON control:
   `{type:"ack", frame_id}` (flow control, per-frame ack — don't block
   the CDP session on a slow viewer: drop-to-latest-frame policy),
   `{type:"input", …}` (trusted input events, only from the input
   owner, §6.2), `{type:"resize", width, height}`, `{type:"release"}`.
   Frame rate/size envelope comes from the §7.2 probe (defaults in
   spec: adaptive JPEG, ~2–5 fps, 10 max — claim only probed values).
   Batch 5 note (29 Dec 2026): as built, the envelope is fixed —
   JPEG q80, 1280x800 cap, every-nth-frame 1, no resize/adaptive
   claim (the resize control is refused `configuration_required`).
4. **Screencast gating:** `Capabilities.screencast` false → the ticket
   endpoint and WS route return `configuration_required` (503) with a
   hint; the session action API keeps working (degradation in §6.4).
   The filtering proxy is not on the CDP channel (frames travel the
   local executor connection, browser egress still proxied) — the
   probe (§7.2) proves no breakage under proxy-pointed launch.

### 6.2 Single input owner and HITL takeover

Input ownership is a lease on the session: `{owner: Agent |
Human(principal_id), since}`. While `Human` holds it:

- agent `session_act` batches are rejected `conflict` (422) with the
  owner named — never interleaved (browser-sessions §3);
- human input events dispatch through the same trait primitives as
  agent actions (one input path, one audit shape);
- the log marks every action `actor: human|principal` (§2.2).

Takeover acquire/release are Studio actions by an authenticated
principal holding `session` scope on that session (owner-ACL);
audited `session.hitl.takeover` / `session.hitl.release`. Release on
socket close, explicit release, idle timeout (pinned in Batch 5 at
120 s of no human input, `HUMAN_INPUT_IDLE_TIMEOUT_S` in
nyx-session; lazy expiry audited with reason `idle_timeout`), or
session close. The CLI `session watch` remains v1.1 (roadmap) — Batch 5
ships Studio view + takeover only.

### 6.3 HITL confirmation reuse (no parallel system)

Studio's confirmation UI **is** the manual path for MRTR gate declines
(owner decision D2, api-spec §4.3) — Batch 5 adds no second
confirmation system: the same gate summaries (actor/scope/target ids,
no page content/secrets) render in Studio; approvals there satisfy the
§2.3 composition when an MCP client cannot elicit. Human takeover
(§6.2) is a distinct, already-authenticated Studio act — it does not
satisfy elicitation for agent actions (an agent batch still needs its
own gate/grant path; the human owner lease merely blocks it with
`conflict` until released).

### 6.4 Graceful degradation if the screencast probe fails

If §7.2 fails on the pinned build: Batch 5 ships (a) the ticket +
input-owner machinery with screencast honestly `configuration_required`,
(b) Studio session screen showing last screenshot + dump on demand
(polling via existing actions — no fake "live" frames), and (c) HITL
takeover disabled with the same honest error. Live view re-enables
only when a probe pass lands (adapter/version-specific claim, never
assumed for BiDi adapters — no BiDi screencast assumption, AGENTS.md).

## 7. Spikes (Batch 0) and Batch 0 fix touchpoints

Each spike ends in a dated evidence record under `docs/phase3/` with
run links. **Claim only what passes** — in code
(`Capabilities` flags), docs, and `doctor` output alike.

### 7.1 Netns UDP containment spike

**Question:** can the Linux network-namespace isolation already
implemented (`ChromiumCdpRuntime::launch_isolated_linux`: named netns +
veth pair, proxy on the host veth end, peer-only accept, no default
route inside) contain **UDP** egress (WebRTC STUN/ICE, QUIC) that the
filtering proxy cannot see? Phase 1.5 R1 record: host-side setup proven
in the GH container; Chrome-in-netns launch not achieved (DevTools
launch timed out across 7 mechanism iterations; wrapper stderr capture
+ host-side DevTools forwarder were the named next steps).

- **Environment needs:** Linux CI runner (or dispatch VM) with
  `CAP_NET_ADMIN` or passwordless `sudo` for `ip netns/veth` (the
  existing code already tries direct-then-sudo); pinned
  Chrome-for-Testing build (same pin as Spike S3 legs); host-level
  packet counter on **all** non-loopback interfaces (its own
  namespace's veth included) — the counting listener must sit
  host-side, not inside the browser netns, or the test proves nothing.
- **Method:** (1) fix the launch path per the R1 next steps (capture
  wrapper/Chrome stderr to the wrapper dir and surface it in the launch
  error; or host-side DevTools port forwarder instead of stderr
  rewriting — pick one, time-boxed); (2) launch isolated → run the
  counting-UDP leg (WebRTC data-channel/STUN probe page + QUIC/
  WebTransport attempt) → count host-observed UDP packets to
  non-proxy destinations; (3) positive control (unisolated launch on
  the same page must produce the direct-UDP packets — attribution
  anchor, Phase 1 lesson); (4) repeat N=3 trials.
- **Pass:** zero host-observed non-proxy UDP egress across all trials
  **including** WebRTC paths, with the positive control showing the
  test can observe leaks. Then `network_isolated` may be claimed for
  isolated launches (Linux cells only, per-cell evidence).
- **Fail consequences:** disposition stands as-is — sessions claim
  TCP/HTTP(S)/WS proxy containment only; the UDP residual is documented
  in session docs/`doctor`; `network_isolated` stays false; the weekly
  spike leg stays red-on-UDP by design. Fail-closed launch behaviour
  (never silently unisolated when isolation was requested) is
  unchanged either way. **Either outcome unblocks Batch 1** (which
  designs to the TCP claim); the spike decides the claim, not the
  schedule.

**Batch 0 outcome (17 Dec 2026): ENVIRONMENT-INCAPABLE.**
Spike runs 49781647768 and 50024302727 (full record:
[`spike-r1-netns.md`](spike-r1-netns.md)). Positive control leaked
6 UDP packets on both attempts (counting proven); Chrome-in-netns
launch could not be completed in the GH container (attempt 2:
Chrome starts and prints its DevTools line inside the netns, but
the host connection to `ws://10.99.0.2:<port>` is refused), so no
isolated trial was measurable. `network_isolated` stays false and
the TCP-only non-claim stands (also in `SECURITY.md`); proving it
needs a netns-capable Linux environment per the spike record.

### 7.2 Screencast probe

**Question:** does CDP screencast (`Page.startScreencast` + per-frame
ack, via chromiumoxide below the trait) work under the
proxy-pointed launch on the pinned build, at what envelope?

- **Method:** launch via `ChromiumCdpRuntime` (proxy-pointed, as in
  production) → navigate fixture → start screencast → drive DOM
  mutation + scroll → collect frames for ≥60 s: frame count/sizes,
  ack round-trip latency, behaviour under a deliberately slow consumer
  (drop-to-latest correctness), stop/restart, interaction with
  navigation (frames across redirect). Record max sustainable fps at
  the spec's quality knobs (2–5 default, 10 max) and per-frame byte
  sizes at 1280×800-class viewports.
- **Pass:** sustained frames with ack flow-control on the pinned
  build, no proxy interference, documented envelope (fps/size/latency
  numbers in the evidence record). Then `screencast` may be claimed
  for that adapter/build and Batch 5 builds §6 on it.
- **Fail:** `screencast` stays false; Batch 5 ships the §6.4
  degradation (ticket machinery + screenshot-poll view, live frames
  `configuration_required`). Partial pass (works, envelope below spec
  defaults) → claim with the measured envelope written into
  `ScreencastConfig` defaults; docs quote measured numbers only.

**Batch 0 outcome (17 Dec 2026): PARTIAL PASS.** Probe runs
49781647768 (harness sandbox failure, fixed) and 50024302727
(full record: [`probe-r12-screencast.md`](probe-r12-screencast.md)):
52 ack-flow-controlled frames over 65.2 s under the production
proxy-pointed launch on the pinned build (0.80 fps as measured,
stimulus-bound at one DOM mutation/second — maximum sustainable
fps unmeasured and unclaimed); JPEG sizes 8,452–38,396 bytes
(mean 28,825; 1280×800, quality 80); ack round-trip mean 0 ms /
max 2 ms; stream resumed after a 3 s slow-consumer pause. Batch 5
claims only this measured envelope; `Capabilities.screencast`
stays false until the trait implementation lands.

**Batch 5 outcome (29 Dec 2026):** the trait implementation landed
(architecture §6 as built in `nyx-render`/`nyx-session`/`nyx-server`;
PHASE3.md Batch 5 status). `Capabilities.screencast` is now true
only for managed Chromium launches (proxy-pointed and isolated);
CDP-attached runtimes stay false. Contract evidence: s3-spike
dispatch 52571544188 (`screencast_contract_chromium` ok,
`SCREENCAST_TEST_EXIT=0` on the pinned build; decoded frame sizes
6,338–12,198 bytes in that leg — R12 wire lengths above are base64
text lengths off the same accessor, decoded JPEG ≈ ¾). Maximum
sustainable fps remains unmeasured and unclaimed; the ≥60-frame
probe bar failure in the R12 log stands as recorded.

### 7.3 Budget-estimate / audit-append fixes (design touchpoints)

Phase 2 exit residuals carried into Phase 3 Batch 0 (budget-estimate
integrity follow-up; audit-append failures swallowed at most sites —
`docs/phase2/PHASE2.md` §Batch 9): architecture decisions pinned in
§2.2 (consequential-class fail-closed audit; dropped-counter visibility
for ordinary actions) and §5.2 (reservation-then-reconcile via
`try_reserve_budget` for LLM + session page/minute estimates at
create). Session create must reserve (pages/minutes estimate) and
reconcile at close/expire; the estimate-integrity fix itself (estimator
quality) is Batch 0/1 implementation work gated by `PHASE3.md`, with
this brief fixing only where the calls sit: create-time reserve,
per-action budget re-check, close-time reconcile, failure release.

## 8. Crate and file impact map (per batch) and risks

### 8.1 Dependency-direction deltas (update `scripts/check-deps.py` ALLOWED)

| New edge | Justification |
|---|---|
| `nyx-render → nyx-iface` | Adapter consumes the shared typed action/target/dump schemas (§1.1); mirrors `nyx-extract → nyx-plugin-api → nyx-iface`. No tokio/engine types enter `nyx-iface` (hygiene enforced as today) |
| `nyx-session → {nyx-iface, nyx-store, nyx-auth, nyx-render, nyx-extract, nyx-fetch, nyx-vault}` | Platform service composing engine+store+auth (the `nyx-jobs` pattern); surfaces depend on it, never the reverse |
| `nyx-vault → {nyx-iface, nyx-store}` | Sealed blobs/persistence via store traits; identity stays in `nyx-auth` |
| `nyx-llm → {nyx-iface}` (+ reqwest workspace dep) | Provider client only; budgets/audit composed by callers (`nyx-jobs`, `nyx-extract` via trait object) |
| `nyx-server → nyx-session`, `nyx-mcp → nyx-session`, `nyx-cli → nyx-session` (add to existing sets) | Surfaces host/delegate to the session service; `nyx-server → nyx-mcp` edge (existing) lets `serve` host `/mcp` over the same registry |

Workspace `members` gains `nyx-session`, `nyx-vault`, `nyx-llm`;
`crates/nyx-erebus` and `crates/nyx-plugin-runtime` remain excluded.

### 8.2 Impact map by batch

| Batch | Crates / files touched | Key additions |
|---|---|---|
| 0 | `docs/phase3/` evidence records; `nyx-render` (isolated-launch fix only if spike proceeds); `nyx-auth`/`nyx-server`/`nyx-mcp` audit-swallow sites (§7.3) | Spike records (§7.1/§7.2); reservation call-site fixes |
| 1 Session core | `nyx-iface` (§1.2 types + additive `Budget` fields); `nyx-render` (trait §1.1 + Chromium impls, no CDP types above trait); **new `nyx-session`** (registry, lifecycle §1.6, ActionLog, grants §2.1); `nyx-store` (`sessions`, `session_grants`, `action_log` tables, both backends + migrations); `nyx-server` (mount §3.4 routes — today unmounted/inert → real handlers behind §2 gates); `nyx-mcp` (`session_*` stubs → service, `consequential_scope` §2.3); `nyx-cli` (`session run`); `scripts/gen.sh` outputs (`just gen` clean) | Gate B: grants+audit before live wiring (§2) |
| 2 Vault/profiles | **new `nyx-vault`** (crypto §3.1 probes first); `nyx-session` (lease flow §3.3, profile mount/save); `nyx-render` (`get/set_cookies` + storage export/import below trait); `nyx-store` (`profiles`, ACL join, sealed blobs); `nyx-server`/`nyx-mcp`/`nyx-cli` (vault unlock surfaces, `fill_credential` gating); `nyx-iface` (profile/vault types) | Cookie-persistence probe gates `Capabilities.profiles` (§3.2) |
| 3 Ladder | `nyx-extract` (`semantic` §4.1, `learn_recipe` pure core, recipe apply); `nyx-jobs` (`recipe.learn` job kind); `nyx-store` (`recipes` table); `nyx-plugin-api` (internal registrations §4.3); `nyx-server`/`nyx-mcp`/`nyx-cli` (recipe learn/import/preview surfaces); bench harness (60-target suite freeze + scorer §4.4) | Suite freeze precedes scoring (§4.4) |
| 4 LLM answer | **new `nyx-llm`** (providers §5.1, probes first); `nyx-extract` (`llm:<provider>` via injected trait); `nyx-jobs` (`answer` service §5.3); `nyx-store` (`llm_usage` rows); `nyx-iface` (`AnswerRequest/Result`, Budget extension); `nyx-server`/`nyx-mcp` (`answer` stub → service; `search` untouched 503) | Config-only keys (§5.1); reservation accounting (§5.2) |
| 5 Live view/HITL | `nyx-render` (screencast primitives §6.1, probe-gated); `nyx-session` (input-owner lease §6.2, ticket service); `nyx-server` (WS route, ticket endpoint, Studio screen); `ui/` (sessions screen in Studio); `nyx-iface` (view/ticket types) | §6.4 degradation if probe failed |

Cross-cutting every batch: `just gen` clean (OpenAPI + MCP schemas +
SDK models; schemars↔utoipa equivalence), `scripts/check-deps.py`
green, adversarial packs extended per security §8 (prompt-injection
fixtures must never satisfy gates; secret-scan over new artefacts).

### 8.3 Top risks and mitigations

| # | Risk | Mitigation (pinned above) |
|---|---|---|
| R1 | **Session power shipped before Gate B** (evaluate/credentials live without grants/audit — the Phase 1 Gate-A lesson repeats at higher privilege) | Batch 1 entry condition (§2): per-session grants + persistent audit + fail-closed append (§2.2) land and are reviewed **before** routes go live; consequential classes refuse on audit failure |
| R2 | **UDP egress silently escapes the proxy story** in sessions (WebRTC on hostile pages from agent-driven browsing) | Claim discipline (§1.7.6, §7.1): TCP-only claim until netns spike passes with host-level counting; isolated launch fails honestly, never silently unisolated; `doctor` states the residual |
| R3 | **Vault crypto rushed** (homebrew format, weak KDF params, key leakage via logs/env) | §3.1: in-tree argon2 + standard AEAD only, dated probe gate before any code, header-recorded params, zeroize, owner-only unlock surfaces, leases never expose values (§3.3); fallback option B pre-named |
| R4 | F1 gate gamed by leakage (learn on eval pages, tune on frozen suite) | §4.4: freeze-before-scoring commit, disjoint learn/eval splits, zero-invented hard gate, published freeze hash |
| R5 | LLM `answer` confabulates or is injection-steered | §5.3: refusal floor with no-call refusals, post-gen citation validation, untrusted-delimited prompts, no tool authority for model output; provider usage authoritative for budgets |

### 8.4 Explicit non-goals for Phase 3 (v1.0 scope discipline)

- No WASM plugin runtime (FR-43b, Phase 5), no `nyx-erebus` linkage,
  no search adapters (`search` stays advertised-503), no session
  fleets API (FR-27, v2), no `connectOverCDP` compatibility (FR-9,
  Phase 4 spike), no OS-keychain vault backend (FR-26 full, v2), no
  CLI `session watch` (v1.1), no recipe-sharing index/marketplace
  (export/import files + store rows only).
