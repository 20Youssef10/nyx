# Session-wiring Gate B re-review — Phase 3 Batch 1

- **HEAD reviewed:** `c1a3a8baf9768d597cffb21b00912bc09549ac63`
- **Rust CI:** run `52049815694` at `90db4e0` — success (lint/test/msrv/gen), verified via `gh`.
- **Date:** 27 December 2026. Read-only review.
- **Normative:** `security-and-compliance.md` §10/T10/T12; `architecture.md`
  §1–§2 (Gate B design); `PHASE3.md` Batch 1 status + Gate B evidence record.

## Verdicts per Gate B condition

| Condition | Verdict |
|---|---|
| (a) Persistent audit — every action audited, event shape | **Partially closed** |
| (b) Consequential classes fail closed on audit failure | **Partially closed** |
| (c) Per-session grants: attenuation, expiry/revocation, no self-minting | **Closed** (one scope-name residual in text) |
| Content never authorises `evaluate` | **Closed** |
| Multi-principal isolation + caps | **Partially closed** |
| Recording/script secret hygiene | **Partially closed** |
| FR-21 CDP attach | **Partially closed** — acceptable only as a documented, operator-gated residual |
| R9 attribution / render surface / regressions | **Closed** |

**FINAL: YES — session-wiring Gate B PASSES, and `session_*` may stay wired
live into Batch 2**, subject to the accepted residuals in §9 and with two
items required *before Batch 2 widens credential/profile power* (not before
Batch 2 entry): the script-export boundary fix and the
`configuration_required`-vs-deny audit corrections in §1/§5. No finding
here reopens the Batch 0 sign-off or requires unwiring sessions.

---

## 1. Gate B trio

**(a) Per-session grants — Closed.** Issuance is intersection-only:
`create_session` mints rows solely for scopes in
`[session:evaluate, session:cdp, net:private, robots:override]` that
`require_scope` already passes for the caller (`nyx-session/src/lib.rs:900-937`),
each with a fail-closed `session.grant.issue` audit — a principal cannot
mint beyond its own scopes (owner passes by the documented kind rule, as
in Phase 2). Scope strings match §10 exactly. *Text residual (Low):*
`credential:use`/`profile:mount` are never issued (Batch 2 classes deny
before grant checks, §5) — correct posture.

**(b) Persistent audit — Partially closed.** Shape is right where
written: actor, session, action kind, origin, grant basis, `args_hash`,
result, `source_trust` (`lib.rs:1368-1384`), deny rows via `deny()` with
`grant:"none"` (`:1535-1552`), grant issue/revoke/attach rows
fail-closed. Fail-closed is real: `audit_row(..., fail_closed=true)`
returns `AuditUnavailable` *before* execution (evaluate `:1455-1472`,
cdp attach `:858-872`, grant issue `:922-935`, revoke `:1182-1191`), and
`gate_b_audit_failure_on_evaluate_fails_closed` genuinely injects
failure (`FlakyAudit` fails the next append, `gate_b.rs:227-250,526-562`)
and asserts both the typed refusal and that the fake driver’s
`evaluated` counter stayed 0 — this is a proof, not an absence-of-crash
check. Denied-counter increments on the fail-closed path (`:738-740`).

Gaps (why Partial, all Low-Medium): denied actions audit **best-effort**
(`deny()` uses `fail_closed=false`, `:1550`) — a denied evaluate whose
audit append fails leaves no deny row (the action still did not run, so
enforcement holds; the trail is the loss). Create-level ordinary classes
(`session.create` itself `:955-972`, resume, expire, close) are
best-effort. `append_action_log` failures for *approved* evaluates are
best-effort logged-only (`:1493-1504,1589-1609`) — the audit row exists
(bit completed before execution), so the trail survives; the ActionLog
gap is a recording-integrity issue, not an audit hole.

**(c) Per-navigation re-checks — Closed.** `execute_one` re-reads the
live principal row every action (`life_principal`, `:671-681,1277-1298`)
and `grant_allows` requires live scope **and** an unrevoked/unexpired
session-grant row with matching `principal_id` (`:691-715`); store
listing enforces `revoked_at IS NULL AND (expires_at=0 OR >now)`
(`nyx-store:4389-4403`). `gate_b_revoked_grant_mid_session…` proves the
mechanism end-to-end: evaluate works, `revoke_grant` lands, next
evaluate denied with driver counter frozen, ordinary actions still run
(`gate_b.rs:446-524`). Race surface is the usual check-then-act window
(one action in flight during revoke completes) — inherent, bounded,
acceptable. Principal revocation mid-session denies every subsequent
action via the live re-read ✓.

## 2. Page content never authorises `evaluate` — Closed

Denial mechanism is purely grant-based (`grant_allows` on live principal
+ session grant; page content is never an input to the decision,
`lib.rs:1430-1453`). The test construction is realistic enough for its
claim: hostile instruction text is the fixture page’s content, the agent
first `extract`s it (content flows as data, `source_trust` stamped),
then issues the page-suggested evaluate, and is denied identically to a
direct request with the driver never reached (`gate_b.rs:387-443`).
No pattern-matching on content anywhere in the evaluate path ✓.

