# Phase 3 Batch 2 delta security review — vault, profiles, credentials

- **HEAD reviewed:** `a70c3f6e9a792dc7752f186c37deab9f68477716`
- **Commits in scope:** `1cee068..a70c3f6` (E1 `bc68539`, E2 `9298f21`,
  Item 1 `57d1077`, Item 2 `a129088`, Item 3 `259655d`,
  Item 4 `f638b40`, Item 5 `7cf223e`, fixes to `a70c3f6`).
- **Date:** 27 December 2026. Read-only review.
- **CI verified:** Rust `52072748002@54ba36e` ✓ and
  `52073990124@a70c3f6` ✓; store-contract `52073469620` ✓ (PG fresh-v8).
- **Normative:** `security-and-compliance.md` §10 (credential/profile grants),
  T4/T10/T12; `architecture.md` §3; `PHASE3.md` Batch 2 status incl. claim
  boundary and residuals (a)–(g).

## Verdicts per area

| Area | Verdict |
|---|---|
| 1. Crypto construction | **Partially closed** — core sound; KDF header unsanitised + zeroize gaps |
| 2. Unlock/identity | **Partially closed** — owner-only real; env/loopback interplay named |
| 3. Credential materialisation | **Partially closed** — lease path sound; redactor defensive-only + one bypass class |
| 4. Profiles | **Partially closed** — ACL/isolation real; recovery re-check gap |
| 5. E1/E2 entry conditions | **Closed** (E1 with charged-set note; E2 as specified) |
| 6. Crash-replay | **Partially closed** |
| 7. Surfaces + regression/R10 | **Closed** |

**FINAL: YES — Batch 2 security sign-off; Batch 3 entry clears.** The vault
construction is sound where it matters (AEAD binding, indistinguishable
failures, sealed-only at rest), the credential path never persists values,
and every residual below is bounded and mostly already documented. Two
items must land **before a Batch 3 recipe surface widens to import/code
paths** (§8 preview) — neither blocks Batch 3 entry as planned, since
recipes-at-entry are internal store rows consumed as data.

---

## 1. Crypto construction — Partially closed

Sound core, verified: Argon2id defaults 64MiB/m=65536, t=3, p=2
(`nyx-vault/src/lib.rs:204-212`) — OWASP-second-recommendation class,
params recorded in header (`:571-586`) and re-derived verbatim at unlock
(`:620-628`); XChaCha20-Poly1305 with fresh random 24-byte nonces per
seal (`:251-270`, 192-bit random ⇒ collision-safe); HKDF-SHA256 subkeys
with context strings as both HKDF info and AEAD AAD
(`secret_context`/`profile_context`, `:294-300,688-691,884-886`) —
cross-record and cross-profile transplant fails AEAD verification, and
the test genuinely plants a transplanted blob via raw store write and
asserts `SealedOpenFailed` (`vault.rs:342-363`) ✓. Rotate re-wraps the
same master under fresh salt+nonce and supersedes the header row
(`:641-657`); test proves old passphrase dead, new opens, records intact
(`vault.rs:234-270`) ✓. `unsafe_code=forbid` workspace lint applies
(`Cargo.toml:88`, crate `[lints] workspace = true`) ✓. Errors carry no
secret material; wrong-passphrase/tamper/header-tamper are one variant
and message, test-asserted (`vault.rs:129-192`) ✓.

Findings:

- **B2-01 (Medium) KDF header is attacker-writable without floors.**
  `load_header` accepts any `m/t/p` from the DB (`:539-559`) and
  `derive_kek` builds `Params::new(...)` unchecked (`:241-242`).
  Anyone with DB write access — the same boundary `chmod 0600` guards,
  but *backups/restores* and shared-PG deployments widen it — can
  downgrade a header to e.g. m=8KiB,t=1 (fast offline brute force
  against a captured wrapped key) or raise params to DoS every unlock
  (multi-GB alloc). AEAD still protects records, but the wrapped master
  is the vault. Fix: floor check at unlock (m ≥ 16384 KiB, t ≥ 2,
  p ≤ 8, plus a memory ceiling) and reject below-floor headers as
  `InvalidHeader` — distinguishable, but safe. Also the `algo` string
  is recorded but never verified at load (only magic/version/aead are)
  — pin it to `"argon2id"` in the same fix.
