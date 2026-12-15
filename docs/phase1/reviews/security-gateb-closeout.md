# Gate B security sign-off review — render wiring, budgets, profiles, actions, UDP residual

- **HEAD reviewed:** `748ef074a720bd8c6b4419a4b5ac59923121ddcc`
- **Commits in scope:** `4b9f432..c4263c5` (Batch D Gate B wiring + legs),
  `7bf72d3`, `32004b0` (WebRTC switch attempts), `01ade7e`/`222e404`
  (WSL2 CI only — no render-code change; noted, no finding).
- **Date:** 15 December 2026. Read-only (no edits, no cargo; `gh` reads only).
  Run `49433042170` status/log inspected via `gh`.
- **Files:** `crates/nyx-render/src/lib.rs` (2938 lines),
  `crates/nyx-cli/src/lib.rs`, `crates/nyx-cli/src/main.rs`,
  `crates/nyx-fetch/src/lib.rs` (`check_robots`, L868-912),
  `docs/phase1/spike-s3-inventory.md` (Gate B L304-390), `PHASE1.md`
  criterion 5 (L32-34, L56-61), `.github/workflows/s3-spike.yml`.
- **Prior:** `security-gatea-closeout.md` six wiring items; spec
  `security-and-compliance.md` §3/§10, roadmap criterion 5
  (“Render-path SSRF adversarial pack green (subresource/redirect/worker/
  WebSocket vectors)”, PHASE1.md L32-34).

## Verdicts per wiring item

| # | Item | Verdict |
|---|---|---|
| 1 | Audit persistence | **Partially closed** — mandatory constructors, file sink, refusal events all landed; rotation/fallback accounting flaws remain (§1) |
| 2 | Grants | **Partially closed** — exact library matching + CLI flag flow correct; CLI conversion widens to any-port/both-schemes, and library scope is per-launch, not per-navigation (§2) |
| 3 | Robots | **Closed** for the specified main-navigation scope; redirect/action-initiated navigations are an explicitly stated boundary (§3) |
| 4 | Deadlines/budgets/accounting | **Partially closed** — counting pump in both directions works; 30s deadline covers only the load leg, budget-exceeded surfacing is inconsistent (§4) |
| 5 | Profiles | **Partially closed** — `profiles=false` honest, per-launch isolation real; ephemeral cleanup races browser shutdown and is best-effort only (§5) |
| 6 | Actions | **Closed** — implementations safe within caller-intent threat model; `input`/`screenshot` claims match spike legs; trait defaults honest (§6) |
| 7 | UDP residual (M-K) | **Open containment, accept-with-documentation for Phase 1** (§7) |
| 8 | Sandbox-on CI / M-I gate | **Partially closed** — environment finding correctly recorded; rationale for non-promotion sound *if* the UDP leg is split out (§8) |

**Final security position on Phase 1 exit (criterion 5): accept the UDP
residual with documentation; do not block exit on it.** The criterion as
literally scoped (subresource/redirect/worker/WebSocket vectors) is green on
the evidence; UDP/WebRTC is an explicitly recorded, measured residual to be
routed to Phase 2 containment. The conditions and the required exit-record
wording are in §7. Everything else Gates-B-blocking is either closed above
or a listed partial with a small, named fix.

---

## 1. Audit persistence

What landed, verified: every launch constructor requires `PolicyAudit`
(`lib.rs:641-679,1194`); `discarding_audit` is `#[doc(hidden)]` + “TEST-ONLY”
(`:217-224`) and a repo-wide grep finds **no production caller** — CLI uses
`file_audit_sink` with a bounded fallback (`nyx-cli/src/lib.rs:298-305`);
the only in-crate uses are `unlaunched()` (`:1093`, can make no decisions)
and tests. `SandboxDisabled` is a distinct event (`:183-185,1199-1201`),
emitted before proxy bind so even a failed launch is recorded. Navigate
refusals now each emit exactly one audit decision — scheme, capability,
proxy-down, page budget, SSRF pre-check, robots deny, robots *bypass*
(`RobotsBypass(reason)`, `:1517`), deadline, byte-budget (`:1429-1592`) —
closing the Gate-A closeout’s refusal-event gap.

Findings (all audit-integrity, none enforcement):

