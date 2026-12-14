# Gate A re-review — render-path filtering proxy (M-A…M-D)

- **HEAD reviewed:** `ee860981d21356b88b5e718cd48d90786e2b49fe`
- **Commits in scope:** `8f77df5` (proxy replaces Fetch interception),
  `0eff395`/`da95e77` (fixture), `eb22253` (unique profile dirs),
  `5801b5d`/`951a759`/`b6a93e7`/`7938393`/`9cd9a76` (flag delivery, LAN bind,
  cmdline evidence, docs).
- **Date:** 14 December 2026. Read-only: no code edits, no cargo.
  Run log `49281713186` inspected via `gh run view --log` for this review
  (cmdline + SHA-256 evidence below).
- **Files:** `crates/nyx-render/src/lib.rs` (proxy + adapter + tests),
  `crates/nyx-fetch/src/lib.rs` (shared classifier),
  `docs/phase1/spike-s3-inventory.md`, `.github/workflows/s3-spike.yml`,
  previous review `docs/phase1/reviews/security-render-review.md` (R-01…R-09, Gate A M-A…M-D).
- **Normative:** `security-and-compliance.md` §3 render path (L46), T1 (L14), §10 grants (L126).

## Verdict per Gate A item

| Item | Verdict | One-line basis |
|---|---|---|
| **M-A** DNS TOCTOU / pinning / DoH | **Partially closed** — mechanism closed, evidence incomplete | Proxy resolves once, classifies the *same* IP slice it pins, no fallback (`lib.rs:347-413`); DoH switches verified on the Chrome cmdline. No explicit rebinding test; LAN bind (G-01) is a new exposure, not a TOCTOU. |
| **M-B** Target coverage | **Partially closed** | Browser-level `--proxy-server` covers TCP/HTTP classes across targets *by construction*; dedicated-worker fetch + WS handshake now proven. SW/shared-worker, popups, prerender, OOPIF, downloads, preconnect, redirect-in-load unproven; WebRTC/UDP-class paths uncovered (G-05). |
| **M-C** Lifecycle | **Partially closed** (mostly) | Proxy bound synchronously before launch (`:627-630,486-492`); dynamic capability + navigate recheck (`:553-557,713-746`); pages closed on supersede (`:750-765`). Residuals: untracked connection tasks, config-error leak, accept-loop spin (G-06). |
| **M-D** Spike strengthening | **Partially closed** | Positive control, deterministic settle, worker/WS probes, asserted SHA-256 all present. Missing: redirect-to-private case, asserted audit trail on the pass path, and the proxy-death segment mislabels its refusal path (G-08). |

**Overall Gate A: not fully closed.** The architectural move is correct and is
the right foundation — the previous review’s option (a). Two residuals are
small and should land before the capability is treated as settled even behind
the library boundary: **bind the proxy to loopback only** (G-01, High on any
LAN/multi-user host) and **disable/test non-proxied UDP** (G-05).

**`navigate=true` behind the library boundary: conditionally acceptable** —
i.e. acceptable as Phase-1 implementation-in-progress with *no* production
callers (verified: no callers of `launch*`/`navigate`/`page_content` outside
`nyx-render` itself), **provided G-01 is fixed first** (it is a few lines plus
a spike rerun) and the claim language stays scoped to TCP/HTTP(S) proxy
coverage. It is **not** acceptable to wire into CLI `scrape --render`, server,
or MCP sessions until the Gate-B wiring conditions in §7 are met.

---

## 1. R-01 pinning — proxy resolve-once, pin, no fallback

### What is now correct

