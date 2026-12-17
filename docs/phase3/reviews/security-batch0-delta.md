# Phase 3 Batch 0 delta security review — R2 estimator, R4 audit visibility, spike honesty

- **HEAD reviewed:** `a64fc4a5698cdc204c4cbb7e49a8edc2e11f8e95`
- **Commits:** `b53bc7d` (R2), `0cd0958` (R4), `a8f6e5b` (harness),
  `9351742` (pre-registration), `483d484` (Batch 0 close-out).
- **Date:** 17 December 2026. Read-only (`gh` status/log reads only).
  Rust CI `50026732758` ✓ and store-contract (PG) `50024313890` ✓ verified.
- **Normative:** `docs/phase3/PHASE3.md` Batch 0 (L217-258, status L647-771),
  R2/R4 rows (L128-130), `architecture.md` §7 (L1200-1305),
  `security-and-compliance.md` §10/T5.

## Verdicts

| Item | Verdict |
|---|---|
| 1. R2 estimator + sync reservation | **Partially closed** — pages dimension (the resource bound) is sound; requests dimension remains nominal (§1) |
| 2. R4 audit visibility | **Partially closed** — no silent swallows remain; stdio + rotation residuals (§2) |
| 3. Regression (Phase 2 budgets/PG) | **Closed** (§3) |
| 4. Spike honesty (R1/R12, non-claims, flags) | **Closed** (§4) |
| 5. Harness attack surface | **Partially closed (Low)** — no production callers; wrapper env-guard edge (§5) |

**Final statement: YES — R2/R4 sign-off clears Batch 1 entry.** The
session-wiring Gate B conditions (persistent audit for session ops,
per-session/per-navigation grants, content-never-authorises-`evaluate`)
are Batch-1-internal entry conditions per PHASE3.md R3 (L129) and the
Batch 1 section (L274-288); I agree they are out of this delta review's
scope and remain merge-blockers inside Batch 1, not Batch 0 regressions.
Accepted residual list is in §6 — everything left is documented,
fail-closed or request-accounting-only, and none of it reopens a
Batch 0 gate.

---

## 1. R2 estimator — attacked, holds for pages

`estimate_from_spec(op, spec)` (`nyx-jobs/src/lib.rs:226-278`) verified
line by line against the engine it mirrors:

- **Floor:** distinct seeds (crawl) / distinct URLs (batch) via
  `HashSet` exact-string dedup (`:233-245`), `max(…,1)` — declaring
  `max_pages:1` over N seeds reserves N (`:250,258`). Canonicalisation
  variants (case/port/tracking) count *distinct* in the estimator but
  dedup in the engine — over-reserve only, safe direction.
- **Defaults mirror the executor exactly:** absent `max_pages`=100
  (executor `unwrap_or(100)`, jobs `lib.rs:886`; driver default
  `nyx-crawl/src/driver.rs:83`), absent `depth`=3 (`:251` vs `:888`),
  declared `0` ⇒ `UNBOUNDED_ESTIMATE_PAGES = i64::MAX/4` (`:192,254`)
  matching the engine’s `0 → usize::MAX/4` (`:898-899`). For capped
  principals the huge hold fails `check_budget` (saturating add) —
  fail-closed ✓. `depth:0` ceiling = seeds (`:257`), tested.
- **Nested unwrap:** one level (`:227-232`), matching the
  `StartCrawl{spec}` surface shape and the executor’s reading level;
  double-nesting collapses to defaults (100 pages) and the executor
  then fails spec parse and settles to actuals — no under-reserve path
  found. Op is a server-set literal per route/tool, never
  attacker-chosen inside the spec.
- **Arithmetic:** no depth×seeds multiplication exists (depth is only
  `==0`-tested), caps are `min`-clamped into `i64` (`:255`), distinct
  counts are bounded by the already-size-limited request body. No
  overflow path found.
- **Over-reserve DoS:** reservation rows are per-`(principal, day)`
  (`try_reserve_usage`, both backends) — a principal can only hoard its
  *own* budget, transiently until completion reconcile. No shared pool,
  no cross-principal denial. ✓

Residual under-reserve vectors (why Partially, not Closed):

- **Requests dimension is nominal for jobs:** estimator returns
  requests = pages (`:259,264`), but completion reconcile records
  `1 − est_requests` (`nyx-jobs` completion arm) — net requests = 1 per
  job regardless of redirects/robots. Per-page fetch requests (robots
  fetch, ≤10 redirect hops) are never counted on async paths. Sync
  scrape *does* reconcile to `result.usage.requests` actuals
  (`nyx-server:855-864`) ✓; sync map cannot (below).
