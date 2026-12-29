# Phase 3 Batch 5 delta security review — live view tickets/WS, screencast, HITL input-owner

- **HEAD reviewed:** `b91d304e056df9b324296cb803355ddaac10aa48`
- **Date:** 29 December 2026. Read-only review.
- **CI verified via `gh`:** Rust `52572980568@b91d304` ✓ ·
  Studio (ui + ui-e2e) `52571534984@48524ec` ✓ ·
  s3-spike `52571544188@48524ec` — overall red **by leg**, verified
  leg-by-leg from the log: `SCREENCAST_TEST_EXIT=0`
  (`SCREENCAST_CONTRACT_OK`, ids 1→2 restart 1, decoded sizes
  6338/7231/12198), R12 `R12_VERDICT_FAIL` at 52 frames/≥60 bar
  (identical envelope, partial-pass mapping unchanged), main leg red
  on the known WebRTC UDP assert (7 hits incl. sanity), R1 isolated
  leg `R1_ENVIRONMENT_INCAPABLE` (os error 111), sandbox-on smoke red
  (container environment finding). No new red leg.
- **Normative:** `architecture.md` §6; `PHASE3.md` Batch 5 status incl.
  residuals (a)–(l); Batch 4 inheritance conditions (ticketed WS auth,
  frames as untrusted content, no parallel gate).

## Verdicts per area

| Area | Verdict |
|---|---|
| 1. Ticket lifecycle | **Partially closed** |
| 2. Issue gates | **Closed** |
| 3. Input owner / HITL | **Partially closed** |
| 4. Screencast adapter | **Partially closed** |
| 5. WS protocol abuse | **Partially closed** |
| 6. HITL/elicitation reuse | **Closed** |
| 7. Credentialed-profile deny + screenshot-poll | **Partially closed** |
| 8. Regressions / deps | **Closed** |

**FINAL: YES — Batch 5 security sign-off; Batch 6 entry clears.** The
ticketed-WS inheritance (single-use, short-lived, session+principal-bound,
hash-only storage) is held in code, not just in prose; frames are data
end-to-end with no HTML sink. Findings below are bounded residuals:
gates that are correct per-surface but not global, an uncharged
human-click path, and the pre-existing credentialed-profile poll
surface. Nothing requires unwiring live view.

---

## 1. Ticket lifecycle — Partially closed

Held: 32 random bytes via the workspace `rand::fill` CSPRNG
(`nyx-session:140-155`), hex (256-bit); storage is a host-memory map
keyed by `sha256(ticket)` whose record type
`{session_id, principal_id, expires_at, used}` structurally cannot
hold the raw ticket (`:118-126`) — and `IssuedViewTicket` (the only
raw holder) derives `Debug` — a struct-derive `Debug` on a public
return type is a logging hazard if any caller ever `{:?}`s it (no
current caller does; Low). TTL 60s wall-clock (`now >= expires_at`
refuses, `:2537`); clock-backwards extension is inherent to wall
clocks and bounded by single-use + the issue-time purge
(`retain(expires_at > now)`, `:2491`). Consume is atomic under the
ticket lock: binding mismatch does **not** burn (so a ticket presented
to the wrong session path remains usable at its own — sound, and it
doesn’t leak which binding failed since every failure is the same
generic `ViewTicketInvalid`); expired/replayed burn-on-consume
(`:2537-2544`) ✓. Revocation on close/expire/crash all call
`revoke_view_tickets` (`:1972,2027,2098`) ✓ — but note `crash_session`
is a supervisor hook with no production caller found in grep (host
personalities must invoke it on driver death; today nothing does, so
tickets for a crashed-but-not-closed session survive until expiry —
60s bound makes this Low).