- **Resolve-once, decide-and-pin on the same slice.** `handle_proxy_conn`
  resolves once (`resolve_proxy_host`, `lib.rs:187-207`), passes those IPs to
  `proxy_policy_decision` (`:349`), and on `Allow` connects via
  `connect_pinned(&ips, port)` (`:352,394-413`) — the identical slice. There is
  no second resolution anywhere in the connection path, and no fallback:
  `connect_pinned` tries each *validated* IP in order (5s timeout each) and, on
  total failure, returns an error that becomes an audited `Deny` + 403
  (`:376-391`). Upstream errors never leak to a direct connection. This closes
  the R-01 check-then-continue TOCTOU by construction for proxied requests.
- **No DNS cache in the proxy.** Every connection resolves freshly
  (`:195-202`); there is no TTL cache to go stale. Cross-connection answer
  changes (rebinding) are harmless: each connection pins to the exact set it
  was classified on. Mixed answers follow the Batch-1 classifier semantics via
  the shared `nyx-fetch::check_resolved_ips`
  (`nyx-fetch/src/lib.rs:348-372`): always-denied anywhere → reject; private
  anywhere → reject unless granted for this host (then the whole validated set,
  private members included, is connectable — intended grant semantics).
- **CONNECT path.** `CONNECT host:port` → scheme `https`, exact-port grant
  check, pinned TCP connect, `200 Connection Established`, then
  `copy_bidirectional` (`:278-286,360-361,443`). TLS SNI/certificate
  verification remains end-to-end between Chromium and origin through the
  tunnel, against the original hostname, to a *validated* IP — strictly
  stronger than the old Fetch design. Plain-`ws://` upgrades traverse as
  absolute-URI GETs (below); `wss://` traverses as CONNECT.
- **Absolute-URI path.** `http://…` targets are parsed with the `url` crate
  (real host extraction, default-port handling, `:287-310`), rewritten to
  origin-form, headers forwarded, leftover body bytes preserved
  (`:363-373,439-441`). Hermetically tested: denied CONNECT → 403 + zero hits
  + audit deny (`lib.rs:923-957`); granted CONNECT echo + absolute GET with
  positive hit counts (`:959-1022`).
- **Redirects / upgrades inside Chromium.** The proxy contains no redirect
  logic — correctly. Each redirect hop and each http→https upgrade is a *new*
  proxied connection (absolute-URI or CONNECT) and is freshly resolved,
  classified (exact scheme+host+port grant), audited, and pinned. Downgrades
  likewise re-enter as `http`. Chromium connection reuse to the proxy for the
  *same* host:port reuses a tunnel whose IP was pinned at CONNECT time —
acceptable. (Residual theory, **Low**: HTTP/2 connection coalescing could in
principle multiplex a second hostname over an existing tunnel if a server
advertises it via ORIGIN/Alt-Svc and the cert covers both; the browser cannot
learn the second name shares the IP through a CONNECT proxy without server
advertisement. Unprobed; note for the adversarial pack, not a blocker.)
- **DoH / resolver switches — present and correctly delivered.** Bare switch
  bodies at `lib.rs:653-657`
  (`proxy-server=…`, `proxy-bypass-list=<-loopback>`,
  `disable-features=DnsOverHttps,AsyncDns,BuiltInDnsClient`,
  `disable-dns-over-https`) become single-dash-correct `--switch` forms after
  the `7938393` fix. I verified in run `49281713186`’s log: the dumped
  main-process cmdline contains `--proxy-server=http://10.1.0.97:44483`,
  `--proxy-bypass-list=<-loopback>`, `--disable-features=DnsOverHttps,…`,
  `--disable-dns-over-https` (chromiumoxide also adds
  `--disable-background-networking` etc. by default). Caveat, stated fairly:
  whether every named feature exists in Chrome 159 is unproven (unknown
  switches are inert), and no DoH *traffic capture* proves disablement. But
  with `--proxy-server` in force, Chromium delegates target resolution to the
  proxy for proxied requests regardless of DoH state; DoH matters only for
  non-proxied paths (G-05). The security claim therefore does not depend on
  the DoH switches being effective — good layering, accidentally or not.

### Residuals (small)

