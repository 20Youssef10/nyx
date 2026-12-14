# Gate A closeout review — render filtering proxy residuals (M-J/M-K/M-L)

- **HEAD reviewed:** `74690518205b10ebf8361b45e5a748289dc88c87`
- **Spike run verified:** `49292002887` — success (read via `gh run view`),
  log inspected for cmdline + SHA-256 lines.
- **Date:** 14 December 2026. Read-only (no edits, no cargo; `gh` reads only).
- **Files:** `crates/nyx-render/src/lib.rs`,
  `docs/phase1/spike-s3-inventory.md` (dispositions L248-314),
  `.github/workflows/s3-spike.yml`,
  prior reviews `security-render-review.md` (Gate A M-A…M-D) and
  `security-render-gatea-review.md` (G-01…G-08, M-J/M-K/M-L).

## Verdict summary

| Prior item | Verdict now | Basis (short) |
|---|---|---|
| M-A pinning/DoH/rebinding | **Partially closed** — mechanism closed, hostname evidence still thin | Same-slice resolve+pin unchanged (`lib.rs:409-456`); switches cmdline-verified; successive-answer unit test is classifier-only (`:924-945`); no hostname end-to-end test exists |
| M-B coverage | **Partially closed** | TCP classes covered by construction + proven subset (§3); SW/shared-worker, popups, OOPIF, downloads, prerender, preconnect honestly unprobed |
| M-C lifecycle | **Closed** (minor residuals) | JoinSet tunnel tracking (`:549-576`), config-error abort (`:737-745`), 25ms accept backoff (`:569-573`), dynamic capability (`:793-800`) |
| M-D spike strengthening | **Closed** | Positive control incl. WS leg + recorded Allows, deterministic settle, Deny-audit assertions, redirect-in-load, direct-denial-before-proxy-death, SHA-256 asserted (§5) |
| M-J / G-01 loopback bind | **Closed** | `127.0.0.1:0` bind (`:540`), peer drop (`:559-561`), hermetic assert (`:1066-1072`), cmdline-verified loopback proxy + `<-loopback>` |
| M-K / G-05 UDP | **Partially closed** | WebRTC/WebTransport/QUIC switches present on cmdline (`:719-726`); UDP effectiveness unproven — correctly carried as residual |
| M-L / G-02+G-03+G-06 | **Partially closed** | Mandatory audit constructors, `SandboxDisabled` event, header-reject audits, Host rewrite/reject, origin-form dropped — all landed. Residual: `discarding_audit()` is an explicit silent sink, and two navigate-refusal paths emit no audit (§4) |

**Final statement: `navigate=true` behind the `nyx-render` library boundary is
now acceptable.** No production callers exist (grep: no `launch*` callers
outside the crate), the enforcement mechanism is sound for TCP/HTTP(S), and
every residual is honestly dispositioned in the inventory. What remains is
exactly the Gate-B wiring list in §6 — none of it blocks the library-level
capability, all of it blocks CLI/server/MCP wiring.

---

## 1. G-01 / M-J — loopback bind

Closed, cleanly:

- Bind is the literal `"127.0.0.1:0"` (`lib.rs:540-546`); the old
  UDP-route-probe LAN selection is gone entirely. Accept loop additionally
  drops non-loopback peers (`:559-561`) — redundant given the bind, correct
  as defence in depth.
- `<-loopback>` retained as a launch switch (`:718`) and defence in depth;
  run `49292002887`’s cmdline (inspected) shows
  `--proxy-server=http://127.0.0.1:37005` and
  `--proxy-bypass-list=<-loopback>`. The loopback fixture targets (page on
  127.0.0.1 granted, denied legs on 127.0.0.2) traverse the proxy in that
  run — the earlier “Chrome ignores `<-loopback>`” conclusion is retired
  with its mangled-flag provenance explained (inventory L254-261).
- Hermetic assert added (`lib.rs:1066-1072`: returned host must parse as
  loopback) — the regression cannot silently reintroduce a LAN bind.
- Port is OS-ephemeral (`:0`), not predictable *remotely*; loopback-only
  binding means remote predictability/scan exposure no longer exists.

