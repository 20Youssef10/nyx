# Nyx — Security & Compliance

> Threat model, guards, and policy for a self-hosted engine that fetches untrusted
> content, executes agent-authored actions, and runs third-party plugin code on user
> machines. Legal posture follows ADR-0008; storage security details in
> `../03-specs/data-model.md` §5.

---

## 1. Threat model (STRIDE-style, Nyx-specific)

| # | Threat | Vector | Primary mitigations |
|---|---|---|---|
| T1 | **SSRF against internal networks** | Job/URL input points at cloud metadata, localhost admin panels, private ranges | fetch: resolve-once + reject mixed public/private answers + pinned-IP connect with SNI/cert verification + per-redirect revalidation (§3); render: all Chromium traffic via Nyx filtering proxy/Fetch interception enforcing the same policy; `allow_private_hosts` needs `net:private` + reason, audit-stamped pre-execution |
| T2 | **Malicious page content** | Fetched HTML/JS attacks the pipeline or viewers | Content treated as hostile data end-to-end: streamed parsing with size caps; sanitized Studio previews; markdown/JSON artifacts inert; never `eval` of fetched content; DOM access only via CDP page sandbox |
| T3 | **Plugin sandbox escape / abuse** | Third-party WASM plugin | Capability-gated WIT host functions; fuel/memory caps; no ambient authority (ADR-0009); content-hashed pinning; fault isolation (plugin failure ≠ run failure) |
| T4 | **Secret leakage** | Credentials/profiles/cookies in artifacts, logs, HAR, action logs | Sealed-at-rest profiles (passphrase-sealed vault in v1; OS keychain in v2); env-substitution in scripts; logs record `<redacted>`; HARs pass a deny-by-default redactor for **both** directions (`Cookie`/`Authorization`/`Set-Cookie`, bodies, query secrets); screenshots/PDFs/evidence bundles carry profile-class ACLs; export scanners **quarantine** secret-shaped exports |
| T5 | **Runaway agents (resource abuse)** | Agent principals crawl/loop forever | Budgets (canonical kinds, `data-model.md` §2.1 incl. LLM calls + per-session minute caps) enforced per principal; hard stops with `budget_exceeded`; session TTLs; per-host politeness governor |
| T6 | **API key theft** | Local server exposed on LAN | Keys hashed at rest (argon2); server binds 127.0.0.1 by default; TLS left to reverse proxy (documented); brute-force throttling on authn failures; key rotation + revocation. `/metrics` + `/openapi.json` require a principal in server mode, `/healthz` is information-free; Host-header validation, CORS denied cross-origin by default, CSRF + short-lived WebSocket tickets for Studio/live view |
| T7 | **Supply-chain compromise** | Browser runtime downloads, plugin updates, dependency updates | Signed runtime manifest verified at download **and** launch, atomic install with restrictive permissions, maximum runtime age + security-update cadence (§2); plugin versions signature/hash-pinned (indexed plugins must be signed, §4); cargo/npm audit in CI; SLSA-style provenance on release artifacts (ADR-0003/NFR-9) |
| T8 | **Privilege confusion between principals** | Shared server, multiple agents | Fine-grained grant scopes (§10 — base scopes never self-authorise private hosts, robots override, credentials, `evaluate`, external engines, exports or stealth); dataset owner ACLs + visibility-namespaced snapshot cache; audit events per actor (incl. human takeover — actor type in action log) |
| T9 | **Exfiltration by configured LLM/search providers** | Optional BYO endpoints | Opt-in only, per-strategy config; no default endpoints exist; local models (Ollama) fully supported; docs state data-flow plainly (§9) |
| T10 | **Indirect prompt injection via fetched content** | Hostile page/markdown/screenshot text instructs the calling agent (or BYO LLM) to call tools, use credentials, enable private hosts/`evaluate`, or exfiltrate data | Content labelled `source_trust: untrusted_web_content` end-to-end; page text can **never** authorise tools/scopes/credentials; LLM extraction is schema-constrained; consequential-action confirmation belongs to the host agent; adversarial prompt-injection corpus in CI (§8) |
| T11 | **Webhook handler abuse** | A lower-privileged principal registers a `command:`/`file:` handler, or an internal HTTPS webhook (SSRF sink) | HTTPS-only via API (`webhook:register`, SSRF-guarded delivery); `file:`/`command:` handlers exist only in owner local config — fixed argv, no shell, spool dir, timeouts, env allow-list (§3a) |
| T12 | **External browser-engine hijack** | Session attaches to a hostile or loopback CDP/BiDi endpoint, or loads a credentialed profile into a remote browser | Engine endpoints only from owner allow-lists; authenticated `wss://` off-loopback; loopback attach is owner-only (`session:cdp`); credentialed profiles never mount over external endpoints without operator trust attestation |

