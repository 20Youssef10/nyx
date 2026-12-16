# Phase 2 delta sign-off review — five must-fixes verification

- **HEAD reviewed:** `c00d2babd7741f7716180e57457d24fe8a3a7838`
- **Delta range:** `22f4f2d..c00d2ba` (implicit-owner gate, corpus scoping,
  budget reservation, audit trail, webhook/DB hardening, export + Studio folds).
- **Date:** 16 December 2026. Read-only (`gh` run status/log reads only;
  PG contract run `49704891945` verified green, job `nyx-store contract` ✓).
- **Prior:** `security-phase2-closeout.md` must-fix list (items 1–5 there,
  referenced below as MF-1…MF-5).

## Verdicts per must-fix

| # | Must-fix | Verdict |
|---|---|---|
| MF-1 | Implicit-owner gate | **Closed** (one Low residual, §1) |
| MF-2 | Corpus scoping (recall/resources/items/artifact) | **Closed** for content; two documented residuals accepted (§2) |
| MF-3 | Budget reservation + claim recheck | **Partially closed** — mechanism closed, estimate integrity residual (§3) |
| MF-4 | Audit completeness + elicitation hardening | **Partially closed** — paths landed; append-failure swallowing + stdio authn gap (§4) |
| MF-5 | Webhook delivery parity + DB perms | **Closed** (wal-window residual, documented secret tradeoff unchanged) (§5) |
| — | Export unescape-scan fold | **Closed** (§6) |
| — | Studio CSP fold | **Closed** with documented `unsafe-inline` residual (§6) |
| — | Consumed gate-state growth | **Open residual (Low)** — unbounded per-process set (§4) |

**Final statement: security sign-off for Phase 2 exit — YES**, with
criterion 1 recorded UNMET-pending-real-user (owner D4; a product-evidence
criterion, not a security blocker) and the residual list in §7 explicitly
accepted. No new blocker was found in the delta; every residual below is
bounded, documented, and either fail-closed or operator-boundary.

---

## 1. MF-1 — Implicit-owner gate: Closed

Three independent halves now have to agree before headerless ⇒ owner:

- `authenticate()` requires `allow_implicit_owner && !forwarded_present &&
  host_header_loopback` (`nyx-server/src/lib.rs:617`); forwarded detection
  covers `Forwarded`/`X-Forwarded-*` case-insensitively (`:547-552`);
  `is_loopback_host` does exact parse (no prefix matching — the old
  `localhost.evil` class is gone, `:556-575,2706-2719`).
- `implicit_owner_peer_gate` middleware on the whole merged router
  (`:2487-2516,2609-2614`) refuses non-loopback peers for headerless
  non-public requests; production serving populates `ConnectInfo`
  (`into_make_service_with_connect_info`, serve_state) ✓.
- Bearer mode is unaffected: a presented key authenticates (and audits)
  regardless of forwarded headers/peer (`:590-610`), so bearer-behind-
  proxy — the documented pattern — still works. Invalid bearer values
  never fall through to implicit owner (valid-UTF8 path returns error,
  `:594-599`).

Residuals, both Low: (a) the peer gate keys on
`contains_key(AUTHORIZATION)` (`:2493-2496`) while `authenticate` keys on
a *UTF-8* value (`to_str()`, `:590-593`) — a non-UTF8 Authorization
header skips the peer gate and falls through to the implicit check
(forwarded/Host checks still apply, and under a real loopback bind a
remote peer cannot connect at all; exploitable only in library-embedded
states with `allow_implicit_owner=true` on a non-loopback bind).
One-line fix: mirror the `to_str().is_some()` predicate in the gate.
(b) Peer-`None` (in-process oneshot embedding) passes the peer gate by
design and is honestly documented (“trusted-local by construction”,
`:2484-2486`) — the embedder already holds the process, so this is an
acceptable, stated boundary, not a hole.

## 2. MF-2 — Corpus scoping: Closed for content

- Recall: `recall_scope` maps owner→unscoped, anyone else→own
  `submitted_by` (`nyx-jobs/src/recall.rs:20-28`); items and the
  snapshot sweep both go through scoped store queries
  (`list_dataset_items_page_scoped` SQL join on `jobs.submitted_by`,
  `nyx-store:2291-2334` and PG twin `pg.rs:1351-1390`;
  `list_recent_snapshots_scoped` EXISTS-join, `nyx-store:3799-3834`).
  REST + MCP both pass the caller scope. PG/SQLite parity is by
  construction (same query shape, `$n` binds) — the live PG contract run
  is green.
- MCP resources: `dataset` scope required — list returns empty without
  it, read returns `RESOURCE_NOT_FOUND` without it or when
  `snapshot_visible_to` fails (`nyx-mcp:2284-2291,2338-2360`) — no
  existence leak for foreign snapshots ✓. Artifact download: identical
  404 for non-submitter (`nyx-server:1765-1772`) ✓. Dataset items:
  scoped page query (`:1553-1558`) ✓.
