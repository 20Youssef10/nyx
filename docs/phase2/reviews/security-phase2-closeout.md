# Final Phase 2 security review — closeout sign-off

- **HEAD reviewed:** `2f7b0032ffbf2a064d1e9e8d8d4f2ff401337e57` (all workflows green per brief)
- **Date:** 16 December 2026. Read-only review (no edits, no cargo).
- **Normative:** `security-and-compliance.md` §1 threat model (T1–T12), §3, §10
  authorisation matrix (L120-138); `api-spec.md` §4.2/§4.3 (MCP elicitation,
  recall own-corpus), §1/§8.
- **Prior:** `security-fetch-review.md`, `security-render-review.md`,
  `security-render-gatea-review.md`, `security-gatea-closeout.md`,
  `security-gateb-closeout.md` (Phase 1 UDP disposition carried forward).

## Verdict summary

| Area | Verdict |
|---|---|
| 1. nyx-auth | **Partial** — design sound; implicit-owner reach, budget overshoot, audit gaps (§1) |
| 2. REST middleware | **Partial** — per-handler gating complete, no global Host/forwarded guard (§2) |
| 3. MCP + elicitation | **Partial** — gate set matches §4.3, key sound; replay/summary/scope gaps (§3) |
| 4. Webhooks | **Partial** — HMAC/retry correct; delivery pinning weaker than fetch path (§4) |
| 5. Exports | **Partial** — quarantine atomic; detector bypassable via JSON escapes (§5) |
| 6. Reprocess/recall | **Open (spec deviation)** — recall/resources are shared-corpus, not caller-scoped (§6) |
| 7. Studio | **Partial** — no injection surface found; token-at-rest + no CSP (§7) |
| 8. Postgres/S3 config | **Partial** — credentials never printed; TLS not enforced (§8) |
| 9. Purge/gc/export-everything | **Partial** — local-owner boundary sound; erasure completeness + symlink traversal gaps (§9) |

**Explicit exit answer.** Criterion 1 recorded **UNMET-pending-real-user
(owner D4) does not block security sign-off** — it is a product-evidence
criterion, owned by the owner’s decision, and no code finding here depends
on it. Criterion-5-style residuals (Phase 1 UDP) remain accepted as
documented. **What does block a clean Phase 2 security sign-off is small
and specific:** the implicit-owner/reverse-proxy exposure (§1/§2) and the
shared-corpus recall/resources deviation (§6), plus three cheap hardening
fixes (budget reservation, audit-fallback fail-closed, webhook peer
verification). Either land those five items (all small) or record explicit
owner acceptance of the two deviations — amending the §4.3 own-corpus text
rather than silently shipping against it. With that done, this reviewer
signs Phase 2 exit. Prioritised list in §10.

---

## 1. nyx-auth

**Sound core.** Keys are `nyx_` + 32 OS-random bytes (`rand::fill`,
`nyx-auth/src/lib.rs:191-195,316`); storage is argon2id PHC (authoritative)
plus an unsalted-SHA256 lookup hash (`:21-24,331`) — sound because the key
space is 256-bit (lookup hash is not presentable as a bearer token).
`require_scope` is exact-match with owner-kind implicit pass and **no**
`admin` implication (`:247-258`, scopes `:40-103` match §10 strings exactly,
including the Batch-3 `dataset:reprocess` addition). No implicit escalation
was found in scope checking.

Findings:

- **F2-01 (High, conditional) Implicit owner is reachable beyond loopback
  intent.** `allow_implicit_owner` is a plain constructor bool
  (`nyx-server/src/lib.rs:428-432`); production derives it from a *string
  prefix* bind check (`is_loopback_bind`, `:2534-2536`, used `:2550,2560`).
  `authenticate()` then grants owner to **any headerless request**
  (`:551-557`) with no peer-address, `Host`, or forwarded-header inspection
  anywhere in the server. Two reachability paths:
  (a) the documented deployment pattern in *sec* T6 (“TLS left to reverse
  proxy”) — put a proxy in front of a loopback bind and every proxied
  remote headerless request becomes owner; the proxy’s loopback peer
  address is indistinguishable, and no code warns against this;
  (b) browser-driven attacks on a loopback listener (a malicious page
  reaching `127.0.0.1:7410`) — REST has no allowed-hosts check (only
  `/mcp` has rmcp’s, `:2406`), mitigated in modern browsers by
  Private-Network-Access/CORS preflights for *reads*, not a server-side
  control. Prefix check also accepts `localhost<arbitrary>` strings
  (operator-supplied, so self-inflicted only).
  *Fix:* refuse implicit-owner authentication when `Forwarded`/
  `X-Forwarded-*` headers are present, add a loopback `Host` allowlist for
  REST in implicit-owner mode (mirroring `/mcp`), and state in doctor/docs:
  never front implicit-owner mode with a proxy — API keys required there.
- **F2-02 (Medium) Budgets are estimate-and-trust, raceable, and
  post-hoc for jobs.** `check_budget` compares recorded usage + estimate
  (`nyx-auth:436-465`); job submit estimates pages as *spec-declared*
  `max_pages` or 1 (`nyx-jobs/src/lib.rs:244-249`) — a batch/crawl
  submission omitting `max_pages` estimates 1 page regardless of actual
  URLs, usage is recorded only at completion (`:371-373`), concurrent
  submits all pass the same pre-check (no reservation), and nothing stops
  a running job at the cap. A budgeted agent principal can thus overshoot
  its daily cap arbitrarily with one submission (T5’s runaway-agent case).
  Sync scrapes check/record per request (`nyx-server:714,740` etc.) with
  only a narrow concurrency race. *Fix:* derive estimates from actual URL
  counts / required `max_pages`, reserve at submit (record estimate,
  reconcile at completion), re-check at claim time.
- **F2-03 (Medium-Low) Revocation immediacy gaps.** Fresh per-request
  authentication on REST/HTTP-MCP is immediate ✓. But: (a) async jobs
  captured at submit still execute after revocation — `grant_fetch`
  re-derives scopes from the store yet never checks `revoked`
  (`nyx-jobs:448-457`); (b) stdio MCP principal is a startup snapshot
  (`nyx-cli/src/lib.rs:2229-2265` resolution; `principal_from_ctx` clone,
  `nyx-mcp:219-222`) never re-checked, so a revoked agent keeps its
  session until restart; (c) implicit owner: `bootstrap_owner` returns an
  existing record without checking `revoked` (`nyx-auth:275-278`) and
  `require_scope` passes owner-kind regardless — revoking “owner” via the
  API is a no-op in effect (owner-as-root is the documented model, *sec*
  L27-29, but the revoke endpoint should not silently succeed).
- **F2-04 (Low-Medium) Timing/audit remnants.** Unknown-key dummy argon2
  derivation (`:363-374`, fixed salt, default params) roughly equalises
  unknown vs wrong-key cost; revoked keys pay full verify then a distinct
  `Revoked` error (401 either way at REST, `nyx-jobs/src/scrape.rs:128`) —
  acceptable. Gaps: successful authentications are not audited; scope
  denies are not audited at any layer (`require_scope` failures in
  `authorize()` `nyx-server:561-569`, job submit `nyx-jobs:243,249`, MCP
  gate `:600-608` return errors with no audit row — authenticate *failures*
  are audited inside `nyx-auth:371-399`, successes/denies-by-scope are
  not); `create_principal` audit detail omits the granted scopes (`:343`);
  scope strings in create requests are unvalidated (typos fail closed —
  harmless, but silent misconfiguration). Auth audit rows for unknown keys
  use actor `""` — permitted by schema (no FK, `nyx-store:738-746`) ✓.
- **F2-05 (Low) Owner bootstrap race:** `bootstrap_owner` check-then-create
  (`:275-295`) can race two concurrent first calls into a duplicate-key
  store error on the loser — availability wart on first loopback request
  burst, not security.

## 2. REST auth middleware