- **B2-02 (Low-Medium) Zeroize coverage is partial.** KEK and master
  are `Zeroizing` (`:244,600,641-633`); `lock()` drops the
  `Zeroizing<Vec>` ✓. But: passphrase `&str` parameters throughout
  (callers’ `String`s unzeroised — CLI holds passphrase in a plain
  `String`, `nyx-cli/main.rs:430-445`); `master_copy()` clones into a
  second `Zeroizing` per operation (`:531-537`) — fine, zeroised on
  drop; `subkey()` returns a **plain `Vec<u8>`** (`:285-292`), wrapped
  in `Zeroizing` at call sites (`:690,767,885,903`) ✓ but copies exist
  transiently; decrypted record plaintext `Vec<u8>` in
  `unseal_with_key` (`:272-283`) and the `String` conversion
  (`:769`) are plain allocations — the plaintext copy in
  `lease()` briefly duplicates the secret outside `Zeroizing`.
  `SecretValue`/`LeasedSecret` `Debug` is properly redacted
  (`:318-322,345-357`) ✓; `VaultError::InvalidHeader(String)` can echo
  serde parse errors (field names only, no material) — Low.
  Acceptable for v0; harden by zeroizing the unseal plaintext buffer
  before conversion.
- Rotation re-wraps the same master key (documented residual (e)) —
  a passphrase known to one holder and later rotated remains effective
  against any *captured old wrapped blob* (backup). Stated plainly in
  PHASE3 (residual (e)); fresh-master re-seal is the follow-up.

## 2. Unlock / identity — Partially closed

Owner-only management is enforced in the crate (`require_owner`,
`nyx-vault:521-529`) on set/list/delete/rotate/create/grant, with
typed `PermissionDenied`; agent test covers all five ops
(`vault.rs:273-297`) ✓. REST surface re-checks owner-kind after
`admin` scope (`nyx-server:787-804`) and every handler calls it
(`:823,874,904,942,984,1033,1062`). Locked leases deny typed and are
audited at the session layer with fixed messages (no oracle beyond
locked/unlocked, which is operator state) ✓.

Interplay finding (**Medium**, the honest residual): `vault_for_request`
unlocks per request from `NYX_VAULT_PASSPHRASE` in the *host process
env* (`nyx-server:770-785`), and `authorize_vault_owner` accepts the
**loopback implicit-owner** principal from the Phase 2 gate. So on a
loopback `serve` with the env var set (the documented deployment),
*any* local process/request that reaches the loopback listener
headerless — the exact population F2-01’s gate admits as “local” —
can manage vault secrets via REST, while agent principals with bearer
keys are typed-denied. This is consistent with the owner-is-root local
model, but it means env-unlock + loopback bind = vault management is
as open as the REST surface itself. It is documented (“owner-local host
processes only”, `nyx-server:770-772`), so: acceptable Phase 2/3
boundary, **must be named in operator docs next to the env var**, and
REST vault writes should ideally require a *bearer* owner (not implicit)
once a Studio vault UI exists. Env exposure itself is the standard
same-user-process tradeoff (readable via `/proc/<pid>/environ` by the
same uid) — documented, never logged by Nyx (grep-clean: passphrase
appears in no audit/log/error path; rotate audit carries target
`"vault"` only) ✓.

## 3. Credential materialisation — Partially closed

Lease path is correctly ordered: live grant re-check → lease minted
against the *driver’s current* origin → expiry check → fail-closed
audit (alias/key/origin/lease-id/fingerprint only) → trusted-input
fill (`nyx-session:1966-2360`) ✓. Origin is re-derived per fill from
the live driver (`:2213-2225`), so a cross-origin navigation between
mint and fill is re-checked at mint time (lease is minted per fill —
no cross-navigation lease reuse exists to abuse) ✓. Lease TTL 60s is
checked only at the session layer after mint (`:2288-2306`) — the
vault itself never expires an outstanding lease, but leases are
single-use by construction (value lives in one call frame) ✓.
Value reaches only `driver.fill` (trusted input); the sentinel sweep
asserts absence from ActionLog payloads/args/result, audit rows,
describe output, sealed rows byte-wise, dumps, export YAML, and error
strings — all over **real serialised rows** (`vault_profile.rs:349-401`
sweeps `payload_json`/`detail_json`/row bytes, not in-memory structs) ✓
honest. The one in-memory readback is the Chromium contract leg’s
owner-granted `evaluate` (test-only, never persisted) — stated in
PHASE3, accurate.

Redactor extension (**Low-Medium**): `redact_value` for credential
actions strips top-level `value`/`text` keys defensively
(`lib.rs:2918-2927`) and for `FillValue::Credential` likewise
(`:2947-2952`) — but it only strips *exact* top-level keys; nested
shapes, case variants (`Value`, `VALUE`), or array values would pass
through *if* a future payload shape carried them. Today credential
payloads are reference-only by type construction, so this is defence
in depth done shallowly, not a live leak. Recommend the sweep test
double as the regression net (it does) and a recursive key-strip if
the shape ever grows.

## 4. Profiles — Partially closed

