# Phase 4 Batch 0 delta security review — P4R-1 visibility, F-9, item-9 settle, P4R-3 pins, P4R-2, comparator

- **HEAD reviewed:** `bf001bd3106b9a5065fdd94cf49436c6339de75c`
- **Date:** 1 January 2027. Read-only review; this report is the only
  file written. No edits/commits/cargo; `gh` read-only.
- **CI verified via `gh`:** Rust success `53083211002@bf001bd` ✓ ·
  store-contract success `53080656446@1677668` ✓ (PG+SeaweedFS leg;
  log confirms `snapshot_origins_scoped_visibility_and_url` and
  `llm_settle_upward_exact_counters_and_ledger` both `… ok` on
  Postgres) · throughput comparator `53079261257@453d2dd` ✓
  (artefact downloaded and spot-checked, §6) · soak smoke
  `52889274653@4850b01` success (non-evidence, §5).
- **Normative:** `PHASE4.md` Batch 0 status/completion record
  (`:916-1095`), P4R-1/2/3 rows (`:131-152`), Flag F-9 (`:841-858`);
  `architecture.md` §1.1–1.3 (`:151-237`), §2.6 (`:707-712`);
  Batch 6 security delta §5 (the R9(i) gap this batch closes).

## Verdicts per item

| Item | Verdict |
|---|---|
| 1. P4R-1 visibility change | **Closed** (Low residuals) |
| 2. Flag F-9 disposition | **Closed** — recommendation §2 |
| 3. Item-9 settle fix | **Closed** (Low process residual) |
| 4. P4R-3 pins (1,2,3,4,5,6,8) | **Closed** |
| 5. P4R-2 drained-mean harness | **Closed** |
| 6. Comparator honesty | **Closed** |
| 7. Regressions / schema v11 | **Closed** (Low residual) |

**FINAL: YES — Batch 0 security sign-off; Batch 1 entry (cluster
design gate) clears.** Both gate items are fully closed, not
partial: the P4R-1 foreign-not-found tests genuinely assert at
store-row and job level, and the item-9 settle fix is exact,
ledger-backed, and exhaustion-tested. F-9 is dispositioned below
as a docs alignment, not a security divergence requiring rework.

---

## 1. P4R-1 visibility change (`63329dc`) — Closed

Shape as shipped: schema v11 `snapshot_origins(snapshot_id,
principal_id, url, created_at)`, PK `(principal_id, snapshot_id,
url)`, both backends (`nyx-store/src/lib.rs:1337-1345`,
`pg.rs:474-482`); `execute_scrape` writes via
`put_snapshot_with_origin(…, opts.creator_principal_id, Some(url), …)`
(`nyx-jobs/src/scrape.rs:286-295`); scoped queries gain an origins
clause beside pages/dataset/`principal_id` clauses
(`lib.rs:4684,4728`; `pg.rs:1887,1917`).

**(a) Attribution forgery — none found.** The creator id comes
only from the authenticated `Principal` struct at the two sync
surfaces: REST `Some(principal.id.clone())`
(`nyx-server/src/lib.rs:2038`) and MCP (`nyx-mcp/src/lib.rs:1255`),
where `principal` is the auth-resolved caller. `ScrapeRequest`
carries no principal field (`nyx-iface/src/lib.rs:142ff`), and
`ScrapeExecutionOptions.creator_principal_id` is an internal
non-wire field defaulting `None` (`scrape.rs:203-219`). The CLI
path uses `execute_scrape_no_store` with defaults
(`nyx-cli/src/lib.rs:217-223`) — unchanged owner-only behaviour.
No surface accepts a principal id from request/scope data.

**(b) URL-oracle — none found in product paths.** Scoped URL
resolution checks the caller's own origins first, then pages rows,
and an unscoped (owner/operator) fallback only for `None` callers
(`lib.rs:5187-5220`; `pg.rs:1827-1860`) — a scoped caller never
receives another principal's origin URL. Every product caller is
pre-scoped: `answer` URL walk iterates
`list_recent_snapshots_scoped` (`answer.rs:482-485`), id path
checks `snapshot_visible_to` before body/URL use (`:507-519`),
recall iterates the scoped list (`recall.rs:161`), MCP
`snapshot://` list+read are scope-re-checked
(`nyx-mcp/src/lib.rs:2682-2689,2736-2755`, generic not-found).
Foreign gets indistinguishable `NotFound` by URL and by id
(`answer.rs:493-497,511-513`); error strings echo only the
caller's own supplied URL/id. Tests genuinely assert this:
`sync_scrape_visible_to_creator_by_url_and_id_foreign_not_found`
(real loopback scrape → creator by URL+id+recall with origin URL;
foreign not-found both paths, empty recall, fake provider calls
stay 2 — zero foreign spend; owner regression) and
`sync_scrape_without_creator_stays_owner_only` (agent not-found,
0 calls; owner resolves). Store-level: contract
`snapshot_origins_scoped_visibility_and_url`
(`contract.rs:993-1100`) asserts creator visible/listed/URL,
foreign invisible/unlisted/`None`, same-bytes second principal
keeps per-principal URL, unattributed stays owner-only — and ran
**ok on Postgres** in `53080656446` (log-verified), so PG parity
is executed, not just compiled.

