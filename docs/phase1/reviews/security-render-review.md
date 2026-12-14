# Security review — Batch 2 render-path Fetch interception (Spike S3)

- **HEAD reviewed:** `a75eccadd4b36335dfd6277e2c6d6d982694a57f`
- **Commits in scope:** `0e25704` (Fetch interception), `fc9d7f8` (builder fixes),
  `bd76fc2` (`NYX_CHROMIUM_NO_SANDBOX` spike opt-in), `e3d738b`/`1b2661e`
  (counting-server test + inventory evidence). `97138bf` (Batch-1 M1 gate) is
  superseded by `0e25704`, as briefed.
- **Date:** 14 December 2026. Read-only review: no code edits, no cargo, no browser run.
- **Files:** `crates/nyx-render/src/lib.rs`, `crates/nyx-fetch/src/lib.rs`
  (classifier `check_resolved_ips` / `PrivateHostGrant` reused by render),
  `docs/phase1/spike-s3-inventory.md`, `.github/workflows/s3-spike.yml`,
  previous report `docs/phase1/reviews/security-fetch-review.md` (finding F-07/M1),
  `docs/planning/05-engineering/security-and-compliance.md` (*sec*).
- **External check:** CDP Fetch/Target/Network semantics verified 14 Dec 2026 via
  Context7 (`/websites/chromedevtools_github_io_devtools-protocol`): Fetch pauses
  are per enabled session, redirect requests pause likewise, child targets
  (workers/service workers) are a separate Target auto-attach concern, WebSocket
  lifecycle is a Network-domain event stream, and `Fetch.continueRequest` can
  override URL/headers/method/postData — it has no destination-IP pinning parameter.

## Verdict

**NO-GO for `navigate=true` as a security-bearing capability; GO for retaining
Batch 2 as Phase-1 implementation-in-progress behind the `nyx-render` library
boundary.**

Batch 2 is a large, real improvement over the skeleton my F-07/M1 reviewed:
sandbox-on-by-default launch, http/https navigation pre-check, a fresh page per
navigation, `Fetch.enable` before `goto`, fail-closed continue/fail per paused
request, exact-host grants reusing the hardened fetch classifier, and an honest
counting-server spike test. None of that is in dispute.

But three gaps mean the current claim — “every request the browser makes …
is paused, policy-checked … and only then continued or failed … There is no
navigation path that bypasses interception”
(`crates/nyx-render/src/lib.rs:179-186`) — is **not yet true**:

1. **No pinning equivalence.** Policy is decided on *Nyx’s* system-resolver
   answer; Chromium then resolves *again, freely*, after
   `Fetch.continueRequest`. DNS rebinding and DoH bypass reopen the hole the
   fetch path closed with pinned-IP + peer verification (R-01).
2. **Target coverage is page-session only.** Workers, service workers,
   WebSockets, popups/new targets, prerender and OOPIFs are not shown to be
   gated; the inventory itself lists them unprobed (R-02).
3. **Listener lifecycle is unmonitored.** No readiness barrier before `goto`,
   silent listener death, a static capability flag, and unclosed old pages
   (R-03/R-04).

Containment today keeps this at “must fix before wiring” rather than “live
vulnerability”: nothing outside `nyx-render` calls `navigate`/`page_content`/
`capabilities()` (grep: no callers), and the CLI still reports the honest
HTTP-slice `render_reason` (`crates/nyx-cli/src/lib.rs:6-9,113-117`). The
moment `render=auto|always` is wired to this adapter for agent-supplied URLs,
R-01/R-02 become exploitable SSRF. **Specific items M-A–M-D below must land
before any such wiring or external `navigate=true` claim.** If the flag is to
remain visible at the Phase-1 implementation milestone, narrow the claim first
(R-02, wording) — honestly labelled “page-target Fetch interception only”.

Severity: Critical/High/Medium/Low, impact × exploitability. “Unproven” below
means: no code path and no test evidence in-tree; treated as uncovered until a
counting-server test proves otherwise — the correct posture for a security gate.