- Sealed at rest ✓ (roundtrip + byte-search test, `vault.rs:300-334`);
  ACL mount checks launch nothing on denial (driver count asserted
  frozen, `vault_profile.rs:648-667`) ✓; CDP+credentialed hard deny is
  audited with its reason and launches nothing (`:669-701`) — but note
  it’s enforced at the *session service* create path only; the render
  adapter’s own `attach_cdp_endpoint` has no profile concept, so the
  deny depends on callers never bypassing the service. All current
  callers go through it (grep: no other attach sites) — acceptable,
  worth an adapter-level guard when profiles land in Batch 2 consumers.
- Storage-state: cookies via CDP `Storage.getCookies` incl. HttpOnly
  (`nyx-render:3235-3262`), imported via `setCookies` — cookies are
  domain-scoped by the browser, so no wrong-origin planting beyond
  what the sealed snapshot legitimately holds ✓. localStorage export
  is current-origin only (documented residual (b)); import *requires*
  the page to already be at the entry’s origin and errors otherwise
  (`:3394-3406`) — cross-origin state cannot be sprayed, and
  import navigations go through the gated `navigate` path ✓.
- Process-per-profile: by construction — each session launch is a
  fresh `Browser::launch` (`launch_inner`), profiles never share a
  process because lifetimes are per-session; the `f638b40`
  ensure-page change only lazily creates the blank page inside the
  already-dedicated runtime. ✓ (Two sessions mounting one profile
  concurrently get two processes sharing one sealed snapshot — last
  save wins; noted as semantics, not a leak.)
- **Recovery ACL gap (Medium):** `recover_session` re-imports the
  mounted profile via `import_profile_into` *without* re-checking
  `profile_allows_mount` ACL or the `profile:mount` session grant
  (`lib.rs:1657-1681`) — it checks principal liveness, profile
  existence, and (via replay through `act`) grants for replayed
  actions, but the profile state itself is loaded into the driver
  before any of that. A principal whose ACL was revoked after crash
  (or whose grant was revoked while crashed) recovers a session with
  the profile’s cookies/localStorage already imported. Replay then
  denies writes, but the credentialed browsing state is present.
  Fix: ACL+grant re-check in `recover_session` before import (mirror
  the create path), and fail closed if revoked. This is the one
  finding I’d call must-fix-before-Batch-3-touching-profiles, not a
  Batch 2 exit blocker (requires revoke-during-downtime + recovery
  by the same principal).

## 5. E1 / E2 verification — Closed

**E1 (budget.pages):** page-consuming set is
`navigate|extract|screenshot|evaluate` (`nyx-iface` `is_page_consuming`),
checked pre-dispatch against stored `pages_used` + intra-batch delta
in the same `act()` loop (`lib.rs:1436-1447,1893-1915`) — intra-batch
overshoot is arithmetically impossible within a batch, and the
extended `ttl_and_caps_enforced` genuinely asserts enforcement
(deny typed, driver counters frozen, deny audit row, `pages_used==1`,
intra-batch second navigate denied, non-consuming still runs) rather
than recording. Two honest residuals: mount-import navigations are
not charged (documented (c); exploitable only by repeatedly
creating+mounting sessions — bounded by the concurrent-session cap
and minute cap, and each mount still needs `profile:mount`);
concurrent `act()` calls on one session from two requests could both
pass the pre-touch check (single live-session lock per driver op
serialises the driver, but `pages_used_before` is read from the
pre-batch row — two parallel batches can overshoot by one batch).
Acceptable.

**E2 (fail-closed denial audit):** `deny(..., consequential=true)`
routes through `audit_row(fail_closed=true)`; append failure returns
`AuditUnavailable` while the action stays denied, counter incremented
(`lib.rs:2362-2434`). Deadlock claim verified: `deny` is called with
no live-map lock held (locks are taken inside `run_action`/
`execute_*` driver calls and released before `deny` runs; the audit
sink is a plain store append that never re-enters the service) ✓.
`gate_b_audit_failure_on_denied_evaluate_surfaces_audit_unavailable`
injects a one-shot failure, asserts the typed surface error, frozen
driver counter, counted denial, and recovery to typed denial
afterwards (`gate_b.rs:575-650`) — genuine. Ordinary-class denials
keep R4 visible-not-closed posture, unchanged and stated.

## 6. Crash-replay — Partially closed

Journal rows are the redacted payloads (credential rows carry
target/alias/key only — no value, no fingerprint beyond args_hash),
and replay treats `fill`/`type`/`evaluate`/`fill_credential` as gaps
(`lib.rs:1703-1742`); test asserts the recovered driver received zero
fills and exactly one journal credential row survives
(`vault_profile.rs:714-806`) ✓. Replay goes through `act()` so grants,
budgets and profile per-action re-checks all re-apply; a
revoked-during-downtime principal fails `live_principal` at connect
and every replayed action denies ✓. One asymmetry: recovery is
`load_owned`-gated (owner of the session row) but, per §4, skips the
profile ACL/grant re-check before import. Respawn re-imports sealed
state only (no plaintext at rest) ✓.