- **F-B1 (Medium-Low) Rotation under failure is lossy and miscounts.**
  `record()` holds the mutex across rotate+write (`:404-419`), so
  intra-process rotation is race-free. But `rotate_locked` ignores rename
  failure (`let _ = …`, `:369`), then reopens the *same* over-cap file with
  `append` and resets tracked `size = 0` (`:370-378`) — disk use then grows
  untracked until another tracked 10MiB accrues, and the rename failure is
  never counted in `dropped`. Conversely an open failure counts once in
  `rotate_locked` (`:380`) and again for the current record (`:416-418`).
  Fix: count rename failure, and on rename failure keep the old file/size
  (or drop records) rather than resetting size.
- **F-B2 (Low-Medium) Partial lines and cross-process interleaving.**
  Each record is two `write_all`s (line, then `\n`, `:410`); a failure
  between them (or a crash) leaves an unterminated partial line that the
  next record appends onto. Worse, rotation/locking is process-local: two
  concurrent CLI renders share `<state>/render-audit.jsonl` with only
  `O_APPEND`; interleaved two-syscall writes corrupt lines, and one
  process’s rename invalidates the other’s fd/size accounting. Parallel
  agent-driven scrapes make this reachable, not theoretical. Fix: single
  `write_all` of `line+\n`, and either a file lock or per-process files.
- **F-B3 (Medium-Low) CLI fallback is substantively discarding.**
  When `file_audit_sink` fails to open, CLI falls back to
  `bounded_recording_audit(1024)` and *drops the log handle*
  (`nyx-cli/src/lib.rs:301-304`): the callback retains the log internally
  but no caller can ever read it, it is not wired into
  `audit_dropped_counter` (counter only wired when the file sink exists,
  `:327`, so `stats().audit_dropped` reports 0 while evictions occur), and
  at process exit it simply vanishes. The fallback is **not silent in the
  result** — `render_reason` carries “audit file unavailable, bounded
  in-memory audit used” (`:354-355`), surfaced on stderr in default mode
  (`main.rs:317-334,403-405`) — but that sentence describes a sink nobody
  can inspect. Honest options: fail the render when the audit file cannot
  open (preferred), or retain the log and expose its dropped count.
- **F-B4 (Low) Audit content quality.** `Allow` lines record only
  `{"decision":"allow"}` (`lib.rs:391`) — no host/scheme/port/grant-reason,
  so the file cannot reconstruct *what* was allowed or *under which grant*
  (§10 audit-stamp purpose). Deny lines embed host via classifier reasons;
  `RobotsBypass` records the operator reason but not the attestation
  (`:1511-1517`). Bounded ring itself is accurate (evictions counted
  exactly, `:270-277`, capacity 0 ⇒ all dropped+counted); its consumer is
  responsible for wiring the counter (`:485-487` documents this).
- No `fsync` per record: acceptable (unbuffered writes survive process
  crash; only power-loss tail is at risk) — stated for the record.

## 2. Grants — exact matching, CLI flow, scope honesty

- Library matching is exact as specified: `RenderGrant::allows`
  (scheme case-insensitive, normalised host, exact port or explicit
  `None`=any, blank reason ⇒ false) `lib.rs:451-458`; synthesized fetch
  grants are filtered to the exact tuple first (`:550-557`), so
  always-denied classes still beat grants in the shared classifier.
  Re-evaluation per proxied connection is by construction (grants cloned
  into the proxy task, `proxy_policy_decision` per connection `:792`).
- CLI flow: `--allow-private-host` requires non-blank
  `--allow-private-reason`, `--override-robots` requires `--reason` +
  `--robots-attestation`, misuse exits 2 (`main.rs:249-295`). The same
  `Vec<PrivateHostGrant>` is passed to both paths by the *caller*
  (`scrape_url` → HTTP fetch unchanged; render conversion
  `nyx-cli/src/lib.rs:309-321`). **No automatic leak either way**: render
  grants are a local conversion copy; fetch never sees `RenderGrant`s.
  One widening to note: the conversion mints **both schemes × any port**
  (`port: None`, `:313-318`) because the CLI flag syntax has no
  scheme/port (matching the api-spec CLI shape). An operator naming a
  private host thereby authorises any port on it from rendered pages —
  acceptable owner intent, but it should be stated where the flag is
  documented, and a future `host:port` syntax should narrow it. **Low.**
- Scope honesty: grants are **per-launch** (`RenderPolicy` docstring
  “Runtime policy bundle for one launched browser”, `:461-464`; grants are
  cloned into the proxy at launch). “Re-evaluated per navigation” means
  re-*checked*, not re-*minted*. The CLI launches a fresh runtime per
  scrape (`nyx-cli/src/lib.rs:336`), so CLI scope is effectively per-job;
  a library caller reusing one runtime across navigations/principals
  shares grants, robots cache, counters, and profile. That boundary is
  documented in code; the inventory’s shorthand (L310) should not be read
  as per-navigation minting. M-E remains **partially** open on exactly
  this point (§6).