- **No rebinding-specific test.** M-A asked for an alternating-answer
  counting test. The mechanism (same-slice pin) plus hermetic proxy tests
  (`:923-1022`) make a second resolution structurally absent, but a
  *demonstrated* rebind (fake resolver returning public→private) is still
  unwritten — `resolve_proxy_host` is not injectable, which is why. **Low–
  Medium evidence gap**; either inject the resolver for tests or accept the
  structural argument explicitly in the inventory.
- **Empty-host edge (Low).** Origin-form requests with no `Host:` header fall
  through with host `""` (`lib.rs:325-330`); `lookup_host(("",0))` behaviour
  is platform-defined (commonly loopback — denied ungranted, so fail-closed
  in practice). Reject empty hosts explicitly before resolution.
- **Sequential 5s-per-IP connect** (`:397-409`) with no overall bound: a long
  validated answer set of dead IPs delays the deny. Gate-B resource item (M-G).

## 2. G-01 — Proxy binds a LAN address, unauthenticated — **High (Gate-A residual, fix before wiring)**

`local_proxy_host()` probes a default-route IPv4 via UDP-connect to
`8.8.8.8:80` and binds the listener there (`lib.rs:450-474,481-492`),
falling back to `127.0.0.1` only when no route exists. The accept loop spawns
a handler for *any* peer (`:494-506`) — no source check, no authentication.
Consequences:

- Every device/process that can reach the host’s LAN address can use this
  Nyx-owned proxy as an open HTTP/CONNECT proxy to any *public* target
  (policy allows public), and to any *granted* private origin — with the
  runtime’s grants, no per-connection identity. Ephemeral port ≠ secret
  (scan range is small; same-host users can read it straight from Chrome’s
  `/proc` cmdline, as the spike test itself demonstrates at `lib.rs:1183-1193`).
- In server mode (`nyx serve` on a LAN, threat T6) this turns a render
  enforcement mechanism into a network-service vulnerability. On a
  single-user laptop it exposes the owner to café-LAN abuse.
- The stated rationale — Chromium implicitly bypasses proxies for loopback
  despite `<-loopback>` (`lib.rs:451-454`, inventory L201-204) — rests on
  spike run `49279648693`, which predates the bare-switch fix (`7938393`):
  in that run `<-loopback>` arrived as `----proxy-bypass-list=…` and was
  inert, so the run cannot distinguish “Chrome ignores `<-loopback>`” from
  “the switch never arrived”. The LAN bind may be solving a self-inflicted
  problem.

**Smallest fix:** bind `127.0.0.1`, keep `<-loopback>`, rerun the spike cell
(loopback fixture is precisely the target class that needs it). Defence in
depth regardless: drop non-loopback peers in the accept loop. If a
non-loopback bind is ever truly required (remote browser mode), require
per-launch proxy credentials — never an unauthenticated listener.
Severity: **High** conditional on LAN exposure (i.e. all server deployments
and shared networks); Medium on a trusted single-user LAN. Gate-A residual —
land before wiring, and before treating `navigate=true` as settled anywhere
but a fully trusted host.

## 3. R-02 coverage — by construction vs proven

The browser-level `--proxy-server` is per-profile/network-service, so *all*
targets in the launched browser share it — a genuinely stronger coverage
argument than per-session Fetch ever offered. Honest scoping:

| Class | Status |
|---|---|
| Documents, subresources, dedicated-worker egress, plain WebSocket handshake | **Proven in spike run 49281713186** (positive control + zero denied hits, §5) |
| `wss://` (CONNECT + upgrade inside tunnel), shared workers, service-worker requests, OOPIF/subframes, popups/`window.open`, downloads, form navigations, EventSource/beacon | **By construction** (same profile proxy), unproven individually. Note the cmdline carries chromiumoxide’s `--disable-popup-blocking`, so popups are *expected* to occur — and to traverse the proxy |
| Redirects during load, HTTP↔HTTPS upgrade/downgrade | By construction (new proxied connection per hop, §1), **not yet exercised** in a fixture (inventory L240 admits) |
| Prerender/speculation, preconnect socket pooling | **Unproven** (inventory L240-243 admits). Preconnect should CONNECT through the proxy; speculation-prerender pages share the profile proxy — both need counting tests |
| WebRTC UDP (STUN/TURN-UDP, host candidates), WebTransport/QUIC-UDP, direct TCP/UDP socket APIs, browser-internal services | **Not covered by a TCP HTTP proxy.** No compensating switches in `lib.rs:653-664` |

### G-05 — Non-TCP egress remains open — **Medium (WebRTC), must-fix before wiring hostile pages**

`--proxy-server=http://…` governs TCP HTTP(S). WebRTC media/data channels use
UDP directly: a hostile page can obtain host candidates (local IPs — a
privacy leak against the no-phone-home posture), and direct UDP packets to
STUN/TURN servers and candidate addresses including RFC1918 destinations
(bounded-payload UDP reachability to internal services; not a reliable
TCP-SSRF primitive, but not nothing). WebTransport (HTTP/3 over UDP) and
experimental direct-socket APIs are in the same uncovered family. Chromium
defaults help at the margins (cmdline shows
`--disable-background-networking`, extensions disabled), but nothing in the
launch args addresses WebRTC.

**Smallest fix:** add `--force-webrtc-ip-handling-policy=disable_non_proxied_udp`
(and evaluate `--disable-features=WebTransport` or equivalent for Chrome 159),
plus a counting-UDP-server probe in the spike fixture (page attempts
`RTCPeerConnection` to the denied host; assert zero packets). Until then, the
code comment “all browser egress is forced through…” (`lib.rs:513-520`) and
inventory L218-220 overclaim by exactly this family — narrow the wording to
“all TCP/HTTP(S) browser egress”.

**Capability honesty overall:** `navigate=true` is now far better scoped than
Batch 2 — single flag, dynamic on proxy health, all other flags false
(`lib.rs:681-684,713-720`), and the inventory’s “still not proven” list
(L240-246) is candid. Remaining dishonesty is only the absolutist phrasing
above and the implicit promise that `navigate` loads *arbitrary* pages
(including WebRTC/WebTransport users) safely.

## 4. R-03/R-04 lifecycle

### What is correct

- **No readiness race.** The listener is bound with `TcpListener::bind().await`
  *before* `Browser::launch` (`lib.rs:627-674`); the socket accepts into the
  OS backlog even before the accept task first polls, and Chromium is pointed
  at the proxy from its first byte. This is strictly better than the old
  spawn-then-goto. Arming failure (bind error) fails launch before any
  browser exists (`:486-492`).
- **Dynamic capability, honestly computed.** `capabilities()` ANDs the launch
  claim with `proxy_alive()` (`!task.is_finished()`, `:553-557,713-720`);
  `navigate` rechecks both the stored flag and `proxy_alive()` and refuses
  closed (`:737-746`). The test aborts the proxy and asserts claim-drop +
  `NavigationFailed` (`:1304-1317`). A tiny check→goto race remains, but it
  fails *closed*: if the proxy dies in the window, Chromium’s connections go
  to a dead proxy port and fail — the browser-level proxy config is itself
  the backstop, independent of task health.
- **Page lifecycle.** Superseded page closed before the new one is created
  (`:750-756`); failed `goto` closes its page (`:762-765`); pre-check failures
  preserve the previous page. Direct-navigation-to-denied is refused by the
  browser hitting the proxy (fixture asserts zero new hits, `:1319-1326` —
  though see G-08 on attribution after proxy-kill).
- **Panic isolation.** Per-connection handlers are spawned tasks
  (`:500-502`); a panic (e.g. in a surface’s audit callback) kills only that
  connection — and on the Allow path the audit fires *before* forwarding
  (`:352-355`), so a panicking callback fails the connection closed, not open.
  The accept loop itself contains no unwraps.