- **Residuals claimed by backend — judged acceptable boundaries:**
  (i) *Sync-scrape snapshots are owner-visible only*
  (`recall.rs:12-13`; scoped SQL reaches snapshots only via
  `pages`/`dataset_items` job joins). This fails *closed* — a
  non-owner principal cannot recall even its own sync scrapes. That is
  an availability deviation from §4.3’s own-corpus wording, not a leak;
  it does not violate the rule’s security intent. Acceptable for
  Phase 2; stamp `submitted_by` at sync-scrape snapshot creation later.
  (ii) *Dataset entity metadata* (list/get: names, counts, existence)
  remains readable by any `dataset`-scoped principal
  (`nyx-server:1455-1464,1484-1490`). Content is protected; metadata
  exposure (names/counts) is the documented cost of having no dataset
  owner column. Acceptable Phase-2 boundary — recommend an owner column
  in the multi-tenancy work, and the exit record should name it.

## 3. MF-3 — Budget reservation: Partially closed

Mechanism is genuinely atomic on both backends: SQLite conditional
upsert under the write lock (`nyx-store:2935-2974`), PG single-statement
`INSERT…SELECT…ON CONFLICT DO UPDATE…WHERE` (`pg.rs:2503-2531` — live
contract run `49704891945` green, verified). Lifecycle coverage:

- Submit: check → reserve → enqueue; enqueue error and idempotent
  replay both release the hold (`nyx-jobs:260-314`) ✓.
- Completion reconciles delta (actual − estimate); failure releases;
  cancel releases estimated hold (`:362-375,491-555`) ✓.
- Claim-time recheck in the worker (revoked / over-budget ⇒ fail +
  audit `job.claim_reject` + release, never executes) (`:428-488,589-620`) ✓;
  scheduler tick mirrors it at fire time with its own reservation and
  replay release (`:949-1035`) ✓; `grant_fetch` refuses revoked
  principals (`:458-466` region) ✓.
- Residuals (Medium-Low, accepted with eyes open): **estimates remain
  principal-declared** — `estimate_from_spec` reads top-level
  `max_pages` or defaults 1 page / 1 request (`:186-193`); nested
  `CrawlSpec.max_pages`, batch URL counts, etc. are not derived, so a
  capped principal can still under-reserve and overshoot until
  completion reconcile (usage rows can exceed cap retroactively; the
  next submit is then denied). Claim recheck (`check_budget(…,0,0)`)
  only stops already-over-cap queued jobs. Sync paths remain
  check-then-record with a concurrency-sized race window (bounded by
  in-flight count, 1 page each). Reservation/release `record_usage`
  failures are swallowed (`let _ =`, e.g. `:497-502`) — a lost release
  leaks hold until UTC midnight (fail-closed direction), a lost
  reconcile undercounts (fail-open); both need persistent DB failure.
  **Judgement:** acceptable for Phase 2 exit — the catastrophic
  concurrent-submit bypass is closed; estimate integrity (derive from
  actual spec shapes / require `max_pages` from capped principals) is
  the named follow-up, tracked in §7.

## 4. MF-4 — Audit: Partially closed

Landed and verified: `authn.success` on REST + HTTP-MCP (via server
`authenticate`, bearer and implicit-owner branches,
`nyx-server:599-633`); `authz.scope_deny` in REST `authorize`
(`:645-663`), MCP gate (`nyx-mcp:655-668`), and post-hoc for plain MCP
handlers (`:2244-2265`, Debug-shape inspection — fragile but
fail-visible); elicitation deny-reasons audited for
capability/seal/tamper/mismatch/expiry/replay/malformed
(`:681,735,773,782,787,799,808,815`); targeted summaries in the form
(`gate_target_summary`, `:571-593`); `GateState` 5-minute expiry +
single-use consumption (`:516-521,727-802`); CLI render audit:
explicit `NYX_RENDER_AUDIT_FILE` fails closed, default path degrades to a
*retained* bounded ring with wired dropped counter, stderr warning, and
honest `render_reason` incl. dropped count (`nyx-cli:251-293,320-387`);
file rotation rewritten — single `write_all`, rename-failure keeps
old file/size, open-failure counts exactly once
(`nyx-render:386-472`); structured `Allow{scheme,host,port,grant}`
events now reconstruct what was allowed under which grant
(`nyx-render:182-197,616-633`).