## 3. Evaluate-without-grant — Closed

Denied before driver contact, audited as a real store row (test queries
`list_audit` and asserts the `session.act.evaluate` deny row exists,
`gate_b.rs:374-382`), ActionLog row written for the denied action
(`:379-383`). Error shape is the typed `authz_scope_missing` with a
fixed message naming the missing scope (`lib.rs:1444-1445,180`) — no
stack, SQL, or grant internals leak.

## 4. Multi-principal isolation and caps — Partially closed

Isolation is not-found everywhere it must be: `load_owned` uses
`get_session_scoped` (`lib.rs:977-987`), close/read paths the same
(`:1133-1140`), and the contract test asserts act *and* close by a
foreign principal both surface `NotFound` with the owner unaffected
(`gate_b.rs:565-613`). No existence oracle between principals of the
same class.

Caps are the weak leg: concurrent-session cap is enforced per-principal
at create (`lib.rs:810-824`, default 8, owner uncapped) — correct
isolation, but the *process* has no aggregate session/browser-process
bound and `list_live_sessions` counts DB rows (stale rows from a crashed
process count against the cap until expiry — self-DoS, not cross-DoS).
**The pages cap is recorded but never enforced at act time:**
`budget.pages` is persisted (`:882-885`) and only `budget.minutes` is
checked per act (`:1022-1031`); `touch_session` accumulates
`pages_used` with no comparison anywhere. `ttl_and_caps_enforced`
asserts only that caps were *recorded* (`gate_b.rs:666-698`) — its name
overpromises. TTLs (idle auto-resume audit, hard expiry closes the
driver) are enforced ✓. Severity Medium-Low (budgets are the T5
runaway-agent control; minute cap + idle/hard TTLs bound wall-clock,
pages bound is the gap). Fix: enforce `pages_used >= budget.pages`
in `act()` before dispatch, rename/extend the test to assert denial.

## 5. Recording → script: secret hygiene — Partially closed

The durable trail is clean: `redact_value` replaces fill text/values
(incl. env var names) with `<redacted>` and evaluate scripts with their
SHA-256 before hashing *or* storage (`lib.rs:1984-2042,1248-1269`);
ActionLog and audit detail carry only the redacted payload — **no raw
secret value reaches either store on this path**. Export emits
fill/type/evaluate/fill_credential as recorded gaps, never invented
steps (`script.rs:291-340`) ✓. Script *execution* re-checks grants per
action (script steps go through the same `act()` path; header states
this, `script.rs:15-18`): a script naming `evaluate` or credential
fills gets exactly the caller’s live grants — no one-shot-baked
authority, no owner-run exception in code. CLI `session run` executes
as the local owner principal (`nyx-cli:2386-2390`) — owner-run local
scripts are the documented model (§10 `env:use` note), acceptable.

The flaws are in the *exporter’s output text*, not the store:
(a) `script_to_yaml` serialises most steps as inline flow JSON
(`script.rs:212-240`) — sound for plain actions, but combined with
(b) **the YAML parser accepts block scalars (`|`) and plain scalars
verbatim** (`parse_block` mapping arm), a *hand-authored* script can
carry raw literal secrets that lint only rejects when the CSS selector
contains the substring `password` (`script.rs:160-175`). That is
caller-own-machine behaviour for hand-authored scripts. For *recorded*
exports the boundary holds structurally: `fill`, `type`, `evaluate`,
and `fill_credential` rows become comment gaps and never steps
(`script.rs:291-340`), and `script_to_yaml` serialises only the
gap-free steps — so exported YAML cannot contain values or script
bodies. **Verified clean.** Remaining item: the lint’s password check
is substring-on-CSS only — a text-target/type-action fill to a password
field via non-CSS target passes lint and lands redacted in the log
(runtime still executes the literal the *caller* supplied). Low:
document that script lint is a foot-gun guard, not a secrecy boundary;
the secrecy boundary (redact-before-store) holds.

## 6. FR-21 `cdp_endpoint` attach — Partially closed, acceptable as residual