Ticket carriage: never in the URL (`ws_url` has no query; Studio
uses the subprotocol, `App.tsx:1093-1095`); Bearer preferred,
`nyx.view.<ticket>` subprotocol fallback (`nyx-server:1236-1263`) —
the subprotocol token *is* selected back via
`upgrade.protocols([token])`, so the raw ticket rides the
`Sec-WebSocket-Protocol` header, which proxies/browsers may log —
acceptable for a 60s single-use secret, and the alternative (a
long-lived bearer) is correctly refused (4401 by construction,
`:1147-1164`). `ws_url` built from the `Host` header (`:825-839`):
an attacker-supplied Host on the *ticket-issue* request only makes
the response name that host — the caller already holds the ticket
and chooses where to connect; no redirect/telemetry path consumes
`ws_url` server-side. Residual (j) as documented; Low.

Middleware ordering verified: the WS handler never resolves a
long-lived principal (ticket is the only socket authority);
`implicit_owner_peer_gate` still runs first on the merged router, so
an undecided headerless connect in implicit-owner mode is peer-gated,
and the ticket-issue POST goes through the ordinary
`authorize(SESSION)` path (implicit-owner loopback guards from
Phase 2 apply there) ✓. One nuance worth recording: a
Bearer-*ticket* connect in implicit-owner mode passes the peer gate
(it keys on Authorization presence) and is then authorized solely by
ticket consumption — correct by design.

## 2. Issue gates — Closed

Order is check-then-mint on every branch: `session` scope → owner
ACL via `load_owned` (foreign = not-found, indistinguishable) →
terminal-state refusal → credentialed profile deny (including
unclassifiable: no provider / lookup failure ⇒ deny) →
screencast-capable live driver → fail-closed audit → mint
(`nyx-session:2414-2502`). No mint-then-check order exists anywhere.
Refusals are counted and fail-closed audited with ids only
(`deny_view_ticket`, `:2382-2406`); the allow row precedes insertion,
so an audit failure yields no ticket. Ticket string never appears in
audit detail (session_id only) — test-pinned per PHASE3.

## 3. Input owner / HITL — Partially closed

Lease semantics are sound: 120s idle pin (`HUMAN_INPUT_IDLE_TIMEOUT_S`,
`nyx-session:62`), lazy expiry on snapshot with audited release
(`lease_snapshot`/`audit_idle_release`, `:2689-2723`), wall-clock
based (clock-backwards extends an idle lease — same bound as ticket
residual; Low). Agent `act` holds the per-session gate for the whole
batch and rejects with `human/<id>` naming the holder (`:1849-1893`);
takeover/human input `try_lock` and deny deterministically mid-batch
— the blocking-fake race test is genuine (PHASE3 notes the earlier
15-min hang root-caused to cloning the gate under the live lock and
fixed via the gates map, `:2725-2744`). Human dispatch re-checks
holder identity against the lease (`human_action_at`, `:2929-2946`):
socket-bound principal ≠ holder ⇒ typed conflict before any driver
call. Release paths: socket close (server calls
`takeover_release` with the socket-bound principal,
`nyx-server:1226-1229`), explicit release (fail-closed audit before
clearing; audit failure leaves the lease held — safe direction),
session close (entry dropped; lease dies with it), driver death
(crash path drops the live entry; lease is in-memory on the entry) —
all code-verified; explicit socket-close release is exercised by the
e2e (release → agent act 200). Human rows: actor `human/<id>`,
single-char keys redacted exactly like fill text (`:3015-3035`),
human rows replay as gaps (`:2245` region in recover).

Residual: **human clicks are not page-budget charged.**
`human_action_at` passes `rec.pages_used` as `pages_used_before` and
never increments any counter for clicks (`:2948-2957`) — correct in
that clicks aren’t page-consuming actions, but a human can click-
navigate a credentialed-free page indefinitely within the minute/TTL
caps. Bounded by idle/hard TTLs and the fact that the holder is an
authenticated principal’s own session; Low. Also: agent-act 422 names
`human/<principal_id>` — same-tenant sessions only (load_owned
scoped), so no cross-principal leak.