- **Coverage complete per-handler:** every `/v1` route authorises with its
  §10 scope (`nyx-server:2417-2459` route table; `authorize` calls at
  `:691,764,808,1021,1069,1103,1162,1360,1392,1447,1650,1772,1842,1887,
  1964,2031,2065,2121,2175,2205,2244,2272,2300,2343`), `/metrics` and
  `/openapi.json` require any authenticated principal (`:1260-1295`),
  `/healthz` is unauthenticated and returns only status/service/version
  (`:222-228`) ✓ per spec.
- **401-vs-404 existence leak (Low/Info):** auth is per-handler, not a
  global middleware, so unauthenticated probes distinguish known routes
  (401/403) from unknown paths (axum 404) and wrong methods (405). Route
  existence is public information (OpenAPI is itself distributed), so this
  is acceptable — but note `dataset_reprocess_submit` resolves the
  dataset *before* authorising (`:1602` before `:1616-1625`), giving
  pre-auth existence differentiation (404 vs 401) for dataset ids/names.
  Move authorise first.
- **No global Host/CORS/CSRF layer** (grep: no CORS/Host middleware in
  server) — see F2-01(b); *sec* T6 explicitly lists Host-header validation
  and CORS-denied-by-default as mitigations. For API-key (non-loopback)
  binds, browsers cannot attach the bearer key cross-origin without
  preflight failure, which bounds the web-attack surface; the loopback
  implicit-owner mode is the exposed case.
- **Error bodies:** uniform §8 envelope (`into_error_body`,
  `nyx-jobs/src/scrape.rs:175-188`) with code/status/retryable/hint; no
  stack traces. Residual leak (Low): `message` is the raw `Display` of the
  underlying error, so `Store` errors surface sqlx/SQLite text (paths,
  constraint details) and `Hash` errors surface argon2 internals to
  authenticated callers; SSE tail embeds store error text in event data
  (`nyx-server:1204-1211`). Keys/secrets never appear (hashes only in DB;
  webhook secret never serialised — `webhook_iface` excludes it, verified
  at registration handler `:1997-2002`).

## 3. MCP — stdio, HTTP, elicitation

- **Stdio resolution fail-closed ✓** (`nyx-cli/src/lib.rs:2229-2265`):
  missing `--agent` → error; unknown name → error; revoked → error;
  `--agent owner` (kind owner) refused. Caveat (Low): `create_principal`
  does not enforce unique names, and lookup-by-name then resolves an
  arbitrary row — provision unique names operationally.
- **`--as-owner` TTY guard — honest residual (Low).** Guard requires
  stdin *and* stdout `is_terminal()` (`:2236-2242`). A harness that
  allocates a pty (`script(1)`, node-pty, expect) and passes
  `--as-owner` defeats it — but any actor who can launch the binary with
  chosen flags under the owner’s OS account already has owner-equivalent
  local power (the direct CLI personality *is* owner). The guard’s real
  value is preventing pipe-launched MCP clients from silently inheriting
  owner when config passes `--as-owner`; against deliberate pty allocation
  by a compromised harness with shell access it adds nothing, and the
  threat model should say so rather than claim TTY⇒human. Spec-compliant
  as implemented.
- **HTTP `/mcp`:** principal injected only by server middleware after
  `authenticate` (`nyx-server:2371-2384` → `McpPrincipal` extension;
  handlers read it via `Parts.extensions`, `nyx-mcp:219-231`) — client
  headers cannot spoof extensions ✓; missing extension fails closed ✓.
  Allowed-hosts is hardcoded `["localhost","127.0.0.1","::1"]`
  (`nyx-server:2406`): effective DNS-rebinding protection when combined
  with the bearer/implicit-owner gate, at the cost of making remote
  `/mcp` deployments require recipe-style Host tricks — secure default,
  functional limitation to document. Implicit-owner applies here too
  (headerless loopback-mode requests become owner over MCP) — F2-01.
- **Elicitation codec key: sound.** Random 32 bytes per `McpServices`
  construction (`nyx-mcp:144-147,175-178`), shared across HTTP factory
  instances via `Arc` (`:77-79`, server `:2393-2406`), never env/default/
  predictable; restart invalidates outstanding states (fail-closed
  decline). No rotation needed within a process lifetime equivalent.