## 7. Surfaces, elicitation, regressions — Closed

- REST: every vault handler calls `authorize_vault_owner`
  (admin scope + owner-kind) before touching the vault; responses are
  describe-only (alias/key/origins/fingerprint); management audits
  carry references only (`nyx-server:806-1062`). One oracle note (Low):
  fingerprint is a SHA-256 of sealed bytes (random nonce ⇒ not a
  plaintext oracle) ✓.
- CLI: passphrase/value resolved from env or TTY only — no
  `--passphrase`/`--value` argv flags exist (clap definitions
  `main.rs:465-499`; set value via `--value-env` or TTY line
  `:1463-1494`); echo is explicitly *on* for the TTY prompt
  (`:427-429` doc) — shoulder-surfing note, acceptable and stated.
  `vault_passphrase()` exits 2 rather than prompting twice (rotation
  asks twice: old, then new-or-same fallback `:454-463` — a rotation
  where the operator just presses Enter re-uses the old passphrase as
  the “new” one silently; UX wart, Low).
- MCP: no vault tools exist (tool list unchanged re vault);
  `consequential_scope` covers `session:evaluate`,
  `credential:use`, `profile:mount`, `session:cdp` (verified
  `nyx-mcp:637-700`) — Batch 1 claim still true, and the session
  service’s own grant checks apply underneath regardless ✓.
- R10: verified by `git diff --stat c1a3a8b..a70c3f6` on
  `nyx-jobs/src/webhooks.rs` — empty; webhook secrets remain plaintext
  at rest under the accepted tradeoff, not migrated ✓.
- `Capabilities.profiles=true` only on managed launches
  (`nyx-render:2060,2173` both `launch_inner` paths); CDP attach
  constructs capabilities without `profiles` (`:1617-1622`) ✓.
  Dep-direction: `nyx-session` consumes only the
  `CredentialProvider`/`ProfileProvider` traits (no KDF/passphrase
  types leak; lint+gen green at `a70c3f6`) ✓.
- Store v8: fresh-schema `[1..=8]` asserted both backends
  (PG leg in the green contract run) ✓.

## 8. Batch 3 recipe preview (requested)

Recipes today are inert data rows: `recipes(id, name, schema_json,
created_at)` (`nyx-store:874-879`) — no code, no strategy reference,
no execution seam; `nyx-extract` mentions recipes only in determinism
comments. Batch 3’s planned import surface is where the seam would
appear: an imported `schema_json` is *data* only if extraction treats
it exclusively as JSON Schema validation + selector strings — which
the current `extract_record(schema, strategy)` shape supports. The
risks to gate at Batch 3 entry: (1) recipe `strategy` fields must stay
inside the deterministic allowlist (reprocess already enforces
`auto|css|xpath|jsonld`, `reprocess.rs:86-91` — extend the same gate
to any recipe-carried strategy); (2) selector strings from recipes
are CSS/XPath *expressions* evaluated by the extractor — XPath/CSS
injection into a page context is data-plane only (no JS eval), but a
recipe naming `evaluate`-adjacent strategies must refuse; (3) recipe
storage must not gain an executable column (no plugin ids, no script
bodies) — v8’s shape (`schema_json` only) is exactly right and should
be frozen by a schema assertion in Batch 3. No code-exec seam exists
in the Batch 2 design.

## Final statement

**YES — Batch 2 security sign-off; Batch 3 entry clears.** The crypto
core, lease materialisation, deny posture, and surface gating are all
implemented as claimed and tested against real store rows and frozen
driver counters. Accepted residuals (tight list):

1. KDF header floors unset (DB-write downgrade/DoS) — fix before any
   backup-sharing/PG-shared deployment story; `algo` unpinned.
2. Recovery path skips profile ACL/grant re-check before import —
   fix before profiles are touched again.
3. Zeroize gaps: passphrase `String`s, subkey/plaintext transients.
4. Loopback implicit-owner + env-unlocked vault = local-process vault
   management (documented boundary; name it in operator docs).
5. Secret redactor is top-level-key shallow (reference-only types make
   it latent); CLI rotation Enter-fallback re-uses old passphrase.
6. Mount-import navigations uncharged to `budget.pages`; concurrent
   batches can overshoot by one batch; master-key rotation is
   re-wrap-only (old wrapped blobs stay offline-attackable).
7. IndexedDB unimplemented/unclaimed (label only) — correct as
   recorded; cookie+localStorage claim matches evidence.