---

## 1. Coverage — what the listener actually gates

### R-01 — Check-then-continue is not pinning: rebinding TOCTOU + DoH — **High, must-fix before wiring (Gate A)**

`resolve_for_policy` resolves via the *system* resolver under a 5s budget
(`lib.rs:149-175`). On `Allow`, the listener calls `Fetch.continueRequest`
(`lib.rs:328-334`), after which **Chromium performs its own resolution** with
its own cache and resolver. `continueRequest` has no IP parameter (Context7/CDP
docs above), and the code sets nothing to align the two resolvers:
`BrowserConfig` carries only sandbox/executable (`lib.rs:261-267`) — no
`--host-resolver-rules`, no `--disable-features=DnsOverHttps…`, no proxy.

Attack: attacker hostname with TTL 0 alternating answers. Nyx’s lookup returns
public-only → `Allow` (`policy_decision`, `lib.rs:122-144`, via
`nyx-fetch::check_resolved_ips`, `nyx-fetch/src/lib.rs:348-372`). Chromium’s
second lookup returns `127.0.0.1`/`169.254.169.254` → it connects there. The
classifier is shared; the *enforcement* is not the fetch path’s
resolve-once/pin/peer-verify (`nyx-fetch/src/lib.rs:704-719,936`). The
inventory’s “the shared SSRF classifier … applies identically on the render
path” (inventory L132-135) conflates classifier with enforcement. *sec* L46
requires “Chromium never resolves freely” and “disabling DoH bypass” — neither
is implemented. This also fails *sec* L45’s “no re-resolve TOCTOU” by analogy,
and §8’s named rebinding test class remains unwritten for render.

Fix directions (pick one, prove with a rebinding counting-server test):
(a) the normative filtering proxy — Chromium forced through
`--proxy-server` to a local Nyx proxy that resolves once, applies
`check_resolved_ips`, pins for CONNECT/HTTP, and accounts bytes (this was the
rejected fallback, inventory L89-90 — revisit); (b) `--host-resolver-rules`
pinning per host, workable only with a plan for dynamic subresource hosts;
(c) fulfill-from-`nyx-fetch` for subresources (heavy). “Document the limitation”
is not sufficient for a `navigate=true` security claim against hostile pages.

### R-02 — Interception is enabled on one Page session only; whole request classes unproven/unhandled — **High (unproven coverage), must-fix before wiring (Gate A)**

`Fetch.enable` is executed on the single owned page (`lib.rs:393-397`) and the
only listener registered anywhere is that page’s `EventRequestPaused`
(`lib.rs:318`). CDP Fetch is a per-target-session domain; reaching child
targets requires Target auto-attach (`setAutoAttach`/`autoAttachRelated` for
“child frames, child workers and new versions of service worker” — Context7/CDP
docs). No Target/Network imports or auto-attach code exist in the crate
(imports `lib.rs:97-102`; grep finds no `setAutoAttach`, no Network listener).