## 3. Robots

- Main-navigation pre-check implemented as specified: after SSRF pre-check,
  before page close (`lib.rs:1500-1553`); complete override ⇒
  `RobotsBypass` audit per navigation; disallow ⇒ audit + typed
  `RenderError::RobotsDisallowed` (CLI maps it to `robots_disallow`/exit 4,
  `nyx-cli/src/lib.rs:95-97,115-116`). Subresource boundary is stated in
  code (`RenderPolicy:472-475`: proxy classifies subresources by SSRF only).
- Failure semantics genuinely inherit the fetch path because the same
  `nyx_fetch::check_robots` → `fetch_robots` runs
  (`nyx-fetch/src/lib.rs:868-912,740-856`): 401/403 disallow-all
  (`:845-847`), other 4xx allow, 429/5xx/transport short-negative-cache.
  One mapping wart (Low): a robots *timeout* surfaces from `check_robots`
  as `FetchError::Timeout` and is re-wrapped as `NavigationFailed`
  (`lib.rs:1542-1551`), so CLI codes it `http_error` not `timeout`.
- Boundaries to record (Low, documentation-level): browser **redirects**
  are SSRF-checked at the proxy but not robots-rechecked — a redirect to a
  robots-disallowed path loads; `click()`-initiated navigations likewise
  bypass the pre-check (they are caller/session actions, not scrapes).
  For a crawler-driven render these should be stated as known limits, as
  the inventory’s M-H line now implies.

## 4. Deadlines, budgets, accounting

- **Deadline scope (Medium-Low honesty gap).** `navigation_timeout`
  (default 30s, `:477-496`) wraps only the load future — old-page close +
  `new_page` + `goto` (`:1555-1581`). It does **not** cover the SSRF
  pre-check DNS (own 5s cap, `:570-590`), the robots pre-check (its own
  deadline set to the same 30s, `:1519-1532` — a second budget, not a
  shared one), or the CLI’s post-navigate settle (own 5s,
  `:1355-1384`). Worst-case render scrape ≈ 5 + 30 + 30 + 5s ≈ 70s against
  a nominal “30s navigation deadline” (inventory L313). Bounded, but not
  the advertised bound: either share one deadline across pre-checks+load
  or rename the knob to `load_timeout`. On timeout the load future is
  cancelled with its page handle dropped unclosed (target may linger in
  the browser until close) — minor leak, noted.
- **Byte budget (mechanism correct, surfacing inconsistent).**
  The counting pump (`:880-964`) counts both directions (initial
  CONNECT-response/forward bytes counted at `:898-929`, pump chunks at
  `:944-958`, 8KiB buffers), checks *after* counting but *before*
  writing the crossing chunk, and tears the tunnel down on trip — so
  overshoot is one chunk per direction per tunnel plus chunks already
  read by concurrent tunnels: bounded by tunnel-count × 8KiB, not
  “far past budget”. New connections are denied once
  `total >= max_bytes` (`:624-637`, audited). Two accuracy flaws:
  (a) tripping mid-load usually surfaces as `NavigationFailed` from
  `goto`, not the documented `BudgetExceeded` — that translation only
  fires if `goto` returned `Ok` (`:1586-1593`), and the flag is cleared at
  every navigation start (`:1461-1463`), so CLI exit/code mapping
  (`budget_exceeded`/4 vs `http_error`/3) is path-dependent;
  (b) the request *head* itself (≤16KiB/connection) is never counted, and
  `connections` counts budget-denied attempts too (`:623` before the
  check). `stats()` (`:1313-1326`) is otherwise faithful — pages =
  successful gotos only (`:1585`), which is also the `max_pages`
  enforcement point (`:1452-1460`, checked pre-navigation; CLI sets 1).
- No per-connection concurrency bound was added (JoinSet tasks are spawned
  per accepted connection, `:1011-1013`); the byte budget and 5s/10s
  per-phase timeouts are the only resource governors. Acceptable for
  Phase 1 CLI use; a server surface needs a connection cap (Gate B list).

## 5. Profiles

- `profiles` capability stays **false** — verified: launch sets only
  navigate/input/screenshot (`lib.rs:1294-1299`); localStorage persistence
  is proven (inventory L327-328, test `:2756-2810` records PASS/UNPROVEN
  honestly), cookie persistence unprobed, and the flag bundles both.
  Correct conservatism.