### G-06 — Lifecycle residuals — **Low-Medium**

- **Established tunnels outlive the accept task.** Dropping the runtime aborts
  only the accept loop (`Drop`, `:532-538`); in-flight connection tasks hold
  cloned grants/audit and their sockets, and `copy_bidirectional` tunnels
  continue until endpoints close. Proxy “death” therefore does not kill
  in-flight egress to already-pinned IPs (bounded harm — those connections
  were classified at connect time — but the health signal overclaims).
  Fix: track connection tasks (`JoinSet`) or a cancellation token; abort all
  on drop/death.
- **Config-build error leaks the proxy.** If `builder.build()` fails
  (`:665-667`), the spawned accept task is dropped *without* abort (only the
  `Browser::launch` error path aborts, `:670-673`) — a detached LAN listener
  (see G-01) outlives the error. One-line fix: abort on every post-bind error path.
- **Accept-loop spin.** `Err(_) => continue` with no backoff (`:504`) can
  busy-loop on persistent accept errors (e.g. EMFILE under connection flood —
  which G-01’s exposure makes reachable). Add backoff/log once (Gate B ties in).
- **`capabilities()` staleness** is inherent to a snapshot API; mitigated by
  the recheck in `navigate` and by proxy-config fail-closed behaviour. Acceptable.

## 5. Grants and audit

### G-02 — Audit coverage has holes — **Medium**

The brief asks for an audit on *every* decision. Actual paths in
`handle_proxy_conn`:

| Path | Audited? |
|---|---|
| Policy allow (after successful pinned connect) | Yes — `Allow` at `:354` |
| Policy deny (classifier) | Yes — bottom emit `:386` |
| DNS failure / timeout | Yes — `Deny(reason)` `:384-386` |
| Pinned-connect failure | Yes — converted to `Deny` `:376-378,386` (note: recorded as deny, not “allow-then-connect-failed”; acceptable but lossy) |
| Unparseable request line | Yes — `:265-268` |
| Unsupported target (non-http/non-CONNECT/non-origin-form) | Yes — `:336-339` |
| **Header read EOF/timeout (no complete head)** | **No — silent return `:242-257`** |
| **Header too large (>16KiB → 431)** | **No audit `:249-254`** |
| **Any decision when audit is `None`** | **No-op `:179-183`** — i.e. every launch via `launch()` / `launch_with_policy()` / `launch_no_sandbox*` (non-audit variants, `:564-611`) audits *nothing*, sandbox warning included |

The last row is the substantive hole: the inventory claims “every decision …
is emitted through the runtime’s audit callback” (L211-213), but three of six
public constructors install no callback, and the spike test’s own
positive-control launch uses a no-audit variant (`lib.rs:1160-1164`). A
surface that picks the convenient constructor silently voids §10 audit
stamping. **Smallest fix:** remove the no-audit variants (or make audit
mandatory in `launch_inner`’s callers, defaulting to a tracing sink), emit a
distinct audit record for header rejects, and give the sandbox warning its
own event type instead of overloading `PolicyDecision::Deny` (`:619-625` —
indistinguishable from a blocked request in any downstream accounting).

### Grants (mostly Gate-B M-E, already improved)

- Exact scheme+host+port when `port=Some` (`lib.rs:140-148,811-859` tests
  cover scheme/port mismatch, blank reason, always-denied-beats-grant,
  mixed answers). `port: None` = any port on the host/scheme — documented at
  `:128-129`, but callers must opt into exactness; for IP-literal grants
  prefer requiring `Some` (Gate B).
- Blank reason = no grant (`:143`), enforced inside the classifier chain via
  synthesized `PrivateHostGrant`s (`:165-172`); always-denied classes beat
  grants in the shared classifier (`nyx-fetch/src/lib.rs:358-362`; render test
  `:846-852`). ✓