**(c) Requested vs final URL — Low, own-scope only.** The origin
records the requested `url` param (`scrape.rs:293`) although
`outcome.final_url` is available (`:305,353`). A creator who
scrapes `X` redirecting to `Y` attributes `Y`'s bytes to `X` **in
their own corpus only** — no cross-principal effect, no SSRF
change (fetches still revalidate per hop). Consequences are
provenance honesty, not disclosure: answer-by-final-URL misses
(fail-closed), and citations label redirected content with the
requested URL. Docs are honest about the choice ("creating
principal + requested URL", `PHASE4.md:942-943`). Residual (i).

**(d) Legacy owner-only fallback — unchanged, no widening.**
v11 DDL is `CREATE TABLE IF NOT EXISTS` + migration row only
(`lib.rs:1337-1345,1871-1882`); there is **no backfill insert**
anywhere (the sole origins insert is `put_snapshot_with_origin`,
`lib.rs:4836`/`pg.rs:1983`). Pre-v11 snapshots have no origin row
and no stamp change, so they remain reachable only via the
pre-existing clauses — owner/unscoped as before. Asserted by the
unattributed contract leg (`contract.rs:1084-1099`), the jobs
owner-only test above, and the SQLite `v10 → v11` upgrade test
(`v4_platform.rs:491-542`, exact `[1..=11]`, idempotent re-init).

**(e) PG parity — spot-check clean.** Every SQLite leg has its PG
mirror: schema v11 + mark (`pg.rs:474-482,796-802`), scoped list
and visibility origins clauses (`:1887,1917`), `snapshot_url_scoped`
(`:1827-1860`), `put_snapshot_with_origin` with
`ON CONFLICT … DO NOTHING` matching SQLite `INSERT OR IGNORE`
(`:1972-1991`). Contract harness runs identical tests on both
backends by env switch, and the PG run is green (§header). No
missed PG leg found.

*Low residual:* `snapshot_url_scoped`'s pages-row fallback is
unscoped (`lib.rs:5205-5207`) — safe today because all callers
pre-scope, but the doc claim "never returns another principal's
origin URL" should not be misread as "safe to call as an
authorization check". Future callers must visibility-check first,
as current ones do.

## 2. Flag F-9 (`PHASE4.md:841-858`) — disposition recommendation

**Recommendation to the chief: accept the shipped model; amend
`architecture.md` §1.2 at the Batch 1 gate; do not block Batch 1
on it.** Reasoning:

- **No `principal_id` stamp (divergence i): benign, arguably
  preferable.** Visibility rides the origins clause, which is
  per-(principal, snapshot, URL) — strictly more precise than a
  single stamp on a content-addressed shared row. A stamp would
  add a second attribution channel with first-writer-wins
  interactions (session path already stamps via
  `put_snapshot_attributed`, `lib.rs:4772-4802`, `ON CONFLICT DO
  NOTHING`); the origins model cannot steal or lose attribution.
  The one scenario §2.6 (`architecture.md:707-712`) wants the
  stamp for — a worker writing a snapshot a sync scrape already
  attributed — does not need it: worker writes are job-attributed
  via pages/`submitted_by`, which already scopes visibility.
- **Requested-URL-only matching (divergence ii): fail-closed,
  Low provenance cost** (§1c). §1.2's `requested OR final` is a
  usability improvement, not a security requirement.
- **Batch 1 composition:** frontier workers execute **crawl jobs**,
  whose attribution already flows through jobs/pages — they never
  needed the sync origins table. Origins compose cleanly for the
  coordinator-side sync surfaces workers don't touch. The §1.2
  frontend-stamp model would not represent cluster scrapes any
  better; the job model already does.
- **Cheap follow-ons for the Batch 1 gate to decide explicitly**
  (not Batch 0 rework): record `final_url` beside `url` at the
  next schema touch (citation honesty), and align §1.2/§2.6
  naming + wording to `snapshot_origins`. Naming
  (`snapshot_urls` vs `snapshot_origins`) is cosmetic.

## 3. Item-9 settle fix (`453d2dd`) — Closed

Semantics as implemented (`llm_extract.rs:100-148`): on
`provider_error`, if call 1 completed (`done.usage` present —
preserved by the extract rung, `nyx-extract/src/lib.rs:2622-2634`,
pinned by `llm_rung_repair_provider_error_preserves_call1_usage`),
settle call-1 exactly: reported → `settle_llm_budget(reserved,
reported_total)` (adjusts by `actual − reserved`,
`nyx-auth/src/lib.rs:622-637`); unreported → settle with `None`
is a no-op leaving the reservation as floor (`:629-631`); either
way one `llm-extract` ledger row is recorded (`:116-130`) and the
audit detail stamps `settled_call1_usage` + `calls` (`:137-142`).
Only call-1 failure (`usage: None`) releases (`:132-135`).

Attack results: **no double-settle** — the error branch returns
`Err(Provider)` (`:147`) and the success settle (`:149-168`) is
unreachable on that path; exactly one reservation exists per
invocation. **No bypass by crafted repair failures** — repeated
repair errors each settle the completed call they actually made
(reported exact, or estimate floor when unreported — the
over-record direction); under-recording would require the
provider to under-report its own usage, which is the pre-existing
trust point of all reported-usage paths. The errored repair call
contributes no tokens/calls in Nyx accounting (its provider-side
billing is outside Nyx's ledger by design, as documented).
**Asserts are exact, not ranges:** reported test pins counters
1/50, ledger 40+10=50 reported, and 1-call-cap exhaustion with
provider calls frozen at 2 (`answer.rs:1039-1106`); unreported
pins floor == `estimated_tokens`, ledger `reported=false`,
`total=None` (`:1113-1166`).

**Pin-first transparency (Low process residual):** the pre-fix pin
commit `4ec87b0` never produced an observed semantic red — its
first CI run failed at compile (check-runs at that SHA: lint/test/
msrv failures; `PHASE4.md:1048-1052` disclosed this honestly).
Acceptable here, narrowly: the pre-fix code released the
reservation **unconditionally** on any `provider_error`
(`git show 453d2dd` base), so the pin's failure pre-fix was
deterministically code-traceable, not probabilistic; the pin was
committed before the fix and is green at HEAD with exact asserts.
Observed-red remains the stronger standard for future
security-relevant fixes and should be required where the red is
not code-provable. This does not hold the sign-off.

## 4. P4R-3 pins — Closed

Spot-checked load-bearing assertions (all green in
`53083211002@bf001bd`):

- **Item 1 redirect wire** (`http_contract.rs:166-207`): real
  loopback stubs on *different hosts* (127.0.0.1 → 127.0.0.2),
  typed `Transport` denial, and zero requests counted at the
  target via channel + settle window. Genuine wire test.
- **Item 2 transport egress** (REST `batch7_rest.rs:298-358`;
  MCP `mcp_surface.rs:542-592`): real axum router and rmcp pair
  dispatch (not service re-calls); typed `authz_scope_missing`,
  provider counter **0**, deny audit row attributed to the agent
  principal with `llm:egress` detail on both transports.
- **Item 3 refusal exact-⅓** (`answer.rs:977-1029`): boundary is
  constructed exactly (1 matched of 3 deduped query tokens;
  floor `matched*3 < len` at `answer.rs:578`); at-floor answers
  with 1 provider call, just-below (1/4) refuses `REFUSAL_TEXT`
  with calls frozen. Token counting honest (page token
  `bravocharlie` ≠ query `bravo`,`charlie` by construction).
- **Item 4 settle-upward** (`contract.rs:905-965`): exact
  counters (1/170, then 2/250), exact ledger row, exact cap
  headroom (100 denied, 80 fits at 250 cap) — numbers, not
  ranges; green on PG in `53080656446`. Note it drives store
  primitives directly; the auth wrapper arithmetic is traced at
  `nyx-auth/src/lib.rs:634` and wrapper-level exactness is covered
  by item 9's jobs tests.
- **Item 5 ticket failing-sink** (`live_view.rs:1049-1090`):
  mint path really audits **before** minting
  (`nyx-session/src/lib.rs:2476-2487` — sink failure ⇒
  `AuditUnavailable`, nothing inserted); test asserts no
  ticket-issue row at all and a recovered-sink issue then works.
- **Item 6 second-socket holder** (`live_view_ws.rs:574-626`):
  real listener, two principals/tickets/sessions; B-on-A refused
  generic 4401 with no session id in the reason, A's stream
  continues (frame_id advances), B's ticket unburned by the
  binding mismatch and opens B's own session. Semantics sound
  and consistent with Batch 5 consume rules. Same-principal
  idempotent restart unchanged (`PHASE4.md:1088-1090`) —
  acceptable carried residual, recorded.
- **Item 8 halved confidence** (`nyx-extract/src/lib.rs:3916-3970`):
  single-template 0.95 unhalved vs mixed exactly 0.475 (±1e-9),
  most-common selector wins. Exact as claimed.

## 5. P4R-2 harness (`4850b01`) — Closed

Drain poll retains **five consecutive** drained samples
(count ≤ baseline+2, 5 s cadence, 60 s deadline) and judges
descendant-RSS growth on the drained-only mean vs **baseline +
512 MiB unchanged** (`session_soak.rs` const `:60-66` region;
verdict field `descendant_rss_n`/`drained_samples` recorded).
Never-drains path is honest: zero drained with a baseline adds an
"unverifiable" fail reason and `growth=None`, never a silent pass
on a contaminated final row (unit-pinned). Workload rows are
hardcoded `drained: false`. Smoke `52889274653` is labelled
non-evidence in workflow/results and `PHASE4.md:982-989`; the
scored Phase 3 campaign `52652834231` artefacts are historical
files this harness change cannot alter — no recomputation needed
or claimed. No budget loosened anywhere in the diff.

## 6. Comparator honesty (`53079261257`) — Closed

Artefact (`nyxbench-throughput-exit-53079261257`) independently
checked: median **159.615… → 159.62 pps**, reps 160.45/159.62/
158.38, windows 551.5/553.5/557.4 s (corpus exhausted inside the
nominal 600 s in every rep), store phase total 7,464,162 ms —
all matching `PHASE4.md:1054-1072` exactly. Caveats are recorded
both places: shared CI runner (`methodology.md`: "Shared CI
runners are noisy… median-of-3"; `PHASE4.md:1069-1070,1093-1095`)
and exhaustion windows. No laboratory-constant wording.

## 7. Regressions — Closed

Schema: fresh SQLite asserts exact `[1..=11]` + `snapshot_origins`
present (`contract.rs:691-723`); PG asserts max=11
(`:724-739`); SQLite v10→v11 upgrade asserted (§1d). **PG
v10→v11 dedicated upgrade fixture absent** (`PHASE4.md:1090-1092`)
— Low: PG v11 DDL is idempotent `CREATE IF NOT EXISTS` fresh-
applied green in store-contract, and Batch 1/2 cluster migration
tooling will exercise upgrades as a matter of course; recorded
residual, not a Batch 1-entry blocker. Pins intact (rmcp
`=3.13.0`, chromiumoxide `=0.9.1`, object_store `=0.14.2`;
`Cargo.toml:59,77,92`). Dep-direction green in Rust `53083211002`.
`453d2dd` lock harvest contains **no new crates/versions** — only
`nyx-llm` dev-dependency edges for the surface tests and a
`tokio-tungstenite` dedup spelling (`git show 453d2dd --
Cargo.lock`); gen clean at HEAD confirms no API surprise.
`research-docs/` and `docs/planning/` untouched in
`8d39c4c..HEAD`.

## Accepted residuals (tight list)

Carried unchanged: R1/R4/R5/R8/R11 (per `PHASE4.md` §Flags/rows),
P4R-3.7 Studio pixel-change (Batch 5, untouched here), item-6
same-principal concurrent sockets idempotent-by-design (§4).
New/sharpened by this review:

- **(i)** Origin URL is requested-only (§1c): redirected content
  is labelled with the requested URL in the creator's own corpus;
  answer-by-final-URL misses. Own-scope provenance, Low. Recorder
  fix candidate at Batch 1 gate (F-9 follow-on, §2).
- **(ii)** `snapshot_url_scoped` pages fallback is unscoped (§1):
  safe at all current callers (pre-scoped), must never be used as
  an authorization check by future callers.
- **(iii)** Item-9 pin-first evidence was code-traced, not
  observed-red (§3): acceptable for this provable case; require
  observed-red where a future security fix's red is not
  deterministic from the diff.
- **(iv)** No dedicated PG v10→v11 upgrade fixture (§7): Low;
  fresh-apply PG proven, SQLite upgrade proven.
- **(v)** F-9 docs alignment owed at Batch 1 gate (§2):
  `architecture.md` §1.2/§2.6 to be amended to the shipped
  origins model (recommendation: accept shipped; optional
  `final_url` column at next schema touch).

**FINAL: YES — security sign-off for Phase 4 Batch 0; Batch 1
entry clears.** P4R-1 and item-9, the two gate items, are Closed
on genuine exact tests (foreign not-found at store+job level on
both backends; settle exact counters/ledger/exhaustion). F-9
disposition: accept the shipped `snapshot_origins` model as
security-equivalent, amend §1.2 wording at the Batch 1 design
gate, decide `final_url` recording there — no Batch 0 rework
required.