- Per-launch isolation is real (separate browser process + unique
  `user_data_dir` per launch, dedicated builder field `:1252-1268`;
  persistent dir ⇒ never cleaned `:1255-1256`). Within one runtime,
  navigations share cookies/storage — session semantics, as documented.
- **Cleanup race (Low-Medium).** Ephemeral removal happens in `Drop`
  (`:1059-1076`): it spawns `remove_dir_all` on a runtime handle while the
  `Browser` field has not yet dropped (custom `Drop` runs first), so
  removal races a still-running/closing Chromium (lock files typically
  make it fail; result is discarded with `let _ =`). In the one-shot CLI
  path (`runtime` dropped at end of `render_scrape`,
  `nyx-cli/src/lib.rs:336-392`, no `close()` call) the spawned cleanup
  task may never run before process exit. Net effect: ephemeral profile
  dirs — with cookies/storage — can accumulate under `$TMPDIR`.
  Fix: `close()` should stop the browser, then remove the dir
  synchronously (async fn context exists there, `:1337-1348`), and
  `Drop` should be the backstop, not the mechanism. Also `close()`
  leaves `proxy_task` running until drop (harmless, loopback).

## 6. Actions

- Implementations (`lib.rs:1600-1684`) use chromiumoxide element APIs:
  `find_element` + CDP trusted-input `click`/`type_str`, polling
  `find_element` for `wait_for`, `ScreenshotParams::default` for PNG.
  Selectors/text are caller-supplied intent (the session principal’s own
  actions); a selector is a `querySelector` string — malformed selectors
  error, they cannot eval. Text goes through trusted-input events, not
  JS. The threat-model boundary is therefore the *surface* authorising
  session actions for a principal (future MCP/session wiring must gate
  `fill` of credential fields as a credential power, §10) — the render
  crate correctly treats selector/text as trusted caller input, and page
  content has no path to author them through this API. `wait_for`’s
  caller `Duration` is uncapped (caller’s own runtime); screenshot size
  is viewport-bounded by Chromium defaults.
- Claims match evidence: test asserts `input && screenshot`
  (`lib.rs:2312`) and exercises all four legs against counters/value/
  delayed-element/PNG magic (`:2713-2754`); inventory cites runs
  49431458593/49432366189/49433042170 (L337-339). One nuance: `input`/
  `screenshot` claims are **not** proxy-health-gated in `capabilities()`
  (`:1410-1417` gates only `navigate`) — with the proxy dead, input on a
  loaded page still works (click-triggered navigations then fail closed
  at the dead proxy). Acceptable, worth a comment.
- Trait defaults (`:97-131`) fail honestly with `UnsupportedCapability`
  for any non-implementing adapter. ✓

## 7. UDP residual — position and feasibility

**Documentation accuracy: good.** The inventory’s final disposition
(L344-373) records Chromium-source research (no master WebRTC-disable
switch/feature in the Dec 2026 databases surveyed), the three switch sets
tried with packet counts (6 / 6 / 6 against a baseline-1 sanity count in
the counting-UDP leg, `lib.rs:2817-2878`), cmdline verification, and the
exact guarantee boundary (“TCP/HTTP(S)/WebSocket containment … WebRTC UDP
egress is NOT contained”, L370-373; echoed in code `lib.rs:1035-1038`).
Two precision notes for the record: the measured destination is a
*loopback* STUN listener — whether the IP-handling policies contain
non-loopback (private/public) STUN destinations is unmeasured, and the
docs should not be read as proving the converse either; and the current
launch keeps the full `WebRtc*` family list (`lib.rs:1235`) that the
inventory itself describes as “present, harmless” (L367-368) — fine, plus
the duplicate-`--disable-features` question from Gate A closeout §2
remains formally open. Neither changes the disposition.