| Request class | Status | Evidence |
|---|---|---|
| Main document + http(s) subresources (img/script) on the owned page | **Proven** (one spike run) | Fixture `lib.rs:567-573`, counting server `:554-562`, assert `:621-626`; inventory L125-130 |
| HTTP redirects during load | By design (each hop pauses as a new request — CDP docs), **not exercised** | Inventory L136-137 admits “covered by design, not yet exercised”; subject to R-01 per hop |
| Dedicated/shared worker *egress* (fetch/XHR/WS inside worker) | **Unproven, likely uncovered** | Worker is a separate target; only the worker *script* fetch (a page subresource) would pause. Code comment claims workers gated (`lib.rs:181-183`; inventory L96) — overclaim |
| Service-worker fetch handlers / SW network | **Unproven, likely uncovered** | SW runs in `service_worker` target; page-session Fetch does not transfer. Inventory L34 lists workers in the SSRF adversarial pack (unwritten) |
| WebSocket handshakes (`ws://`/`wss://` to private hosts) | **Unproven, likely uncovered** | WS lifecycle is Network-domain (`webSocketWillSendHandshakeRequest` — an event, not a pausable Fetch request; Context7). `policy_decision` denies `ws:` schemes in unit tests (`lib.rs:487`) — but only if Fetch ever pauses it, which no test shows. No Network listener to even observe it |
| `window.open`, `target=_blank`, form-target popups | **Unproven, likely uncovered** | Browser creates a new target; no auto-attach, no `Fetch.enable` on it, no listener. `self.page` still points at the first page (`lib.rs:406`) |
| Prerender / speculation rules (`rel=prerender`, speculationrules) | **Unproven** | Prerender creates its own target pre-activation; same gap as popups |
| OOPIF / cross-origin iframe subresources | **Unproven** | Child-frame targets need auto-attach; inventory L34 flags multi-frame “record limits” (unprobed) |
| `data:` / `blob:` | **Ambiguous** | `policy_decision` denies them if paused (`lib.rs:130-134`), which is *stricter* than *sec* L46 (“subresource-only”); if Fetch does not pause non-network schemes they proceed locally (no egress, but the claim “every request … paused” fails, and data-URL images may break). Blob-*created workers* fold into the worker row |
| Preconnect / dns-prefetch / preload | **Unproven** | Preconnect may pool a TCP/TLS socket to a private host before any HTTP request exists to pause; preload-scanner requests are page subresources (likely paused) |

Two related robustness notes (**Low**): the listener ignores
`resourceType`/stage fields and always continues/fails by the request URL
(`lib.rs:322-345`) — correct only because the pattern restricts to the default
Request stage; and `handleAuthRequests` is unset on `EnableParams`
(`lib.rs:394`), so auth behaviour (stored-credential use, dialogs) is unprobed.

Fix directions: auto-attach all child targets (`Target.setAutoAttach` with
`waitForDebuggerOnStart`, enable Fetch + listener per session, fail-closed if
any target cannot be armed) **or** move enforcement to a proxy (solves R-01 and
this together, including WS `CONNECT`/upgrade handling) **or** explicitly
disable the escapable features (workers, WS, popups, prerender) via browser
flags/CSP-equivalent and prove disablement — hostile pages ignore CSP you
don’t control, so flags must be browser-level. Until one lands, correct the
overclaims at `lib.rs:179-186` and inventory L92-102/L132-139 (the latter’s
“does not prove” list is admirably honest; the former contradicts it).

### R-03 — Listener readiness race: spawn-then-goto with no barrier — **Medium, must-fix before wiring (Gate A)**

Sequence in `navigate`: `new_page("about:blank")` → `Fetch.enable` awaited →
old task aborted → `spawn_interception(...)` → `goto` (`lib.rs:389-405`).
`tokio::spawn` returns immediately; registration happens inside the task at
`page.event_listener::<EventRequestPaused>().await` (`lib.rs:317-321`). Nothing
guarantees the listener is registered before `goto` issues requests, despite
the comment “listener task running — only then navigate” (`lib.rs:386-388`).

Impact assessment (be precise): because `Fetch.enable` has already been
acknowledged, raced requests should *pause and wait* rather than egress
unfiltered — the failure mode is a dropped event and a hung load, not an
instant bypass. That makes this Medium (availability/correctness/honesty), not
High. But “should” rests on chromiumoxide buffering semantics that are neither
asserted nor tested. Fix: register the listener *before* `Fetch.enable`
(one-shot ready channel from the task), and fail the navigation if arming
fails. The current error path — `event_listener` error → silent task return
(`lib.rs:318-321`) — must become a navigate error.

### R-04 — Silent listener death, static capability, page leaks — **Medium, must-fix before wiring (Gate A)**

- Death is silent: registration error returns (`lib.rs:318-321`), stream end
  ends the loop (`:322`), Continue/Fail execute errors are discarded
  (`let _ = …`, `:333,342`), builder errors skip the response entirely
  (`:329-344` — request stays paused), and the deny reason is discarded
  (`_reason`, `:336`) — no log, metric, or audit anywhere (grep: no
  tracing/log calls in the crate).