- Normalisation: case + one trailing dot + brackets (`:134-138`); punycode
  requirement documented (`:126`); Unicode grant hosts fail closed. ✓
- **Still runtime-global** (Gate B M-E): grants live in the proxy task for the
  runtime’s life (`:493,529`); every navigation inherits them. Per-navigation
  scoping has not landed — correctly tracked as M-E, not a Gate-A regression.
- **Parser-differential note (Low–Medium, G-03).** The hand-rolled proxy
  parser classifies absolute-URI by URL host but forwards client headers
  verbatim (`:363-369`), and liberally accepts origin-form by first `Host:`
  header (`:311-331`). Chromium is canonical, so this is latent; but a
  mismatched/duplicate `Host` (absolute-URI host ≠ forwarded Host) lets the
  *upstream vhost* differ from the classified host on shared hosting.
  Smallest fix: rewrite `Host` to the classified authority (or reject
  mismatch/duplicates), drop the origin-form path entirely (browsers never
  need it against us), and reject empty hosts (§1). The lossy head decode
  (`:259`) is a further reason to keep non-Chromium clients out — reinforcing G-01.

### No-sandbox + SHA-256

- Explicit constructors only ✓ (`:592-611`); default `launch*` is sandbox-on.
  Env var remains test-only (`:1156`, workflow L50-51) ✓. Audit warning fires
  only in the `*_and_audit` variants (G-02) — the *mechanism* exists, the
  *guarantee* doesn’t.
- Workflow now pins the full digest and asserts it
  (`s3-spike.yml:28-29,39`); I verified `chrome-linux64.zip: OK` in run
  `49281713186`’s log. Closed (R-08). Job name still says “Fetch interception”
  (L18) — cosmetic.

## 6. Spike evidence (run 49281713186)

Strengths, now substantial: positive control with same-origin worker egress
succeeding when granted (`lib.rs:1168-1220`; hits>0 + worker `"ok"`), CORS
neutralised properly (evil server sends `Access-Control-Allow-Origin: *`,
`:1038`; worker script same-origin by design, `:1077-1085` — the SOP-refused
variant was diagnosed in run 49275761872 and avoided), deterministic settle
via polling worker/WS state with 10s deadline (`:1261-1280`, no fixed sleep),
zero-hit delta asserted (`:1283-1288`), direct denied navigation refused
(`:1319-1326`), proxy-death claim-drop + fail-closed (`:1304-1317`), unique
per-launch profile dirs (`:658-663`) with the control browser dropped before
relaunch (`:1222-1224`) — the SingletonLock history is genuinely excluded.

### G-08 — Remaining alternative explanations / attribution gaps — **Low-Medium**

- **CORS/SOP for the denied worker fetch: excluded.** If the proxy were
  bypassed, the evil server’s `ACAO: *` would let the granted-path fetch
  succeed (positive control proves exactly that path); denied run settles to
  `fetch-error` (`:1293-1298`) with zero hits. Attribution to the proxy is sound.
- **WebSocket positive attribution: weak.** The control asserts worker `"ok"`
  and total hits > 0, but never asserts the WS *opened* under grant — hits
  could be img/script alone. Denied-side zero-delta still covers WS
  cumulatively. Smallest fix: record `__nyxWs` in the control and assert
  `"open"` (evil fixture would need a real WS echo — or assert hits delta
  attributable to the WS attempt window).
- **Pass-path audit not asserted.** `denied_decisions` appears only inside
  failure messages (`:1286,1297`); a passing run need not contain a single
  `Deny(127.0.0.2…)` record. Assert ≥1 deny naming the denied host.