- **Non-frontier ops** (`_` arm `:266-276`): export/reprocess/monitor
  estimate 1 page/1 request above their seed/url floor — a monitor over
  500 targets or a 1M-item export under-reserves the *pages* dimension
  until completion settle records actuals. Bounded by completion
  recording; serverside derivation for these op shapes is the follow-up.
- **Sync failure counting:** capped holds simply stand as 1/1 on fetch
  failure even if redirects consumed more requests (scrape
  `nyx-server:830-846`); html-only extracts charge 1/1 for zero-fetch
  local work (self-DoS only). Pages stay exact everywhere on sync paths.
- **Map remainder — placement is right, severity Low:** documented at
  both accounting sites (`nyx-server:911-913`, `nyx-mcp:1248`) and in
  PHASE3.md Batch 0 status (L662-663). `MapResult` (iface) carries no
  counters, so redirect/robots requests beyond the first are uncounted
  on map only; pages exact. Acceptable documented remainder; fix is an
  internal counters return from `execute_map`, not an iface change.

Settle paths verified: completion delta-to-actuals, failure settles to
frontier actuals `(done, done+failed)` instead of refunding
(`lib.rs:665-736`), cancel settles the same way (`:443-465`),
claim-reject releases to actuals (`:540-553`), `record_delta` logs at
error instead of swallowing (`:709-720`). Scheduler-tick reservation
replay-release verified in Phase 2 delta review and unchanged here.

## 2. R4 audit visibility — no silent swallows remain

My own grep (multiline-aware, DB audit paths in server/mcp/jobs/cli/auth):
**zero** `let _ = …audit(…)` swallows remain (one doc-comment mention).
All former sites now call `audit_best_effort`; `PrincipalService::audit`
counts every failure in `audit_failures`, logs action/target/error at
error level (never `detail_json`), then propagates (`nyx-auth:549-606`).
Counter increments exactly once per failed append (single fetch_add in
`audit`, best-effort wrapper adds none) ✓. Exposure:
`/metrics` remains auth-gated (any authenticated principal, per Phase 2
spec) and emits `nyx_audit_dropped_total` from the *shared* service
instance (`nyx-server:1479-1491`; jobs/MCP hold the same `Arc`) ✓.
Stdio startup: every outcome in `mcp_principal` — TTY deny, missing,
unknown, revoked, owner-via-agent, owner success, agent success —
writes `authn.success/failure` target `mcp.stdio` before returning
(`nyx-cli:2288-2395`). A client cannot forge rows (server-side writes;
agent name is interpolated unescaped into one detail JSON — malformed
JSON at worst, bound SQL param, Low) and cannot omit them without
preventing its own startup audit (rows are written pre-serve; only a
DB-down store prevents both audit and resolution — logged+counted by
the same failure path once the store answers).

Residuals: (a) best-effort means the *operation* proceeds when the
audit append fails — visibility is logged+counted, enforcement is not
fail-closed on audit loss. For Batch 0’s stated requirement (“failure
becomes visible, never silent”, PHASE3.md R4 row) this closes the item;
consequential-class fail-closed-on-audit-failure is architecture §2.2 /
Batch 1 session-gate territory, correctly deferred. (b) Doc-comment
claim in PHASE3 status says “no silent swallow remains on DB audit
paths (grep-verified)” — confirmed for `audit_log` appends; operational
`record_event` telemetry still has ignored results in places (not the
audit log; out of R4’s scope). (c) **Rotation race:** single
`write_all` + mutex prevents intra-process interleaving
(`nyx-render:458-472`); cross-process rotation of one shared file can
misplace lines between main/archive but not corrupt enforcement.
Acceptable to carry into Batch 1: session audit volume lands in the DB
audit log, not this file sink; the file sink’s concurrent-writer case
is parallel one-shot CLI renders. Documented residual stands.

## 3. Regression check — Closed

- `b53bc7d` test diffs are **purely additive** (numstat: new test files
  104⁺/0⁻ and 118⁺/0⁻; no deletions in existing test files) — no Phase 2
  assertion was weakened or removed.
- Reservation primitive unchanged since Phase 2 (atomic upsert both
  backends); PG contract run `50024313890` green (verified via `gh`).
  The new sync/estimator logic is covered on SQLite in `rust.yml`
  (`50026732758` ✓, incl. `budget_sync` concurrent-admission and
  `budget_estimate` derivation tables). Honest scope note: the PG leg
  exercises the store reservation primitive; estimator/sync logic runs
  on SQLite in both legs by construction (services are backend-generic
  over `AnyStore`).