- `capabilities()` returns the stored struct verbatim (`lib.rs:355-357`), set
  once at launch (`:281-284`). `intercept_task`’s `JoinHandle` is stored
  (`:195`) but never polled for completion/health; no alive-check runs before
  `goto`, in `page_content` (`:291-299`), or when reporting capabilities.
  Per the trait’s own contract (“probed at session start”, `lib.rs:72-74`) the
  flag is session-start data — acceptable only if death is surfaced by failing
  subsequent operations, which it is not.
- Failure-mode nuance: if the task dies while Fetch remains enabled in the
  browser, later requests pause forever (fail-closed for egress,
  fail-*open* for honesty/availability). A panic in policy code would take the
  same path; current policy code has no obvious panic paths (parsing is
  `Result`-based, `lib.rs:127-144,149-175`) — credit — but `page.execute`
  panics inside chromiumoxide would be equally invisible.
- Page lifecycle: every `navigate` creates a new page (`lib.rs:389-392`) and
  never closes the previous one; the old task is aborted (`:398-400`) while
  the old *page* still exists in the browser with Fetch enabled and nobody
  answering its pauses. On `goto` failure, `self.page` keeps pointing at that
  now-unattended previous page (`:403-406`). Hostile pages accumulate:
  timers, paused sockets, retained DOM. Fix: monitor the task (watch channel;
  `capabilities()`/pre-`goto` health check; fail navigation on death), close
  the superseded page explicitly, and only then disarm/abort its listener.

### R-05 — Sequential listener, no navigation deadline — **Medium, hardening→must before session wiring**

One task awaits a full DNS policy decision per request in order
(`lib.rs:322-326`), each with its own 5s resolver budget (`:163-168`). A hostile
page opening many slow-resolving subresources head-of-line-blocks the main
navigation; there is no Nyx deadline on `goto` (`:403-405`) and no bound on
queued paused requests. Chromium’s own load timeouts may eventually error the
navigation, but that is incidental, not a policy. Fix with the session wiring:
bounded concurrent policy tasks (or an overall navigation deadline that fails
*all* paused requests and closes the page), plus request/byte accounting
(R-07).

---

## 2. Grant semantics

### R-06 — Exact-host matching is sound; scope is runtime-global and port/scheme-blind — **Medium**

What is right, and should be kept:

- No cross-host/referrer inheritance: `policy_decision` classifies each URL by
  its own host + addresses only (unit-tested: grant for `example.com` does not
  cover a metadata redirect target, `lib.rs:498-509`); wildcards are *not*
  expanded — `allows_host` is string equality after normalisation
  (`nyx-fetch/src/lib.rs:70-76,97-101`).
- Case: URL hosts arrive lower-cased/punycoded from the `url` crate; grants are
  lower-cased in `normalise_host`. A grant written in Unicode
  (`münchen.de`) will *not* match the punycoded host (`xn--…`) — fail-closed
  (availability wart, not a bypass). **Low**: document “grants must be
  ASCII/punycode” or IDNA-normalise grant hosts.
- Trailing dot: one trailing dot is stripped on both sides
  (`nyx-fetch/src/lib.rs:100`), so `example.com.` ≡ `example.com` as intended.
- IPv6 brackets stripped (`lib.rs:139`); zone IDs rejected before resolution
  (`lib.rs:152-154`) — the M4 partial fix carried over correctly.
- Blank-reason grants authorise nothing (`nyx-fetch/src/lib.rs:71`), matching
  *sec* §10’s reason requirement at the type level.

What is wrong:

- **Runtime-global scope.** Grants are accepted at *launch*, stored on the
  runtime (`lib.rs:194,285`), and cloned into every navigation’s listener
  (`lib.rs:401-402`). A grant minted for one job/navigation therefore also
  authorises a later navigation’s subresources to the same private host —
  including from an attacker page loaded afterwards. *sec* L126 grants are
  per-job. Fix: per-navigation (or per-session with explicit lifetime)
  grant objects supplied by the surface, not launch-global `Vec`s — or
  document the runtime as single-job-scoped and enforce it.