- **Elicitation gaps (chosen set otherwise exact vs §4.3):**
  gated = `principal_create/revoke` (admin), `webhook_register`,
  `dataset_export`, `dataset_reprocess`, `monitor_create`-with-webhook
  (`:513-535`) — matching the §4.3 list; session evaluate-class inert
  (Phase 3, spec-acknowledged). Gaps:
  (a) **Replay (Medium-Low):** MRTR `GateState{tool, params_hash,
  principal_id}` (`:506-511,651-655`) has no nonce, expiry, or single-use
  consumption. A captured approval (sealed state + approve response) can
  be replayed for identical params indefinitely within the process —
  violating §4.3’s “exactly once… no double budget charge” where handlers
  lack idempotency keys (principal_create mints a *second* key on replay;
  exports double-charge). The honest-client model bounds this (a
  malicious client can fabricate approvals anyway), but single-use +
  short expiry is cheap and spec’d — land it.
  (b) **Blind approval (Low-Medium):** the form summary names tool,
  principal, scope — not the target resource (which principal/dataset/
  webhook host) (`:619-622`), against §4.3’s “target resource” summary
  requirement. Add target identifiers (never secrets/page content).
  (c) **Audit holes (Low):** capability-unavailable, seal-failure, and
  tamper declines return without `audit_gate` (`:609-618,692-700,706-711`);
  only accept/deny decisions audit (`:574-587`, errors ignored via
  `let _ =`). Form schema itself is clean: flat `decision` enum + optional
  `reason`, no secret fields ✓ (`:666-673`; `ConfirmationForm` elicitable
  check `:504,712-726`).
  (d) `webhook_revoke`, `schedule_create/delete` are ungated — outside
  §4.3’s exact list; revoke is destructive-but-recoverable and schedules
  execute later under creator-grant derivation (`nyx-jobs:441-484`), so
  note as accepted scope, monitor for schedule-spec grant smuggling.

## 4. Webhooks

- **HMAC/retry correct:** HMAC-SHA256 hex, `sha256=`-prefixed header
  (`webhooks.rs:39-49,187-193`), signature computed once per hook over the
  fixed body and reused across all 5 attempts with a stable delivery id
  (`:187-236`) — retries re-sign identically, correct. Receiver-side
  constant-time compare is indeed the caller’s side (SDK helpers exist).
- **Secret at rest (Medium-Low, documented tradeoff):** plaintext in
  `webhooks.secret` plus a sha256 fingerprint column
  (`nyx-store:340-355,1146,3139-3146`; rationale `webhooks.rs:12-18`).
  *sec* §10/T11 mandate scope+HTTPS+SSRF delivery and are silent on
  at-rest secret storage, so this does not violate a normative sentence —
  but Combined with default-umask DB files (no 0600 enforcement found in
  store connect paths), any local user can read secrets and dataset
  payloads from `~/.nyx/nyx.db`; the sha256 fingerprint additionally
  enables offline brute-force of weak (≥16-char enforced at registration,
  `nyx-server:1968-1972`) secrets. Guidance/fix: create state dir+DB
  0700/0600, or encrypt the column with the vault key when it lands.
  Dead-letter payloads (7-day retention, `:35-36,263-268`) store event
  JSON (ids/metadata/URLs) — no secrets/signatures stored ✓.
- **Delivery SSRF weaker than fetch path (Medium).** Transport resolves
  once and classifies correctly (`:86-100`), redirects unfollowed
  (`:107`), registration enforces https (`:272-282`) — but: it pins only
  the *first* address via `resolve()` (`:101-108`) with **no peer-address
  verification** (fetch path verifies `remote_addr` ∈ validated set since
  Batch 1), so a pin-key miss falls back to a second, unvalidated
  resolution — the exact F-02 class, unpatched here; scheme is not
  re-asserted at delivery (`http://` stored rows would deliver plaintext
  on their parsed port while default-port fallback is 443, `:85`);
  DNS lookup has no timeout. Registered-target validation
  (`validate_webhook_target`) re-resolves at delivery time anyway, so the
  fix is small: reuse fetch’s `resolve_to_addrs(all)` + `verify_peer` +
  `https` assert in `send`.