Residuals: (a) **DB audit-append failures are swallowed** at most call
sites (`let _ = …audit(…)` — gate decisions, scope denies, job events):
audit loss is fail-open and silent; correlated with DB distress, so
Low-Medium — recommend at minimum a counter/log line on append failure
for elicitation-approve and grant decisions. (b) Stdio MCP principal
resolution at startup emits no `authn.success` (HTTP MCP does, via
middleware) — Low. (c) **Consumed-state growth:** `consumed_gate_states`
is an ever-growing `HashSet` of SHA-256 hex keys (`nyx-mcp:82,793-797`),
never pruned; growth is one small entry per consumed approval and
requires a gate-scoped principal looping round-trips (audit rows grow
faster elsewhere), so Low — fix is trivial: store expiry alongside and
prune opportunistically, since entries are only replay-relevant for
300s. (d) Cross-process audit-file rotation race remains (single-write
mitigates line interleaving; two processes rotating one file can split
lines across files) — Low. (e) Rename-persistent-failure leaves the
audit file appending past cap (retries each record; no dropped count) —
Low.

## 5. MF-5 — Webhook delivery + DB perms: Closed

- Transport re-asserts `https` at delivery (`webhooks.rs:81-88`), pins
  **all** classified addresses via `resolve_to_addrs` (`:116-128`), and
  peer-verifies fail-closed: peer ∉ validated set or unavailable ⇒
  error (`:138-155`) — fetch-path parity ✓. Redirects still unfollowed.
- DB files: `harden_sqlite_file_perms` chmods DB + `-wal`/`-shm` to
  0600 at connect, after materialising the file (`nyx-store:928-945,
  1000-1007`). Residual as briefed: the `-wal`/`-shm` created *after*
  that moment by SQLite inherit default modes until the next connect
  re-hardens — a bounded local-read window on multi-user hosts,
  acceptable Phase-2 residual (contents at rest in the main DB file are
  0600 from creation; recommend also hardening the state directory).
- Plaintext webhook secret at rest: unchanged, documented tradeoff
  (`webhooks.rs:12-18`); HMAC generation/retry semantics unchanged and
  correct. Accepted as dispositioned in Phase 1 closeout.

## 6. Spot-check folds

- **Export scan:** triple coverage — raw, `unescape_jsonish` decoded
  (incl. surrogate pairs), and exact re-serialisation
  (`export.rs:127-235`); per-export random temp *directory* with
  `create_new(true)` file creation (`:265-270,317,400`) kills the
  predictable-path/symlink class. Residual: whole temp file is read into
  memory before blob write (`:282-283`) — Low.
- **Studio CSP:** present and correct in substance —
  `nosniff` everywhere; CSP `default-src 'self'`, `object-src 'none'`,
  `base-uri 'self'`, `frame-ancestors 'self'`, `connect-src 'self'`
  (`nyx-server:2660-2671` region, `studio_response`). The
  `'unsafe-inline'` script/style carve-out for the theme bootstrap is
  documented in-code as a recorded residual; extracting it to a hashed
  asset would let the inline allowances go. `form-action` unset (Low).
- **CLI render grants narrowed** (beyond the brief): `render_grants_for_target`
  mints exact `(scheme, host, Some(port))` for the scrape target only
  (`nyx-cli:482-500` + tests), closing the Gate-B any-port widening on
  the CLI path. Library `RenderGrant.port=None` remains available to
  embedders by explicit choice.

## 7. Final statement and accepted residual list

**Security sign-off for Phase 2 exit: YES**, with criterion 1 recorded
UNMET-pending-real-user per owner D4 (product criterion; no security
finding depends on it) and the Phase-1 UDP residual carried as accepted
documentation. The five prior must-fixes are closed or closed-enough:
MF-1, MF-2, MF-5 closed; MF-3/MF-4 partially closed with the residuals
below explicitly accepted rather than silently carried.

Residuals accepted at sign-off (all bounded, none reopens a must-fix):

1. Budget estimates remain principal-declared (`max_pages` or 1;
   sync-path check/record race) — overshoot is retroactively recorded
   and subsequent submits denied; estimate-integrity derivation is the
   follow-up.
2. Audit append failures are swallowed (`let _ =`) at most sites;
   stdio startup authn unaudited; cross-process audit rotation race;
   rename-persistence disk-growth edge.
3. Consumed gate-state set grows unboundedly per process (privileged-
   principal-only pressure, ~100 B/approval).
4. Implicit-owner edges: non-UTF8 `Authorization` skips the peer gate
   (forwarded/Host checks still apply; unreachable on a real loopback
   bind); peer-`None` in-process embedding is trusted-local by
   documented construction.
5. Corpus boundaries: sync-scrape snapshots owner-visible only
   (fail-closed invisibility for their creators); dataset entity
   metadata readable by any `dataset`-scoped principal.
6. DB `-wal`/`-shm` permission window until reconnect; plaintext
   webhook secrets at rest (documented tradeoff); S3/PG TLS remains
   operator-configured (no `sslmode`/http-endpoint enforcement added
   this delta).
7. Export whole-file memory read; Studio CSP `unsafe-inline` bootstrap
   residual; elicitation summary/audit otherwise complete.

No other blocker to declaring Phase 2 exit was found in this delta.