- **Port/scheme-blind.** `PrivateHostGrant` is hosts+reason only
  (`nyx-fetch/src/lib.rs:59-65`): a grant for `127.0.0.1` (as in the spike
  test, `lib.rs:598-602`) authorises *every* loopback port/service, and any
  http/https port on a granted name. The spec text says “exact hosts”
  (*sec* L126), so this matches the letter — but for loopback/IP grants the
  blast radius is the whole machine. Recommend origin-scoped grants
  (scheme/host/port optional fields) at least for IP-literal hosts. **Medium**
  if grants ever reach agent principals; **Low** while operator-only.
- **No audit in this crate.** Construction is by public fields; `launch_with_policy`
  (`lib.rs:229-234`) records nothing. *sec* L14/L126 require audit-stamped
  pre-execution — the obligation sits at the (not-yet-wired) surface, but no
  hook exists here. Add an audit callback/event or return the effective grant
  set for the surface to stamp. **Medium** before server/MCP wiring.

---

## 3. Sandbox and the env opt-in

### R-07 — Default is sandbox-on (M1 partially closed); opt-in has no audit trail — **Medium-Low**

Credit: `launch()`/`launch_with_policy()` pass `no_sandbox=false`
(`lib.rs:222-234`); only the explicitly named `launch_no_sandbox*` variants set
`--no-sandbox` (`lib.rs:242-264`), documented as a container-only risk
acceptance (`lib.rs:236-241`). Unconditional `--no-sandbox` from F-07 is gone.

On `NYX_CHROMIUM_NO_SANDBOX=1` specifically:

- **Scope of the env read:** only the *test* reads it (`lib.rs:597`); the
  library exposes explicit functions instead. No production code path in-tree
  consults the environment (grep), and `nyx serve` has no render wiring to
  inherit an env-driven downgrade today.
- **Who can set it:** whoever controls the process environment — the operator,
  their container/orchestrator spec, or a wrapper that launches `nyx serve`.
  Remote principals cannot. That is an acceptable trust boundary *in
  principle* (same as a config file), provided it is **visible**: currently
  `launch_inner` logs nothing (no tracing/log calls in the crate at all) and
  `nyx doctor` does not report sandbox state, so a downgrade is silent in
  exactly the deployments (containers) where it will be common. The spike
  workflow’s use (`s3-spike.yml:44-50`) is acceptable: ephemeral runner,
  `contents: read` (`:13-14`), no secrets, loopback fixtures only.
- **Fix before server wiring:** keep env out of production paths (tests/CI
  only, as now); gate the no-sandbox variants behind an operator config grant
  with a startup warning + audit event (`render.sandbox_disabled`, actor +
  reason), surfaced by `nyx doctor`. A future surface that copies the test’s
  `env::var` pattern verbatim would reintroduce silent downgrade — forbid by
  convention now.

### R-08 — Spike workflow integrity/evidence gaps — **Medium-Low**

- The pinned Chrome zip is downloaded and executed with its SHA-256 merely
  *printed* (`s3-spike.yml:34-39`); the hash observed in inventory L110-113 is
  not asserted. Pin the expected digest and `sha256sum -c` it. Blast radius in
  CI is small (read-only token), but this is the supply-chain pattern *sec* §2
  exists to govern; Phase-4 manifest signing is noted, checksums are due now.
- The cell always sets the no-sandbox env (`s3-spike.yml:49`), so the
  sandbox-*on* launch path has no CI evidence at all; the green run proves
  only the downgraded configuration.
- The workflow is deliberately not a PR gate (`s3-spike.yml:3-6`). Acceptable
  for a spike; if `navigate` capability ships, render regressions must gate
  merges — schedule a PR-level (or required-check) render contract job before
  wiring.