- **`allow_private` entitlement is registration-time and permanent**
  (`nyx-server:1973` derives from scope at registration; stored on the
  row; synthesized grant reason at delivery is a fixed string,
  `webhooks.rs:91-95` — the registering principal’s reason is not carried).
  Revoking `net:private` later does not stop private deliveries. Low-Medium.

## 5. Exports

- **Quarantine is atomic where it matters:** scan-per-item during temp
  write, temp deleted before any blob write on quarantine/error
  (`export.rs:127-143,179-195`) — no partial artifact reaches the store.
  Detector scope is the four D10 patterns over URL + payload text
  (`:82-125`), false-positive-loud by design.
- **Bypasses (Medium):** (a) *JSON-escape smuggling* — payload
  `"\u006exyx_<64hex>"` contains no literal `nyx_` substring, so
  `find_secret_pattern` misses it, but export re-serialises the parsed
  value unescaped (`:243-247` → `:254`), emitting the live token;
  (b) split secrets across items/fields recombine in the exported file;
  (c) pattern set misses common classes (JWTs, `ghp_…` beyond `sk-` run
  rules partially, cloud secrets, generic `password=…`). Case variants of
  the *exact* `nyx_` token are not credential-equivalent (auth prefix is
  case-sensitive), so that class is cosmetic. Fix for (a) is one line:
  scan the *parsed* payload re-serialisation, not the raw stored text.
- **Temp file (Low-Medium):** predictable `nyx-export-{job_id}.{ext}` in
  shared `$TMPDIR` via `File::create` (follows pre-planted symlinks;
  `job_id` is returned to the submitter pre-execution) and whole-file
  `read` into memory (`:173,185-186`) — an unbounded-memory read on
  operator-scale datasets. Use `O_EXCL` temp naming + streaming blob write.
- **Artifact download (Medium, with §6):** `GET /v1/jobs/{id}/artifact`
  requires `dataset:export` scope (`nyx-server:1650-1652`) but no
  ownership — any export-scoped principal who learns a job id (job list
  is unscoped by principal, `:1034-1038`) downloads another principal’s
  export bytes (`:1690-1716`). Scope strings are the v1 ACL, but the
  pairing of unscoped job listing + unscoped artifact reads makes
  `dataset:export` the only barrier — same shared-store acceptance
  question as §6.

## 6. Reprocess / recall — the cross-principal corpus question

- **Reprocess scope check exists but is mis-ordered (Low):**
  `dataset_reprocess_submit` resolves the dataset before authorising
  (`nyx-server:1602` vs `:1616-1625`) — pre-auth existence oracle — then
  enforces `dataset:reprocess` via job submit ✓. Executor itself is
  deterministic-strategy-gated (`reprocess.rs:86-91`) ✓.