## 4. Spike honesty — Closed

- **R1 verdict correct.** Criteria were committed in `9351742` before
  runs (`spike-r1-netns.md:18-39`, incl. the distinct
  environment-incapable verdict). Attempt 1 diagnosed a harness env bug
  (positive control leaked=6 both attempts — counting proven);
  attempt 2 got Chrome running in-netns (DevTools line captured) but
  the host→veth CDP connection was refused (os error 111), 0/3 trials
  measurable. That is precisely the pre-registered incapable case, not
  a fail (no isolated leak was measured) and not a pass. Both attempts
  were spent and no third was run — respected, with the capable-environment
  next steps named (`spike-r1-netns.md:106-115`).
- **R12 claims proportionate.** 52 frames / 65.2s, 0.80fps explicitly
  stimulus-bound (max fps unmeasured, unclaimed), JPEG 8,452–38,396
  (mean 28,825) at 1280×800 q80, ack mean 0/max 2ms, resume after 3s
  pause (`probe-r12-screencast.md:69-96`). The ≥60-frame harness assert
  failing while the pre-registered *partial-pass* bar (sustained
  ack-flow + documented envelope, architecture §7.2) is met is mapped
  honestly, not post-hoc redefined as pass. Unmeasured legs (max fps,
  adaptivity, BiDi) unclaimed.
- **Non-claim landed:** `SECURITY.md:20-29` states the TCP-only boundary,
  `network_isolated=false`, and the environment-incapable verdict;
  `README.md:49-51` carries the same boundary. Capability flags:
  `screencast` false in default launch (field exists, never set true
  outside probe code); `network_isolated` false by default, set true
  only after a successful isolated launch (`lib.rs:1717` region) —
  i.e. the claim follows the mechanism, and the mechanism is not
  reachable from any production surface today (§5).

## 5. Harness attack surface — Low, no production reachability

- `launch_isolated_linux` is `pub` library API (Linux `cfg`), but grep
  finds **zero callers** outside `nyx-render` (tests only); CLI/server/
  MCP never invoke it, so it is dead code in shipped binaries.
  Inside it: `sudo -n` (non-interactive, fails rather than prompts) for
  the nsenter path, generated interface/netns names from pid suffix,
  wrapper script written to a per-launch temp dir with executable path
  interpolated into a quoted bash string (operator-supplied path —
  trusted input). One real edge: the wrapper’s re-entry guard is
  presence of env `NYX_IN_NS` (`lib.rs:1648-1662`) — a pre-set
  `NYX_IN_NS=1` in the launching environment would skip nsenter and run
  Chrome unisolated while the runtime then asserts
  `network_isolated = true`. Requires control of the launching
  environment (already inside the trust boundary) and the API has no
  production callers, hence Low — but fix opportunistically
  (unguessable per-launch token instead of env presence) before any
  surface wires isolated launch.
- Spike test code (`#[ignore]`d legs, `/proc` cmdline dump, counting
  listeners) is `#[cfg(test)]` — not shipped in release binaries.
  `a8f6e5b` changes are harness-only (env passthrough through sudo,
  honoring the container no-sandbox env in probe launches) with no
  production-path behaviour change.

## 6. Accepted residuals (tight list)

1. Requests-dimension accounting nominal on job paths (net 1/job at
   reconcile) and on sync-map (documented remainder); non-frontier ops
   (export/monitor) estimate 1 page. Pages dimension is sound.
2. Audit append failures are counted+logged but operations proceed
   (fail-visible, not fail-closed); stdio startup rows are best-effort;
   cross-process audit-file rotation race documented.
3. UDP containment environment-incapable; TCP-only claim stands;
   `network_isolated` false; weekly spike red-on-UDP by design.
4. Screencast envelope is stimulus-bound partial pass; flag false
   until Batch 5 lands a trait implementation against it.
5. Isolated-launch wrapper env-guard edge (`NYX_IN_NS` preset) and
   pub-but-uncalled isolated API — no production reachability today.
6. Phase 2 residuals carried unchanged (audit `Allow` attribution gaps
   in DB path, wal-perms window, plaintext webhook secrets, estimate
   arithmetic on sync failure paths) — none widened by Batch 0.

**Sign-off: R2/R4 close Batch 0 and clear Batch 1 entry.** Session-wiring
Gate B conditions remain Batch-1-internal merge blockers exactly as
PHASE3.md specifies; nothing in Batch 0 pre-empts or weakens them.