---

## 4. Spike evidence — what run 49262816387 actually proves

### R-09 — Counting-server assertion is sound for img/script; timing and positive-control gaps — **Medium-Low**

Design (`lib.rs:520-582,588-639`): denied target on ungranted `127.0.0.2`
counting accepted TCP connections (`:554-558`); granted page on `127.0.0.1`
embedding `<img>` + parser-blocking `<script>` to the denied host
(`:567-573`); after navigation, marker present in DOM (`:617-620`), fixed
500ms sleep (`:621`), then `evil_hits == 0` (`:622-626`). The move away from
the flawed first design (blocked markup still serialises) is correctly
reasoned at `lib.rs:520-527` and inventory L120-124.

Why zero hits is good evidence here: a parser-blocking script must be
*attempted* before `load` completes, `page.goto` was awaited (`:615`), the
counting server increments on `accept()` before responding, and the URLs are
well-formed (port from the bound listener, `:552,563`). The obvious rival
explanations mostly collapse: malformed URL (well-formed), browser refusing
the resource class outright (img/script are ordinary), Private Network Access
(loopback→loopback is same address-space; and in any case a PNA block would
also be “no connection” — though it would then prove nothing about *Nyx’s*
policy; see below).

Residual weakness, in order:

1. **No positive control.** Nothing shows the counting server *would* register
   a hit if the policy allowed it (e.g. a second launch granting `127.0.0.2`,
   or temporarily disabling interception). A broken fixture silently passes
   the same assertion. Add one — cheap, and it converts “zero” from absence
   of evidence into measured evidence.
2. **Fixed-sleep synchronisation.** 500ms is a heuristic; on a loaded runner a
   delayed subresource attempt could land after the assert. Deterministic
   alternative: wait for the denied requests’ `loadingFailed` events (Network
   domain in the test) or `load` + network-idle, then assert zero.
3. **Attribution.** The test does not distinguish Nyx’s `FailRequest` from any
   Chromium-internal refusal (PNA, mixed-content — unlikely for http
   loopback→loopback, but unexcluded by construction). A positive control
   with the grant added (same browser behaviour, policy flipped) is exactly
   the discriminating experiment.
4. **Direct-navigation half proves the pre-check, not interception.**
   `navigate(&evil_base)` is refused at `lib.rs:377-385` before any page is
   created (`:629-638`); valuable, but say so — it is not evidence about the
   listener.

What remains unprobed is, to the authors’ credit, stated plainly at inventory
L132-139 (workers, WebSockets, redirects-during-load, screencast, input,
profiles, PDF, downloads) and the exit criteria at L143-159 are still
unchecked — including L145-146, “no capability flag true without a passing
contract test”, which the current `navigate=true` arguably violates for
worker/WS/popup semantics. `navigate` is appropriately narrow in breadth
(only flag set; screenshot/input asserted false at `lib.rs:608-610`), but
broad in meaning: the trait promises “Navigate the … page/context to `url`”
(`lib.rs:82-87`), i.e. loading arbitrary web pages. Until R-01/R-02 close,
that promise outruns the evidence.

---

## 5. Spec conformance (*sec* L46 render path, L14/T1)