- **Recall/resources are shared-corpus (High as spec deviation,
  Medium exploitability):** `recall_text` takes no principal at all;
  `dataset=None` (both REST `:2357` and MCP paths) scans **all**
  datasets plus the 1000 most recent snapshots store-wide
  (`recall.rs:54-66,124-129`), and the module docstring concedes “schema
  has no owner column yet” (`:6-8`). That directly contradicts api-spec
  §4.3 (“caller's own snapshot/dataset corpus only”) and the REST
  handler’s own “own-corpus” docstring (`nyx-server:2323`). Any
  `dataset`-scoped agent principal can keyword-search snippets from
  every other principal’s scrapes (including private-target fetches made
  under someone else’s `net:private` grant — snippets leak fetched page
  text, labelled untrusted but still *content*). Jobs *do* carry
  `submitted_by` (`nyx-store:451,1111-1118`), so scoping recall to
  caller-submitted jobs’ items/snapshots is implementable without schema
  surgery for job-sourced corpora (sync-scrape snapshots would need the
  same attribution stamped). MCP `snapshot://` resources are worse:
  `list_resources`/`read_resource` require only *authentication* — no
  scope at all (`nyx-mcp:2131,2170`) — and return any snapshot by id.
  *Fix:* require `dataset` scope on both, and scope the corpus (above);
  or amend §4.3 + record shared-store acceptance in the exit record.
  `source_trust` labelling on hits: MCP recall hits are raw
  `RecallHit` text — labelling is the tool-result envelope’s job;
  verify at wiring (§3) that hits surface as untrusted (they do via the
  standard result shape today).

## 7. Studio

- **No injection surface found:** no `dangerouslySetInnerHTML`/
  `innerHTML` anywhere in `ui/src` (grep clean); dataset payloads render
  as `JSON.stringify` inside `<pre>{…}</pre>` (React-escaped,
  `App.tsx:507-509`); titles/URLs/monitors render as JSX text nodes.
  Page titles/payloads cannot stored-XSS the shell today.
- **Token in localStorage (`api.ts:19-36`):** long-lived, never-expiring
  bearer key readable by any future script on the origin (dependency
  compromise, browser extension, or a future feature bug). Impact today
  is bounded by the absence of an injection path; the token input itself
  round-trips through React state. EventSource path is correctly
  token-free (falls back to authenticated polling, `App.tsx:159-171`).
- **No CSP / nosniff headers:** `studio_response` sets only
  content-type/cache (`nyx-server:2488-2505`), and no security headers
  are set anywhere in the server (grep). A `Content-Security-Policy:
  default-src 'self'` + `X-Content-Type-Options: nosniff` header on `/ui`
  is a near-free win that converts any future injection into a non-
  exfiltrating one. **Low** today, **do it before exit** (two lines).

## 8. Postgres / S3 configuration

- **Doctor never prints credentials** ✓: backend described as
  `postgres+s3` labels only (`config.rs:157-169`), PG path line is
  “credentials hidden” (`nyx-cli/src/lib.rs:960-976`), remote-browser
  value hidden (`:978-981`). Store errors from ping paths could still
  surface host/db names (not passwords — sqlx redacts) to the local
  operator only.
- **TLS not enforced (Medium-Low, operator-chosen):** PG URL passes
  straight to sqlx (`PgStore::connect`, `config.rs:200-203`); nothing
  requires `sslmode=require` for non-loopback hosts, and sqlx’s default
  mode may fall back to plaintext. S3: any `http://` endpoint sets
  `with_allow_http(true)` with no loopback restriction or warning
  (`blob.rs:212-220`) — SigV4 key-ids and all blob payloads then cross
  the network in cleartext to a remote endpoint. Credentials themselves
  are env-resolved by the object_store builder and never read/logged by
  Nyx (`config.rs:14-17`, `blob.rs:130-134`) ✓; note `S3Config` derives
  `Debug` including secret fields (`blob.rs:135-152`) — redacted manual
  `Debug` is a cheap hardening so a future log line can’t leak them.
  *Fix:* require TLS (or explicit `NYX_S3_ALLOW_HTTP=1` / loopback-only
  http, and `sslmode=require` for non-loopback PG) at config load.

## 9. Store purge / gc / export --everything

- **Boundary:** purge/gc/export are CLI-local operations
  (`nyx-cli/src/lib.rs:1774,1689,1848`) — the invoking OS user is the
  owner by definition; no REST purge route exists. State that boundary
  wherever these are documented; no confused-deputy path found.
- **Purge completeness (Medium-Low vs *sec* L83 subject-erasure):**
  `purge_urls` (`nyx-store:3755-3826`) deletes pages/items/frontier rows
  for exact (pre-canonicalised) URLs, deletes snapshot rows only when
  pages+items refs reach zero, and trashes local blobs. Gaps vs the
  spec’s subject-centric promise: URL canonicalisation at the CLI
  (`nyx-cli:1783`) can *miss* stored non-canonical `url_key`s (erasure
  under-deletes silently); export artifacts and job-event payloads
  referencing the snapshot are not counted as refs (a purged snapshot
  can break — or remain embedded in — an export artifact); tombstones/
  pins are not honoured (no such columns); S3 blobs are not trashed
  (local-only, reported via `blob_backend_local` ✓). Record as known
  erasure-completeness limits.
- **GC symlink traversal (Low):** `collect_blob_files` and
  `count_files_recursive` follow symlinked directories (`path.is_dir()`
  follows links, `nyx-cli:1658-1683`) — a planted symlink cycle in the
  blobs tree loops the scan, and a symlinked `.trash/<ts>` entry points
  the retention `remove_dir_all` at an arbitrary tree. Requires local
  write access to the blobs dir (already privileged), hence Low; skip
  symlinks via `entry.file_type()` as the fix.
- **Export --everything (Low, by-design local dump):** copies datasets,
  job specs, audit rows, and raw snapshot blobs to an operator-chosen
  directory with no secret scan and default-umask permissions
  (`:1846-1982`). Webhook secrets and API keys are *not* in the dump
  (no webhooks table; keys hashed) ✓. Filename sanitisation replaces
  `/`/`\` (`:1897`) — safe against traversal, with benign collisions.

## 10. Prioritised fix list

### Must-fix before Phase 2 exit (tight)

1. **Implicit-owner guard (F2-01):** refuse implicit-owner auth when
   forwarded headers are present; loopback `Host` allowlist in
   implicit-owner mode; document “never proxy implicit-owner mode —
   keys required behind any proxy.”
2. **Corpus scoping (§6):** require `dataset` scope for MCP snapshot
   resources; scope recall to caller-attributed jobs’ items/snapshots
   (or record an explicit spec-deviation acceptance amending §4.3).
   Same treatment assessment for job/artifact/dataset reads (shared-store
   acceptance must be recorded either way).
3. **Budget integrity (F2-02):** derive estimates from actual URL counts
   (require `max_pages` for crawl/batch or count spec URLs), reserve at
   submit, re-check revoked/budget at job claim.
4. **Audit fallback fail-closed (F-B3):** render must fail (not silently
   degrade to an unreadable in-memory ring) when the audit file cannot
   open — or retain and expose the fallback log + dropped counter.
   Fix rotation counting + single-write lines in the same pass (F-B1/B2).
5. **Webhook transport parity (§4):** `https` assert at delivery,
   `resolve_to_addrs(all)` + peer verification (reuse fetch service code).

### Hardening later (Phase 2.x)

- Elicitation single-use/expiry nonce + target-resource summary + audit
  unavailable/tamper outcomes; scope-deny auditing at REST/MCP layers.
- Authn rate limiting / lockout at the server edge (argon2 cost is a
  partial brake; unauthenticated floods still burn CPU/19MiB per try).
- PG `sslmode=require` for non-loopback; S3 http only loopback or explicit
  opt-in; redacted `Debug` for `S3Config`/`BackendConfig`.
- Studio CSP/nosniff headers (trivial — do opportunistically now);
  short-lived/session tokens in place of never-expiring localStorage keys.
- Export detector: scan re-serialised payload, `O_EXCL` temp files,
  streaming blob write instead of whole-file read.
- Revocation immediacy for stdio sessions & in-flight jobs (F2-03);
  owner-revoke semantics; unique principal names.
- Purge canonical-variant matching + artifact-aware ref counting;
  GC symlink-safe traversal; DB/state-dir 0600/0700 creation.
- Redirect/action-initiated robots boundary (§3) documented in operator docs.

## Final statement

Criterion 1’s UNMET-pending-real-user status is a product-evidence matter
for the owner (D4) and **does not block security sign-off**. The
criterion-5-style residuals (UDP) remain accepted as documented in
Phase 1. Subject to the five must-fixes above — each small and localised —
**Phase 2 exit is security-signable**: the §10 scope model is faithfully
implemented with no implicit escalation found, the render containment from
Phase 1 survived wiring intact, and every remaining exposure is either
operator-boundary (loopback/env/local-CLI) or explicitly listed. Absent
those fixes, sign-off should be recorded as conditional on owner
acceptance of F2-01 and §6 in the exit record.