Enforcement is real: `session:cdp` required first (`lib.rs:831-832`),
exact-match operator allow-list (`NYX_SESSION_CDP_ALLOWLIST`,
`nyx-server:3057-3066`, cli same), off-loopback requires `wss://`
(`:852-856`), loopback attach owner-only (`:847-851`), fail-closed
audit *before* driver build (`:857-872`). The residual is structural
and honestly documented in code (`attach_cdp_endpoint` doc,
`nyx-render:1596-1603`): attached traffic bypasses the filtering proxy
entirely — Nyx pre-checks (SSRF/robots) still gate Nyx-*initiated*
navigations, but subresources, redirects, workers, and the endpoint
operator’s own traffic are outside Nyx policy, and `capabilities()`
reports `navigate && proxy_alive()` with `proxy_task=None` ⇒
`proxy_alive()==false` ⇒ **the attached runtime claims
`navigate=false`** (`nyx-render:2300-2306,2338`) while `attach_*`
constructs it with `navigate:true` stored — surfaces reading
`capabilities()` get the honest dynamic answer, but `navigate()`’s own
gate allows `attached_external` through (`:2338`) regardless. Inconsistent
but fail-visible. Severity: **Medium as a standing residual, Low as
shipped** — the allow-list is empty by default (attach impossible until
the operator opts in per exact endpoint string), the grant+audit makes
every use attributable, and the endpoint is operator-chosen trusted
infrastructure under T12’s model. Wiring attach live with an empty
default allow-list is proportionate; do **not** broaden defaults or
claim proxy equivalence for attached sessions. No unwiring required.

## 7. Render adapter surface (select/text/aria)

Resolution assist runs fixed, Nyx-authored JS strings in page context
(`nyx-render:3074-3118` dump, `:3256-3371` ref/text/aria re-walks) with
caller strings interpolated only via `{:?}` debug-escaping
(`const needle = {text:?}`) — a hostile page cannot influence the
*script text*; it can only influence what the script finds (which is
the point of resolution). Trusted-input dispatch (CDP click/type)
remains the mutation path — no synthetic `.click()` shortcut. Ref
fingerprints are `sha256(tag|role|name|path)` (dump `:3134-3143`) —
deterministic and content-independent (text excluded, so text edits
don’t stale refs; structural moves do). Collision window: identical
(tag,role,name,path) twins are indistinguishable — first match wins
(`:3238-3251`); a page mutating between dump and act gets `StaleRef`
typed failure, never silent retarget to a differently-fingerprinted
element. Staleness window between fresh-dump fingerprint check and the
re-walk is real but consequence-bounded to clicking a same-fingerprint
twin on a mutating page — agent-visible, page-hostile already controls
the page. Acceptable; `data-nyx-ref-hit` attribute residue on the page
is cosmetic. No finding beyond noting dump JS reads `innerText`/
attributes into the dump (agent-visible page data, `source_trust`
stamped upstream) ✓.

## 8. Attribution (R9) and regressions — Closed

Session-created snapshots store `session_id` + `principal_id`
(`put_snapshot_attributed`, `lib.rs:1805-1815,1878-1882`); scoped reads
join on either job attribution *or* `s.principal_id = pid`
(`nyx-store:4067-4082,4115`), and `snapshot_attribution_…` proves
creator-visible / foreign-invisible with row-value assertions
(`gate_b.rs:641-662`). No new invisibility class: sync-scrape snapshots
remain owner-only exactly as accepted in Phase 2. Dep-direction:
`nyx-render → nyx-iface` is the sanctioned §8.1 edge (lint green at
`90db4e0`). Factory-less hosts return honest 503
`configuration_required` on every session route (`nyx-server:600-606`,
`:637-644`, `:675-682`; MCP `nyx-mcp:1628-1635` region) and
`mcp_surface.rs` was updated to assert that behaviour rather than
deleted (session entries at `:391-396`, still asserted as 503 on the
factory-less harness). `answer`/`search` remain advertised 503 stubs.
Phase 2 corpus scoping SQL is additive (OR-branch for principal
attribution) — foreign-principal invisibility preserved.

## 9. Final statement and residual list

**YES — session-wiring Gate B passes; `session_*` stays wired live into
Batch 2.** The three conditions are implemented before/independently of
wiring (commits `b09893a` before `9af30a0`), with mechanism-level tests
that inject real failure and real revocation rather than asserting
absence of crashes.

Before Batch 2 *widens* credential/profile power (entry conditions for
those classes, not for Batch 2 entry itself):

1. Enforce `budget.pages` at act time (§4) and extend `ttl_and_caps_enforced`
   to assert denial, not recording.
2. Make denied-action audit fail-closed like allows (§1b), or record the
   deliberate asymmetry in architecture §2.2’s implementation note.

Accepted residuals carried into Batch 2:

- CDP-attached traffic outside the Nyx proxy (empty allow-list default;
  grant+audit proportionate; never claim equivalence).
- Pages-cap enforcement gap and per-process aggregate session bound;
  sync-scrape owner-only invisibility; dataset metadata store-wide.
- ActionLog append best-effort for approved evaluates (audit row still
  precedes execution); cross-process audit-file rotation race;
  audit-append failures on ordinary classes fail-visible per R4.
- Exported-script lint is a foot-gun guard (CSS-substring password
  check), not a secrecy boundary — redact-before-store is the boundary
  and it holds.
- Ref-fingerprint twin ambiguity on mutating pages (typed `StaleRef`,
  never silent retarget).
- Phase 1/2 carried residuals unchanged (UDP containment,
  plaintext webhook secrets, wal-perms window, Studio CSP inline).