**Residual local-process risk (honest assessment, Low).** Any same-host
process that can connect to loopback can use the proxy (public targets and
this runtime’s granted private origins) without authentication — and can
discover host:port from Chrome’s world-readable `/proc/<pid>/cmdline`
(the spike dump at `lib.rs:1344-1354` does exactly this). The same applies
to Chromium’s own CDP debugging endpoint (`--remote-debugging-port=0` in
the cmdline). No token authenticates Chromium→proxy; Chrome proxy auth
would add 407-challenge complexity for little gain on a single-user host.
Disposition: acceptable under the local-first owner threat model (*sec* §1
out-of-scope: owner on own machine); **server-mode wiring condition** —
`nyx serve` must run on a trusted host with no untrusted local users, or a
future token/peer restriction must land (§6).

## 2. Pinning / DoH / rebinding evidence

- **Mechanism (unchanged, still sound):** per-connection fresh resolution
  (`lib.rs:214-225`), classification and pinned connect on the identical
  slice (`:409-456`), sequential fallback only within the validated set
  (`:471-490`), no cache, no re-resolve, no direct fallback on error.
- **Switches verified on the wire** in run `49292002887`: proxy-server,
  bypass-list, `disable-dns-over-https`, and
  `disable-features=DnsOverHttps,AsyncDns,BuiltInDnsClient,WebTransport,Quic`
  all present in the dumped cmdline, as is
  `--force-webrtc-ip-handling-policy=disable_non_proxied_udp` (§3). (The
  cmdline also carries chromiumoxide’s own second `--disable-features=
  TranslateUI`; duplicate-switch precedence in Chrome is not evidenced here,
  which is one more reason the DoH switches must not be load-bearing — and
  they aren’t: with `--proxy-server` forced, target resolution is the
  proxy’s syscall, not Chromium’s.)
- **Successive-answer test scope — accept with eyes open.** The new unit
  test (`lib.rs:924-945`) calls the *pure classifier* twice (public→Allow,
  private→Deny, mixed→Deny). It proves there is no classifier-level verdict
  caching, but the classifier is stateless by construction; it does not
  exercise the proxy’s resolver. The actual rebinding argument is structural
  (no cache map exists; per-connection slice is handed to both decision and
  connect, `:409-414`) plus hermetic proxy tests, all of which use IP-literal
  targets. **No test anywhere resolves a hostname through the proxy
  end-to-end.** For the library boundary this is acceptable evidence
  (mechanism inspection is decisive here); before wiring, add a hostname
  fixture (e.g. resolver stub or `/etc/hosts`-style entry) to the spike —
  listed in §6, not a Gate-A blocker.

## 3. Coverage claims vs unprobed list

Claim scoping is now honest where it counts:

- Code doc: “all **TCP/HTTP(S)** browser egress … workers/WebSockets/
  popups/OOPIFs traverse the same proxy **for their TCP traffic**” with the
  UDP residual named (`lib.rs:582-594`). Two stale absolutisms remain in
  comments — “Force ALL browser egress” (`:701-705`) and “all browser
  egress traverses…” (`:103-105`). **Low (wording)**; align them.
- Inventory residual list (L304-314) is exact and matches my independent
  list: SW paths, shared-worker egress, popups, OOPIF, downloads,
  prerender/speculation, preconnect, UDP effectiveness, robots (M-H),
  per-principal contexts (M-H), accounting (M-G), sandbox-on CI (M-F).
  Redirect-in-load has correctly *left* the unprobed list (now proven, §5).
- Proven this round: documents, subresources, dedicated-worker egress,
  plain WS handshake, redirect hop, direct navigation — all TCP, all
  through the one proxy. Remaining classes are covered *by construction*
  (single browser-level `--proxy-server` for the profile) but untested;
  that distinction is now stated wherever it matters except the two
  comment lines above.

**M-K (UDP): partially closed, correctly dispositioned.** Switches present
and cmdline-verified (`lib.rs:719-726`; comment at `:721-725` itself says
effectiveness unproven). No counting-UDP probe exists, so “WebRTC cannot
egress UDP” remains an assumption about Chrome 159 switch semantics
(including the duplicate-`disable-features` question in §2). Severity
unchanged from G-05 as a *residual*: Medium if hostile pages are rendered
before a UDP probe lands; acceptable behind the library boundary with the
inventory’s explicit “documented uncovered family” (L268-269).