## 4. Screencast adapter — Partially closed

Flow control is real: the listener task stores at most one frame,
waits for the consumer ack (watch channel) before acking CDP, and
Chromium withholds further frames meanwhile — memory is bounded by
one frame + the CDP session’s own buffering (`nyx-render:3614-3665`).
Stop sets the flag and aborts the task; restart re-listens (contract
leg asserts ids 1→2 incl. restart). Base64 decode (`6a8c6ce`) is a
dependency-free decoder; decoded sizes (~¾ of R12 wire lengths) are
quoted honestly in PHASE3 residual (a) and the contract leg
(6,338/7,231/12,198) ✓. Server never parses JPEGs (pass-through
binary), Studio renders `Blob` images only (`App.tsx:1058-1062,
1129-1130`) — no `innerHTML`/`eval` sink exists in the live-view
screen (grep-verified); frame header fields (`frame_id`, width,
height) are server-generated numbers rendered as React text/props,
never page-controlled strings. ✓

Residual: `start_view` checks `screencast_supported()` on the driver
before minting (service layer) *and* the adapter refuses
`attached_external` at start (`:3578-3580`) — but
`Capabilities.screencast` on CDP-attached runtimes is constructed
`..default()` (false) while managed launches set true
(`:2060,2173` regions) ✓ as claimed. One inconsistency: capability
claim is static at construction for screencast (unlike dynamic
navigate/proxy health) — if the listener task dies, `next_frame`
returns `Ok(None)` forever and the socket idles rather than erroring.
Low (availability, not disclosure).

## 5. WS protocol abuse — Partially closed

Malformed/unknown/binary control ⇒ typed error reply then close 1008,
no panic paths found (serde parse → `malformed()`); resize refused
typed `configuration_required` with no adapter state touched
(`nyx-server:1113-1122` region in handle_view_control) ✓. Input
bounds: type-via-keys capped at 200 chars server-side (`:1076-1082`);
click coordinates must be finite/non-negative but are **not**
upper-bounded against the 1280×800 envelope (adapter/CDP will clamp
or miss — a huge coordinate is a no-op click off-page, not a crash;
Low); `press_key` key names are **not allowlisted** server-side —
any string goes to CDP `dispatchKeyEvent`, which ignores unknown keys;
a ≥2-char key is treated as a named key (logged unredacted, unlike
single chars) — acceptable, but note a human could spell text via
multi-char “keys” that the redactor (single-char only) won’t redact:
the key string itself lands in the ActionLog. That is the holder
typing into their own session log — Low, worth a length cap on `key`.
Slow-viewer: one outstanding frame server-side, one in the adapter,
drop-to-latest by ack gating; channel audit — the only channels in
the path are the watch ack channel (single-slot) and axum’s socket
buffer; no unbounded queue found in session/render/server layers ✓.
Second socket with same ticket ⇒ replayed ⇒ 4401; ticket-for-A on
session B’s path ⇒ binding mismatch ⇒ 4401 (doesn’t burn, §1);
socket-without-ticket ⇒ 4401 — all three asserted in the server WS
tests per PHASE3 Item 3 and consistent with the code paths above.

## 6. HITL / elicitation — Closed

No new confirmation storage exists (grep: no pending-gate store);
elicitation remains the synchronous Phase 2 MRTR gate. The Item 4
test proves both directions genuinely: incapable client +
held takeover ⇒ still `elicitation_unavailable` (takeover ≠
elicitation); approving client + held takeover ⇒ agent batch still
`conflict` (approval doesn’t override the lease); after release,
approve executes exactly once. Gate summaries unchanged
(ids/hashes only).

## 7. Credentialed profiles + screenshot poll — Partially closed