**Position: accept-with-documentation for Phase 1 exit; not a criterion-5
blocker.** Criterion 5 as written (PHASE1.md L32-34) enumerates
subresource/redirect/worker/WebSocket vectors — all green on this
evidence, with SW/popup/iframe/hostname legs also passing in
49433042170. WebRTC is not in that enumeration, nor in *sec* §8’s vector
list (L106). The broader *sec* L46 phrase (“all traffic traverses the
proxy”) is the only text UDP arguably violates, and the honest remedy is
an explicit exit-record decision, not silent assertion: record criterion 5
as **met on its enumerated vectors, with UDP/WebRTC egress as a named
accepted residual** (operator warning: hostile pages can emit direct UDP
— STUN-class packet egress and local-candidate disclosure; no TCP/HTTP
reach to private services is implied). If the owners instead read L46
literally, criterion 5 must stay “Partial” (its current PHASE1.md status,
L56) until containment lands — that is an arbitration choice, and this
review’s recommendation is the former, because the residual’s
exploitability (bounded UDP packet emission, no pinned-TCP bypass, no
metadata-service reach) is categorically below the TCP SSRF class
criterion 5 exists to exclude. Note the spike *should* stay red on this
leg intentionally (hard assert, L372-369 inventory) — but see §8 on
splitting it so the red doesn’t mask the pack.

**Feasibility (one paragraph).** A SOCKS5 UDP relay is *not* a viable
containment for Chrome WebRTC: Chrome’s `--proxy-server=socks5://` carries
TCP via SOCKS5 CONNECT, but ICE gathering uses its own UDP sockets and
Chrome does not route them through SOCKS5 UDP ASSOCIATE (that path exists
in other engines, not Chromium’s WebRTC stack), and a TURN relay only
helps peers that *choose* our TURN server — a hostile page naming its own
STUN server still gathers srflx candidates directly, which is exactly the
egress that matters. The robust containment is process/network
namespacing: run the browser in a Linux network namespace (or equivalent
firewall policy: macOS `sandbox-exec` network rules, Windows WFP) whose
only egress is loopback to the filtering proxy, dropping all direct UDP —
strong, but platform-specific and a deployment project in itself.
Between “switches” (measured insufficient), “namespace” (works, heavy),
and “accept” (documented residual), SOCKS5-relay is the one option that
should *not* be scheduled: it would consume Phase-2 effort without
containing the measured vector. Recommendation: accept for Phase 1 as
above; Phase 2 = namespace/firewall containment on Linux first, with the
counting-UDP leg (re-pointed at a non-loopback private STUN target) as
its acceptance test.

## 8. Sandbox-on CI, M-I gate promotion, CLI env gate

- **Sandbox-on attempt:** workflow step runs `sandbox_on_launch_smoke`
  (`lib.rs:2910-2935`) with `continue-on-error: true`, `if: always()`
  (`s3-spike.yml:56-67`); inventory records exit 101 / zygote FATAL as an
  environment finding (L333-335). Rationale sound: GH container runners
  cannot sandbox Chromium; the step is evidence, not a gate. But no CI
  cell anywhere proves the sandbox-*on* launch works — M-F’s cell remains
  genuinely open (a non-container self-hosted runner or a local-dev
  recorded run would close it).
- **M-I non-promotion: sound for now, with a structural fix recommended.**
  Promoting today’s single-test cell to a required PR gate would block
  every PR on the by-design-red UDP leg. However, bundling has a cost:
  in run 49433042170 the job failed at the UDP assert (`lib.rs:2874-2878`),
  so everything after it in the same test (proxy-death segment) did not
  execute in that dispatch, and a red weekly cell becomes ambiguous noise.
  Split the counting-UDP leg into its own ignored test: promote the main
  adversarial pack (55s-ish legs) to a required render-touching gate, keep
  UDP as a separately-tracked, expected-red signal. That is the credible
  path to M-I closure.
- **CLI env gate:** `NYX_CHROMIUM_NO_SANDBOX=1` is read only in
  `render_scrape` (`nyx-cli/src/lib.rs:332`) → `LaunchConfig.no_sandbox`
  → `SandboxDisabled` audit event through the file sink (`:1199-1200`
  precedes launch, so even failed launches record it). Only whoever
  controls the process environment can set it; no remote principal path
  exists. Acceptable Phase-1 operator boundary, *provided* the audit file
  sink is the one installed (fallback case F-B3 loses the event).
  `nyx doctor` still does not report sandbox state (M-F leftover).

## Final statement

Gate B wiring is landed and, with the partials scoped above (audit
rotation/fallback accounting, per-launch grant scope, deadline wording,
profile cleanup race), **security-signable for Phase 1 exit on criterion 5
with the UDP residual explicitly accepted and documented** as in §7.
The remaining items are small, named fixes — single-write audit lines +
rotation-failure counting, fail-closed audit-open, `close()`-driven
profile removal, shared navigation deadline, UDP-leg test split — none of
which reopens the TCP containment this sign-off rests on. Fix the two
stale “ALL egress” comments (`lib.rs:103-105` and `:701-705`) at the
same time, and no documentation will claim more containment than the
proxy delivers.