## 4. Audit (M-L)

### Landed

- **Every constructor takes `PolicyAudit`** (`lib.rs:641-679`); the old
  no-audit variants are gone (breaking signature change, correctly so).
  `unlaunched()` internally uses `discarding_audit()` (`:623`) but can make
  no decisions — `navigate` fails `BrowserGone` first (`:808-811`).
- **`SandboxDisabled` is its own audit event** (`:112-114`), emitted at
  launch only on the no-sandbox constructors (`:687-689`) — no longer
  overloads `Deny`. ✓
- **Every proxy decision path emits:** allow (post-connect, `:416`), policy
  deny / DNS failure / connect failure (converted to `Deny`, `:453-463`),
  unparseable request line (`:300-303`), unsupported target incl. dropped
  origin-form (`:349-359`), empty host (`:330-332` → unsupported),
  Host mismatch/duplicate (`:394-400`), header EOF (`:262-268`), header
  timeout/failure (`:285-291`), header oversize (`:274-283`), and the
  navigate pre-check deny (`:853-854`). That closes the G-02 table in full
  for the proxy itself.
- **Parser (G-03) closed:** origin-form liberal path deleted (fail-closed
  `:349-355`); duplicate/mismatched `Host` rejected (`:378-407`);
  forwarded `Host` rewritten to the classified authority, inserted if
  absent (`:425-446`); absolute-URI classification and forwarding now
  cannot disagree about the vhost. CONNECT correctly skips Host checks
  (authority is the CONNECT target; inner TLS SNI is Chromium’s).

### Residuals (both small, both wiring-relevant)

- **`discarding_audit()` silent discard (`:124-127`).** Mandatory-to-pass
  is a real improvement — the choice is now explicit and greppable — but a
  surface can still satisfy the type system while voiding §10 audit
  stamping. For the *library* this is acceptable (tests and owner-local
  throwaway use are legitimate discarders). For CLI/server/MCP wiring it is
  **not**: §6 requires a persistent, bounded sink at every surface and
  forbids `discarding_audit` outside tests. Note also `recording_audit()`
  (`:131-138`) is an unbounded in-memory `Vec` — fine for tests, not a
  production sink; surfaces must supply their own bounded/persistent one.
- **Two navigate-refusal paths emit no audit event:** scheme-not-allowed
  (`:812-816`) and proxy-unavailable (`:822-826`) return errors to the
  caller without an audit record (the proxy-death test at `:1541-1565`
  even documents the gap). These are runtime refusals, not proxy decisions,
  so the “every decision” claim holds for the proxy; but for audit
  completeness at wiring time, emit a `Deny` (or a dedicated refusal event)
  on both paths. **Low.**

## 5. Lifecycle + spike evidence

### Lifecycle (M-C/G-06) — closed with minor notes

- **JoinSet tracking real:** connection tasks live in a `JoinSet` owned by
  the accept task (`lib.rs:548-567`); aborting the accept task (Drop
  ` :606-612`, or test abort) drops the set and aborts in-flight tunnels —
  the G-06 “tunnels outlive enforcement” hole is closed. Reaping is
  opportunistic on next accept (`:562`), sufficient.
- **Config-build leak fixed:** both post-bind error paths abort the proxy
  (`:737-751`); bind/addr errors occur before spawn and drop the listener.
- **Busy-spin fixed:** 25ms backoff on accept error (`:569-573`).
- **Capability race:** `capabilities()` is still a snapshot (`:793-800`) and
  `navigate` checks liveness at `:822-826`, then re-resolves in the
  pre-check (`:832-859`, up to ~5s) before `goto`. Death inside that window
  is fail-closed twice over: established tunnels are aborted via the
  JoinSet, and new Chromium connections target a dead loopback port.
  Availability wart only (a navigation that could have succeeded fails);
  no enforcement window. Note the stale error string at `:818-820`
  (“pending Gate A proxy pinning”) — cosmetic, fix opportunistically.

### Spike run 49292002887 — M-D closed

Verified in log: `chrome-linux64.zip: OK`, test `ok` (1.08s), cmdline as in
§1/§3. Design improvements all present in code:

- Positive control waits for *both* probes, asserts worker `"ok"`, ≥4
  evil hits, and ≥1 recorded `Allow` (`lib.rs:1361-1401`); the WS leg is
  granted via its CONNECT-as-https grant (`:1330-1333`) and its attempt is
  inside the ≥4 count (img+script+worker+WS). Strictly, ≥4 could be met by
  a retry elsewhere with WS absent — but combined with the denied-side
  zero-delta and Deny records, attribution is sound.
- Denied side: deterministic settle (`:1440-1457`), zero hit delta
  (`:1460-1465`), worker `fetch-error` (`:1470-1475`), and **≥2 recorded
  Deny decisions naming 127.0.0.2** asserted on the pass path
  (`:1505-1515`) — the G-08 pass-path gap is closed.
- Direct denial now asserted *before* proxy death, with policy-cause
  string (`blocked by render policy`, `:1486-1490`), previous page
  surviving via pre-check-before-close (`:827-859,1491-1495`), zero hits.
- Redirect-in-load: 302 from the granted origin to the denied host denied
  at the proxy, zero hits, evil content absent either way (`:1517-1539`).
- Proxy-death segment correctly labelled, capability drop polled
  (`:1541-1565`).
- Workflow: full pinned SHA-256 asserted (`s3-spike.yml:28-29,39`), job
  renamed to “…filtering proxy” (L18). Still non-PR by design — that is
  M-I (Gate B), not a Gate-A defect.

Alternative explanations (CORS/SOP, SingletonLock, timing) remain excluded
by the same design elements as last round, now reinforced by the audit
assertions. One honest caveat: all fixture targets are IP literals, so the
proxy’s *hostname* DNS path (§2) is the one enforcement surface this run
does not touch.

## 6. What remains before CLI/server/MCP wiring (tight list)

Gate A is closed enough to sign `navigate=true` behind the library boundary.
Wiring (CLI `scrape --render`, server/MCP sessions) waits on:

1. **Audit persistence (M-E leftovers):** surfaces must install a bounded,
   persistent sink; forbid `discarding_audit()` outside tests; emit audit
   events for navigate scheme/proxy-down refusals (§4).
2. **Grant lifetime (M-E):** per-navigation/session grants with surface
   audit stamps (today: launch-global, `lib.rs:601,763`); prefer
   `port: Some(_)` for IP-literal grants.
3. **Robots + contexts (M-H):** robots pre-check for rendered main
   navigations (shared cache + crawl-delay plumbing if crawl renders);
   per-principal browser contexts/profiles and temp-profile cleanup
   (`user_data_dir` dirs at `:731-736` currently accumulate under `$TMPDIR`);
   decide `intercept` flag semantics.
4. **Deadlines + accounting (M-G):** overall navigation deadline; bounds on
   proxy connection tasks and per-connection timeouts (5s DNS × sequential
   5s/IP connect, 10s/read header reads remain per-connection budgets);
   request/byte counters — `copy_bidirectional` (`:520`) is still uncounted.
5. **Coverage tests (M-B/M-K leftovers):** counting probes for SW,
   shared-worker, popup, OOPIF, download, prerender, preconnect legs;
   hostname-DNS end-to-end fixture (§2); counting-UDP probe to prove or
   replace the WebRTC/WebTransport switches (§3).
6. **Config gating + CI (M-F/M-I):** no-sandbox only via operator config
   grant + startup warning + `nyx doctor` reporting (audit event now
   exists — the surface must use it); sandbox-on CI cell; promote the s3
   cell to a required gate for render-touching PRs; trusted-host condition
   for loopback proxy/CDP exposure (§1) documented for server mode.

## Final statement

Gate A (M-A…M-D, M-J/M-K/M-L mechanisms) is **closed to the standard a
library-boundary capability requires**: pinning is structural, coverage
claims are scoped to TCP/HTTP(S) with the uncovered families named, audit is
mandatory-to-install and complete across proxy paths, lifecycle fails
closed, and the spike evidence now demonstrates attribution rather than mere
absence. **`navigate=true` behind the `nyx-render` library boundary is
acceptable as of HEAD `7469051`.** The six wiring conditions above — all
already tracked as Gate B M-E…M-I plus the M-K probe — are the complete
remaining list before any CLI/server/MCP surface may rely on it.