Live-view deny-by-default is enforced at issue (§2) and again
implicitly: a credentialed session *can* take screenshots through the
ordinary `screenshot` action (Batch 1 surface, gated by session grant
checks) and those bytes are fetchable via
`GET /v1/sessions/{id}/snapshots/{snapshot_id}` — which is
owner+session scoped (`snapshot_bytes` requires both session and
principal attribution match, `nyx-session:2985-3012`) but does **not**
re-check the credentialed flag. So the credentialed-profile *frame*
deny is not circumvented by a different principal (only the session
owner-principal can poll), but the owner of a credentialed session
can still exfiltrate its rendered content as stills while frames are
denied — which is arguably the intended semantics (frames = continuous
exposure; a still the owner deliberately screenshots is an agent
action already audited as `screenshot`). Judgement: **not a bypass**
in the multi-principal sense; the deny is about continuous frame
streaming to a socket, and stills remain the pre-existing audited
action. Recommend the docs say exactly that, and Batch 6’s demo does
not present poll as a live-view equivalent for credentialed profiles.
No other mint path exists (crash-recovery re-import goes through
`verify_profile_restore`; a credentialed session already live at
crash recovers *without* a viewer — no ticket can be minted because
issue re-checks credentialed status every time) ✓.

## 8. Regressions / deps — Closed

tokio-tungstenite 0.29.0 (+sha1/base64 already locked) recorded in
PHASE3 with crates.io verification dated 29 Dec 2026 (MIT, rust 1.63;
tungstenite 0.29 MIT/Apache, rust 1.71) — consistent with the lockfile
harvest in `dda4263`; rmcp/chromiumoxide/object_store pins untouched.
Dep-direction: WS lives in `nyx-server` (surface, correct layer);
`nyx-session` ticket service carries no HTTP types (trait-object
service consumed by server handlers). Gen additive (ticket/response
types, routes); mcp-tools unchanged claim holds (no new MCP tools —
live view is REST/Studio only). `search` still advertised 503
(unchanged suite). CLI `session watch` absent (grep: placeholder text
only) ✓. F1 untouched: extract diff `cf1cff7..HEAD` is empty except
the `a230273` pre-freeze alias noted in Batch 3 (already reviewed);
bench-exit not rerun, Batch 4’s 245/0/0 artefact stands.

## Final statement

**YES — Batch 5 security sign-off; Batch 6 entry clears.** The Batch 4
inheritance conditions are held: tickets are 256-bit, hash-only,
60-second, single-use, (session, principal)-bound, audited fail-closed
at issue, and never enter URLs beyond the subprotocol fallback;
frames are untrusted pixels end-to-end (no HTML sink anywhere in the
screen); takeover is a lease over the same gate path, not a parallel
confirmation system, and provably neither satisfies nor is overridden
by elicitation. Accepted residuals (tight list):

1. `NYX_IN_NS`-style edges aside, CDP-attached runtimes report
   screencast capability dynamically-honest (false) but the stored
   claim is static for managed launches; a dead listener idles the
   view rather than erroring.
2. Human clicks are not charged to `budget.pages`; mount-import and
   human navigation are bounded only by minute/TTL caps.
3. `press_key` key strings are unallowlisted and multi-char keys are
   logged unredacted (holder’s own session log).
4. Click coordinates upper-unbounded (adapter-clamped no-op).
5. `ws_url` from Host header (same-origin assumption, documented);
   subprotocol ticket visible to handshake-logging infrastructure
   (60s single-use bound).
6. Credentialed-profile stills via the audited screenshot action +
   snapshot-bytes endpoint remain available to the session owner
   while frames deny — semantics to state in Batch 6 demo materials.
7. Carried: UDP containment, R12 ≥60 bar, max-fps unmeasured,
   wal perms, plaintext webhook secrets, KDF floors (closed Batch 3).

Must-fix before Batch 6 demo/soak (not entry blockers): none that
require unwiring; the demo script should (a) avoid presenting
screenshot-poll as live view for credentialed profiles, and (b) keep
the R12 partial-pass wording verbatim. Soak should pre-register the
session/ticket/lease leak budgets per PHASE3 Batch 6 entry gate.