- **Proxy-death segment mislabels its cause.** After aborting the proxy
  (`:1306-1308`), `navigate(&evil_base)` is refused by the `proxy_alive`
  pre-check (`:742-746`), not “at the proxy” (`:1319-1320` comment), and the
  zero-hit assert (`:1326`) is tautological in that state. The segment proves
  health-drop/fail-closed (its real purpose); relabel it and, ideally, reorder
  the direct-denied-navigation assert *before* killing the proxy on a fresh
  enforced launch.
- **Img timing residue (Low).** Settle waits on worker+WS; a bypassed `<img>`
  request is initiated before the inline script runs, so in practice it lands
  before settle — but the assert is still racy in principle for the img leg.
  Waiting for document `load`/`networkidle` would close it formally.

Overall: the run proves what inventory L232-238 claims for the exercised
classes, with the holes above being tightening opportunities, not
alternative-explanation escapes for the headline result.

## 7. Gate B (M-E…M-I) completeness, and wiring conditions

The inventory’s Gate-B list (L179-195, plus “still not proven” L240-246) is
**core-correct but incomplete and partly stale**:

- **M-E** — *Partially landed:* origin-scoped grants + blank-reason + audit
  callback exist. Still open: per-navigation/session grant lifetime,
  persistent surface audit (the callback is in-process only; nothing forces a
  surface to install one — G-02), punycode docs ✓ done.
- **M-F** — *Partially landed:* explicit constructors + audit-variant warning +
  env confined to tests ✓. Still open: operator *config* grant (vs API choice),
  `nyx doctor` reporting, sandbox-on CI cell (inventory admits, L245-246).
- **M-G** — *Open:* no navigation deadline (sequential 5s DNS × per-IP connect
  × per-read header timeouts), unbounded connection tasks, no request/byte
  accounting (`copy_bidirectional` uncounted). Audit callback is the hook, not
  the accounting.
- **M-H** — *Open:* no robots pre-check in `navigate`; contexts are
  per-*launch* unique dirs (better than Batch 2’s shared default) but shared
  across all navigations/principals within a runtime, and temp profile dirs
  are never cleaned (`lib.rs:658-663` — disk/privacy residue, add to M-H);
  `intercept` flag semantics still undecided (internal proxy ≠ HAR capture).
- **M-I** — *Open:* s3 cell remains non-PR (`s3-spike.yml:3-6`); inventory exit
  criteria (L250-258) remain unchecked, correctly.

**Missing from Gate B — add:**

- **M-J (G-01)** Loopback-only proxy bind (or authenticated non-loopback) +
  peer restriction; rerun spike on loopback bind to retire the LAN workaround.
- **M-K (G-05)** WebRTC/UDP/WebTransport disablement switches + counting-UDP
  probe; or an explicit, documented residual-risk acceptance.
- **M-L (G-02/G-03/G-06)** Mandatory audit (no no-audit constructors for
  grant/no-sandbox launches), structured audit events, Host-header
  rewrite/reject + drop origin-form liberal path, connection-task tracking
  with shutdown, accept-loop backoff, abort proxy on *all* launch-error paths.

**Wiring conditions (CLI `scrape --render`, server sessions, MCP):** G-01,
G-05 (or documented acceptance), G-02 mandatory-audit, and M-E/M-H
(per-navigation grants + audit persistence, robots, context-per-principal)
for any agent-facing surface; M-F config gating before any server-mode
no-sandbox use; M-G/M-I before Phase 1 exit proper.

---

## Bottom line

The proxy is the right architecture and the pinning mechanism is genuinely
closed for proxied TCP traffic — resolve-once, same-slice pin, no fallback,
fail-closed, audited (when a callback exists), with DoH/bypass switches
verified on the wire. What keeps Gate A from closing outright is a short,
concrete list: **loopback-bind the proxy, cover or disable UDP-class egress,
make audit mandatory, and add the redirect/WS-control-tightening tests.**
Land those, and `navigate=true` has this reviewer’s signature for Phase-1
implementation behind the library boundary, with Gate B as the exit gate.