**Out of scope:** protecting the user *from themselves* on their own laptop with their own
owner principal (the interactive owner is root — like `psql` — but **agents never inherit it**: stdio MCP runs as a provisioned agent principal, §10); multi-tenant hardening beyond
principal scoping (that's v2 org work, FR-35).

## 2. Network egress policy (the no-phone-home contract)

The binary makes **zero connections to any nyx-project-controlled host**. Verified by:

1. Static CI check: no such domains in the codebase; `cargo deny` lists + source scans.
2. Runtime test: sandboxed run with DNS allow-list confirms only user-directed fetches
   occur; `nyx doctor` reports "phone-home check: clean".
3. Browser runtime download comes from official Chromium distribution channels **only if the operator chooses the managed pinned runtime — downloading a browser is never mandatory**: Nyx can equally launch/attach the operator's installed Chrome/Chromium/Edge (discovered and reported by `nyx doctor`, version stamped in artefact provenance) or a remote endpoint; golden/determinism gates always use managed builds. Integrity rests on a **Nyx-signed runtime manifest** embedded in each release (runtime id, per-platform hashes, source URLs), not on the channel alone: downloads verify at install **and are re-verified at launch**, install is atomic with restrictive permissions (dir `0700`, files `0600`), security updates land at least monthly (expedited on critical CVEs; previous pinned build retained for rollback), and `nyx doctor` reports runtime age/drift. Phase 0 verifies what upstream signing material actually exists for Chrome-for-Testing builds; where none exists, the signed manifest over official-channel hashes is the stated root of trust.
   On the managed path, that download is an explicit, documented exception the operator opted into by choosing it.

Configured egress (the complete list): user-directed fetches/renders, browser-runtime downloads (above), and endpoints the **operator** configured — LLM/search providers, HTTPS webhooks, proxies, external browser endpoints. Nothing else leaves the machine; §9 tabulates data flows.

## 3. Fetch-layer guards

- SSRF guard (T1) at both fetch and render ingress. Fetch path: resolve **once**, reject mixed public/private answer sets, connect to a **pinned validated IP** while verifying TLS SNI/certificates against the original hostname, and re-validate **every redirect hop** and the robots.txt fetch identically (no re-resolve TOCTOU).
  Private/CIDR ranges blocked unless the job opts in (`allow_private_hosts` + recorded reason + `net:private` grant). Render path: Chromium never resolves freely — all traffic traverses the Nyx filtering proxy (or CDP Fetch interception, fail-closed) applying the same policy to documents, subresources, workers, WebSockets and redirects, disabling DoH bypass, allowing http/https navigation schemes only (`data:`/`blob:` subresource-only), and accounting requests/bytes to budgets.
- Content-type/size limits (`max_page_bytes` 10MB default) with streamed truncation +
  honest `truncated: true` flags.
- robots.txt honored by default with per-job override stamped to audit (policy, §7).
- Redirect budget (10), scheme allow-list (http/https only), no local-file scheme.
- Cookie jar per principal context (no cross-principal bleed); per-session isolation in
  render contexts (browser-sessions-spec §1.2).

### 3a. Webhook handler constraint (T11)

HTTPS webhooks registered via the API are delivered through the SSRF guard above. `file:`/`command:` handlers are **owner-controlled local configuration only** — never creatable via REST/MCP by any principal: fixed argv arrays (no shell), JSON payload on stdin, dedicated spool directory, per-delivery timeout, environment allow-list. The `webhook:register` scope does **not** authorise them.

## 4. Plugin sandbox policy

- Capabilities are explicit grants at load: `fetch`, `storage.append`, `clock`,
  `random`, `net.host:<host>` (if fetch granted, host-scoped), `secrets.<alias>` (only via the vault API, values never logged; **incompatible with `fetch`/network egress and with session-action hooks in the same plugin — refused at load**). No filesystem/process capability exists at any tier.
  No capability combination may join raw secret access to any egress path.
- Resource caps: fuel (wasmtime), memory, wall-clock per invocation; hard kill on cap.
- Faults: `plugin.error` event + stage marked failed; run continues where safe; plugin
  crash-loop detector disables the plugin after N consecutive faults (recorded).
- Update policy: version-pin lockfile; hash mismatch at load = refuse to start run. **Indexed/official plugins must be signed** (pinned publisher keys, rotation + revocation); unsigned hash-only plugins are local-development only, load with a loud warning, and can never receive `secrets.*`. `nyx-erebus` is not a WASM plugin: it is operator-installed native sidecar code outside this sandbox (§7) and must be treated as trusted code.

## 5. Secrets & credentials

- Vault (browser-sessions-spec §4): **passphrase-sealed file in v1** (`~/.nyx/vault`, argon2-derived key, libsodium sealed boxes); OS-keychain backend lands in v2 (FR-26) — earlier drafts placing the keychain in v1 are superseded.
  Credential leases are bound to principal + alias + exact origin + session, one-time and invisible to the agent. Arbitrary `env:*` substitution requires the `env:use` grant and is unavailable to agent principals by default (owner-run local scripts only).
- Scripts reference `cred:alias/key` and `env:VAR`; the action log and artifacts store
  `<redacted>` placeholders only.
- Profile blobs encrypted at rest with the same vault key material; profile ACLs bind
  to principals.

## 6. PII & data protection posture

- Extraction-time redaction (emails/phones/IDs; regex + heuristic classes): **on by default in server/team deployments** with finite dataset retention (`data-model.md` §2.3); single-user local defaults are the operator's explicit choice, documented loudly for EU deployments. Raw snapshots remain personal-data stores until retention expiry — minimisation upstream (scope, robots, politeness) is the first control; items carry `redacted: true` markers, and subject-centric purge (below) is the erasure path.
- Retention policy knobs (data-model §5) incl. dataset expiry; blob GC respects
  retention; erasure is **subject-centric, not only URL-based**: `nyx store purge` discovers and removes matching content across snapshots, artefacts (incl. screenshots/HARs), dataset items and derived indexes, honouring tombstones/pins, with backups expiring under the same retention clock (operator-run backup policy is documented, never silently perpetual) — `nyx export --everything` supports the workflow.
  (URL-set purge remains available as a bulk primitive.)
- Audit events never contain page content (ids only) so the audit log itself is safe to
  ship in bug reports (after the optional crash-report redaction pass).

## 7. Legal & policy posture (summary; full context in `01-research/market-and-trends.md` §3)

- Core is a **polite crawler by default**: robots.txt honored, identifiable User-Agent
  (`nyx/<version> (+contact-url-config)`), per-host rate limits, conditional GETs. The claim is **"polite by default", never "compliant"**: respecting robots.txt neither grants permission nor cures contract, copyright or privacy exposure.
- **No circumvention in core** (no fingerprint spoofing, no CAPTCHA solving, no auth-wall
  bypass): ADR-0008. The `nyx-erebus` plugin is the opt-in zone: separate native sidecar artefact (never linked into the default binary), separate
  docs page with a plain-language disclaimer that the user is responsible for target TOS
  and applicable law; enabling requires `allow_stealth = true` acknowledgment. That acknowledgment and the disclaimer are **risk communication, not liability transfer** — they do not bind rights holders or negate inducement/circumvention theories; a Phase 5 counsel review gates which capabilities ship. All runs under it are audit-stamped `stealth: true`.
  under it are audit-stamped `stealth: true`.
- Published policies: AUP for the project-operated, read-only community plugin index; abuse
  contact for the project; docs guidance "scraping legally" (jurisdiction-neutral, citing
  hiQ/GDPR patterns, pointing to counsel for specific cases).
- Reproducible builds let anyone verify binary provenance (trust through verifiability, not reputation). Platform code-signing (Windows Authenticode / macOS notarisation, certificates, key custody and rotation) is a Phase 4 operations deliverable with a named owner; until it lands, releases ship unsigned-but-checksummed with SBOMs and the docs say so plainly — no signing claim is made before the mechanism exists.

## 8. Incident response & disclosure

- `SECURITY.md` with private reporting channel (GitHub security advisories), 90-day
  coordinated disclosure, CVSS-based severity matrix with per-severity SLAs.
- Vulnerability classes we test for explicitly in CI: SSRF bypass (DNS rebinding,
  IPv6-mapped IPv4, redirect chains), sanitizer bypasses (golden adversarial corpus),
  plugin capability escapes, session/profile cross-principal leaks, **render-path SSRF vectors (subresources, redirects-to-private, workers, WebSockets, rebinding hostnames, DoH bypass)**, **indirect prompt-injection payloads in pages/markdown/screenshots (must surface as untrusted data, never tool authorisation)**, SQLite/PG injection
  via spec fields (parameterization everywhere; fuzzed inputs).

## 9. Compliance enablement (what operators can achieve with Nyx)

Self-hosted Nyx can support: data-residency **by configuration** (a local-only topology keeps data on-prem; configured LLM/search endpoints, proxies, HTTPS webhooks, external browser endpoints and the one-time runtime download are egress — "all data local" is true only when none are configured), audit trails (audit events
+ action logs), access control (principals/scopes), erasure workflows (purge tooling),
and reproducible processing (deterministic pipeline, provenance on records). It cannot
confer certifications on its own — operators run it inside their own SOC2/ISO scopes; the
docs state exactly what evidence Nyx emits for their audits (the honest version of
"compliance-ready").

**Data-flow matrix (normative summary).** Local-only mode: fetches/renders to operator-chosen targets + one-time runtime download. BYO LLM/search: page content/chunks egress to the operator-configured endpoint, per strategy. Webhooks: event payloads (IDs/metadata) egress to registered HTTPS endpoints. External browser endpoints: profile/session content is visible to that browser operator. Proxies: traffic metadata is visible to the proxy operator. Each row is off unless the operator enables it.

## 10. Authorisation matrix (normative)

Base scopes (`scrape`, `crawl`, `extract`, `session`, `job`, `dataset`, `monitor`) never self-authorise the powers below. Each grant is per-principal, audited, and off by default for agent principals.

| Capability | Required grant | Notes |
|---|---|---|
| Fetch/render private, loopback or link-local hosts | `net:private` + per-job `allow_private_hosts` + reason | Audit-stamped before execution |
| Bypass robots.txt | `robots:override` + reason + target-authorisation attestation | Pre-execution audit decision, never retroactive |
| Use a credential alias / mount a profile | `credential:use` / `profile:mount` | Origin-bound one-time leases (§5) |
| `evaluate` JS in a page | `session:evaluate` | Denied in credentialed profiles by default |
| Attach an external browser endpoint | `session:cdp` | Owner allow-list only (T12) |
| Export a dataset | `dataset:export` | Secret-scan quarantine applies |
| Offline-reprocess a dataset | `dataset:reprocess` | Deterministic strategies only (`auto|css|xpath|jsonld`); LLM/plugin strategies fail validation (FR-46) |
| Register an HTTPS webhook | `webhook:register` | `file:`/`command:` are owner config only (§3a) |
| Install/enable plugins | `plugin:install` | Indexed plugins must be signed (§4) |
| Configure/use LLM or search egress | `llm:egress` | Per-strategy, per-principal budgets |
| Enable the stealth sidecar | `stealth:enable` + `allow_stealth` config | Runs audit-stamped `stealth: true` |
| Arbitrary `env:*` substitution | `env:use` | Owner-run local scripts only by default |
| Manage principals/keys | `admin` | Owner or explicitly delegated admins |