| Requirement (*sec* L46 unless noted) | Implementation | Verdict |
|---|---|---|
| “all traffic traverses the Nyx filtering proxy (or CDP Fetch interception, fail-closed)” | Fetch interception, fail-closed per paused page-target request (deny/DNS/policy → `FailRequest`, `lib.rs:322-345`); silent-death and readiness gaps (R-03/R-04) | **Partial** |
| “applying the same policy to documents, subresources, workers, WebSockets and redirects” | Documents/subresources proven; redirects by-design; workers/WS unproven (R-02). Classifier shared (`nyx-fetch:348-372`), enforcement not equivalent (R-01) | **Not yet met** |
| “Chromium never resolves freely” / pinned validated IP (L45 by analogy) | Chromium resolves freely after continue; separate Nyx lookup (R-01) | **Not met** |
| “disabling DoH bypass” | No browser args/config (R-01) | **Not met** |
| “allowing http/https navigation schemes only (`data:`/`blob:` subresource-only)” | Navigation pre-check (`lib.rs:304-307,369-372`) ✓; subresource data/blob ambiguous — denied-if-paused, contra “subresource-only” allowance (R-02) | **Partial** |
| “accounting requests/bytes to budgets” | No counters; deny reasons discarded (`lib.rs:336`); `Capabilities.intercept` stays false despite internal Fetch use (`lib.rs:281-284`) — honest for HAR, confusing as a capability statement | **Not met** |
| Robots honoured (L49) for rendered scrapes | `navigate` never consults robots (contrast fetch loop) | **Not met (wiring-time)** |
| Per-session isolation / cookie context (L51-52) | All pages share the one default browser context (`lib.rs:261-267,389-392`); cookies/localStorage/cache bleed across navigations and principals within a runtime | **Not met** |
| Grants: `net:private` + reason, audit-stamped (L14, L126) | Reason enforced in classifier; no audit hook, runtime-global, port-blind (R-06) | **Partial** |

---

## 6. Prioritised fix list

### Gate A — before `navigate=true` is wired to any CLI/server/MCP surface or claimed externally

- **M-A (R-01)** Close the DNS TOCTOU: filtering proxy with resolve-once/pin
  (preferred; also solves R-02), or a proven host-resolver-rules design.
  Disable DoH (`--disable-features=…DnsOverHttps…` or equivalent) in all
  variants. Add a rebinding counting-server test (alternating public/private
  answers; second resolution must never connect private).
- **M-B (R-02)** Prove or enforce full target coverage: auto-attach
  (workers, SW, OOPIF, popups, prerender) with per-session Fetch arming
  fail-closed, or browser-level disablement of escapable features — each with
  a counting-server contract test (worker fetch, WS handshake, `window.open`,
  iframe, redirect-to-private). Until then, downgrade code/inventory claims
  (`lib.rs:179-186`, inventory L92-102) to page-target scope.
- **M-C (R-03/R-04)** Listener lifecycle: register before `Fetch.enable` with
  a readiness barrier; monitor task health (capabilities and `navigate` must
  reflect death); close superseded pages instead of leaking them; surface
  arming failures as navigation errors, never silent task exit.
- **M-D (R-09)** Strengthen the spike test: positive control (grant the denied
  host → hits > 0), deterministic completion (no 500ms sleep), redirect and
  worker/WS cases from M-B; assert the pinned Chrome SHA-256 in the workflow
  (R-08).

### Gate B — before Phase 1 exit (render wired into sessions/scrape)

- **M-E (R-06)** Per-navigation/session-scoped grants with surface audit stamps;
  consider origin-scoped (scheme/host/port) grants for IP-literal hosts;
  document punycode requirement for grant hosts.
- **M-F (R-07)** No-sandbox only via operator config grant + startup warning +
  audit event + `nyx doctor` reporting; env var confined to tests/CI. Add a
  sandbox-on CI cell.
- **M-G (R-05/R-07-table)** Navigation deadline + bounded policy concurrency;
  request/byte accounting into budgets; deny-reason logging.
- **M-H (§5 table)** Robots pre-check for rendered navigations; per-principal
  browser contexts (no shared cookie/cache bleed); decide `intercept`
  capability semantics vs internal Fetch use.
- **M-I (R-08)** Promote the s3 cell to a required gate for render-touching PRs
  once wired; complete inventory exit criteria (inventory L143-159) honestly —
  every still-unprobed row keeps its flag `false`.

---

*Bottom line:* Batch 2 correctly implements the *shape* of the M1 remedy and
proves it for page-target documents/subresources. What remains is the
*equivalence* proof — pinning, resolver control, and every-target coverage —
without which `navigate=true` on a hostile page is a claim the evidence does
not yet carry. Land Gate A, and this reviewer will sign the capability.
