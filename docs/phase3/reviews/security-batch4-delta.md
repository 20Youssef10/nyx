# Phase 3 Batch 4 delta security review — nyx-llm, llm_usage budgets, cited answer, llm: rung

- **HEAD reviewed:** `5e90f4501cf97a0b9767405c50d4bdd9b5f578ae`
  (code-identical to `6796a61`; docs-only delta).
- **Date:** 29 December 2026. Read-only review.
- **CI verified via `gh`:** Rust `52540777468@6796a61` ✓ (lint/gen/MSRV/test);
  store-contract `52542063846@6796a61` ✓; bench-exit
  `52542072473@6796a61` ✓ (f1-suite leg). Docs-push run
  `52543155727@5e90f45` was still in flight at review time (lint ✓,
  test/gen/msrv running) — code is identical to the green `6796a61`,
  so this does not affect the verdict; noted per brief.
- **Normative:** `security-and-compliance.md` §10 (`llm:egress`), T9/T10;
  `architecture.md` §5; `PHASE3.md` Batch 4 status + residuals (a)–(h).

## Verdicts per area

| Area | Verdict |
|---|---|
| 1. B4-E1 password exclusion | **Closed** for the harvester; residual documented (§1) |
| 2. Key hygiene | **Partially closed** |
| 3. Egress control | **Partially closed** |
| 4. Budget integrity | **Partially closed** |
| 5. llm:egress scope | **Closed** |
| 6. answer contract | **Partially closed** |
| 7. llm: rung | **Partially closed** |
| 8. Surfaces / regressions | **Closed** |

**FINAL: YES — Batch 4 security sign-off; Batch 5 entry clears.** Batch 5
(live view/HITL) inherits as entry conditions: ticketed-WS auth (single-use,
short-lived, session+principal-bound precedents from Batch 1/2), and
screencast frames treated as `untrusted_web_content` end-to-end (never
rendered as HTML). No Batch 4 finding reopens an earlier phase.

---

## 1. B4-E1 password exclusion — Closed for the harvester

`candidate_value_text` is genuinely the crate’s sole `value`-attribute
harvester (my grep: one `attr_of(…, "value")` site, `nyx-extract:1055`;
all semantic/heuristic/css attribute paths funnel through it), and the
exclusion now lives *inside* it: `type=password` (trimmed,
case-insensitive) or `autocomplete=current-password|new-password`
(trimmed, lowercased) ⇒ empty string, dropped by the claim filter
(`nyx-extract:1010-1045`, `a750fa0`). Attack variants walked:
`type="PASSWORD"`/`" password "` ✓ excluded; duplicated `type`
attributes — html5ever keeps the first, and exclusion reads the same
first value the harvester would; no-`type` input with
`autocomplete="current-password"` ✓; `<textarea>`/`<select>` carry
text, not `value` attributes, and can only be harvested by a
caller-written schema targeting them by CSS — that path reads element
*text*, which for a password field is empty by HTML semantics.
**Residual, honestly stated:** exclusion lives at the harvester layer,
not the schema layer — a caller who writes a CSS recipe selector
`#pw` against a password input gets `node_text` (empty for inputs),
so the value attribute remains unreachable through every rung today.
If a future rung reads attributes generically, the exclusion must be
re-applied there. The test pins the helper directly and end-to-end
(labelled password + autocomplete controls absent, username harvested).

## 2. Key hygiene — Partially closed

Routes in: `nyx.toml [llm]` file values and `NYX_LLM_*` env only
(`nyx-llm/src/config.rs:220-254`). No CLI `--api-key` flag, no REST/MCP
parameter exists — `AnswerRequest` has `deny_unknown_fields` with no
key/provider/model field (`nyx-iface:1657-1678`), and a request carrying
`api_key` is rejected at parse by construction (test
`key_in_request_body_is_rejected_by_construction`) ✓. `doctor` prints
provider/endpoint-host/model/key-present only (`nyx-cli:925-940`),
`describe()` carries scheme+host only (userinfo stripped; test asserts
neither key nor password substring appears, `config.rs:330-349`) ✓.
Provider error bodies are never echoed on either wire shape: status
errors map by code without reading the body (`nyx-llm:317-326`), and
the hermetic loopback-stub test asserts a secret-bearing 401 body
appears in neither `Display` nor `Debug` (`http_contract.rs:136-147`) ✓.
Caller-side error strings are kind-only (`answer.rs:116-118`,
`nyx-cli:2707`).

Residuals: (a) `LlmConfig` derives `Debug` including `api_key`
(`config.rs:37`) — no code path logs a config today (grep-clean), but a
future `{:?}` would leak; manual redacted `Debug` is the cheap fix
(Low). (b) `validate_endpoint` error echoes the full configured
`base_url` in `InvalidConfig` (`config.rs:155`) — an operator-pasted
userinfo-bearing URL (`https://user:pass@host`) is returned verbatim in
load errors and would surface in startup logs/doctor-adjacent errors;
`describe()` is clean but the error path is not. Low (operator is the
caller), fix by reporting scheme+host only. (c) File-stored `api_key`
in `nyx.toml` inherits config-file perms (umask) — documented preference
for env, acceptable.

## 3. Egress control — Partially closed

Enforced at load for both providers and both sources (env wins, then
the *resolved* config is validated): https everywhere, http only on
loopback hosts (`localhost`, `*.localhost`, loopback IP literals —
`config.rs:153-183`), timeouts positive with ceilings 600s/60s
(`:90-103`). Downgrade attack (`NYX_LLM_BASE_URL=http://evil.example`)
is refused at `validate()` (`config.rs:293-305` test) ✓. Cross-host
redirects denied by custom reqwest policy, max 3 hops (`nyx-llm:285-298`);
no test exercises a redirect (stub returns 200/401 only) — mechanism
present, evidence thin (Low). Same-host redirect to a *different port*
is followed — endpoint is operator trust, stated in crate docs
(`:17-21`); no resolver pinning is claimed anywhere (docs say normal
resolver explicitly) ✓ honest. Residuals: `*.localhost` suffix check
accepts any subdomain of localhost (loopback by spec in modern
resolvers; a hostile `x.localhost` still resolves to loopback, so
safe-side); URL userinfo in `base_url` is *accepted* by `validate`
(URL parses; userinfo would be sent to the endpoint by reqwest) — an
operator misconfiguration, not a principal-reachable path; query
strings ride along into endpoint construction. Both Low.

## 4. Budget integrity — Partially closed

Mechanism is the R2 lesson correctly applied: atomic conditional
reserve (both backends, `try_reserve_llm_usage` —
`nyx-store:3597-3660`, PG `pg.rs:3123-3164`; store-contract green at
`6796a61` covering reservation contention/settle arithmetic in the
contract suite) *before* any network call, settle to provider-reported
actuals, unreported keeps the reservation floor, failure releases
(`nyx-auth:571-652`). Both provider usage shapes are parsed
reported-only (`parse_openai_usage`, Ollama prompt/eval counts,
`nyx-llm:445-458,538-548`); a endpoint that lies about usage is
operator trust — stated boundary, correct (we cannot audit a BYO
gateway’s meter; the reservation floor bounds unreported abuse).

Residuals: (a) **Repair-round accounting gap (documented (f), real):**
on the repair-call provider-error path, `llm_extract` releases the
*whole* reservation including the first call’s usage
(`llm_extract.rs:101-114` vs extract `extract_record_llm` aggregation
`:2589-2633`) — a provider that fails only repair calls gets free
first calls, repeatable. Bounded (one call/attempt, still needs
`llm:egress`, still audited by kind), but settle-to-actuals on that
path too is a small fix — judge Medium-Low, listed as must-fix-before-
Batch-5-only-if convenient; not a Batch 4 blocker given (f) records it.
(b) **Double-settle on retry:** none found — settle/release are called
exactly once per invocation on both paths; a caller retrying the whole
`answer`/extract reserves fresh (correct: new hold, new audit).
Retry storms therefore burn budget per attempt (failure releases per
attempt, net zero except audit volume) — acceptable. (c) **Unreported
lockout:** a provider that never reports usage permanently consumes
the estimate floor per call; a principal can lock itself out of its
own tokens budget while calls remain — integrity over liveness,
stated in §5.2 semantics and code docs; acceptable, operator can
switch provider. Estimates are chars/4 planning-only and can
over-reserve (floor kept) — self-DoS only. (d) `llm_tokens_per_day`
is end-to-end (iface/store/create/statement, `nyx-auth:247-248,349-350,769-770`);
a principal with calls-capped but tokens-unset is *by design*
uncapped on tokens (`None` = unlimited per-arm, consistent with all
budget kinds) — not a silent gap; the statement surfaces both
dimensions. (e) Budget-exhaustion test is genuine: second call denied,
fake provider call counter frozen at 1 (`answer.rs:426-471`).

## 5. llm:egress scope — Closed

Required before any network call on both egress paths (`answer.rs:259-272`,
`llm_extract.rs:46-59`), scope string exact (`scopes::LLM_EGRESS` =
`"llm:egress"`), denial audited fail-closed via `auth.audit(...)?`
(propagating — a failed deny-row aborts with the audit error, still
denied) with store-row assertions and fake-provider counter == 0 on
MCP/jobs tests; REST re-gates via `authorize(..., LLM_EGRESS)`
(`nyx-server` answer handler) plus the service re-check.
Call-site grep: the only `provider.complete` sites are `answer.rs:347`
and `nyx-extract`’s rung (`:2540,2590`), the latter reachable only
through the jobs helper’s gate — no session/semantic-resolve egress
path exists (semantic rung is pure local; sessions have no LLM
fallback wired). ✓

## 6. answer contract — Partially closed

Own-corpus scoping reuses Batch 2 visibility queries
(`snapshot_visible_to`, scoped item listing — foreign refs are
indistinguishable `NotFound`, `answer.rs:440-523`); `url` resolves
against corpus snapshots only — **no live fetch exists on this path,
so no SSRF surface** ✓. Prompt assembly delimits chunks with the
`<<<UNTRUSTED_PAGE_CONTENT>>>` markers and `source_trust` naming; the
injection test asserts the hostile instruction lands strictly inside
the delimiters and the (fake) completion doesn’t follow it
(`answer.rs:255-306`). Model output has no tool authority by
construction: the service parses only `[n]` citation markers, nothing
else is interpreted (`validate_citations`, `:194-233`) — no tool-call
grammar exists to abuse. Vault/credential values cannot enter chunks:
chunk text derives from snapshots (page content), the credential path
writes only into DOM inputs via trusted-input fill and never into
snapshots (Batch 2 sweep), and B4-E1 keeps password-typed values out
of extractions that become snapshots’ text. ✓

Residuals: (a) **Citation support is syntactic only** — a citation to
a real retrieved chunk that doesn’t support the claim passes.
Honest residual (semantic support is uncheckable mechanically);
mitigated by the ≥⅓ content-token floor + top-6 BM25 (Low).
(b) **Refusal-floor gaming:** keyword-stuffed hostile pages can push
weak-evidence answers over ⅓ token coverage — the floor is a
spend/eviction control, not a truth control; Low, stated.
(c) **Answer markdown links:** model output passes through verbatim
(citation stripping aside); a page-seeded `[x](https://evil)` can
survive into answers rendered by MCP clients/Studio — React escapes
text in Studio (Batch 2/3 verified no innerHTML sinks), and MCP
clients treat it as text; residual is phishing-grade, Low. (d)
`answer_sources` caps dataset intake at 200 items / url sweep at 1000
snapshots — completeness bound, not security.

## 7. llm: rung — Partially closed

Projection drops invented keys (only schema fields read from the
reply object, `extract_with_slot`-equivalent logic in
`llm_reply_record` + service settle); repair is exactly one round
(`calls` asserted 1 and 2 in tests, `extract:3780-3812`); provenance
carries `llm:<provider>` + additive `model`, `recipe_hash: None`, and
the rung is excluded from `auto` (F1 suite path asserted, `:3825`)
and from determinism claims ✓. Residuals: (a) the repair-failure
accounting gap in §4(a) originates here (first-call usage released
unrecorded when repair errors — recorded as PHASE3 residual (f),
verified in code); (b) unwired async paths are honest but uneven —
`scrape.batch`, session-extract, and CLI extract return the sync
ladder’s `configuration_required` for `llm:` (dispatch grep confirms
no other `provider.complete` sites; CLI extract goes through the sync
ladder) — documented in PHASE3 (a), acceptable; (c) page text sent to
the provider is capped at 32,768 chars (`extract_record_llm`) —
egress bound ✓.

## 8. Surfaces / regressions — Closed

MCP `answer` is real behind the same service (scope re-gated in
jobs); `search` untouched and still advertised 503 (asserted in
`mcp_surface`). REST `POST /v1/answer` authorises `llm:egress` and
re-gates in-service; foreign refs 404. CLI `nyx answer` resolves
strictly from operator config (exit 3 honest when unconfigured),
runs as owner on the local store — no key flags anywhere. `doctor`
shows host/model/key-presence only. Gen diffs additive (lock edges
only + 2 description lines; OpenAPI/SDK additive per
`52540777468` gen job). Dep-direction: `nyx-llm → nyx-iface` only
(genuine edge via `usage_summary`, `nyx-llm:259-274`);
`nyx-extract` consumes the trait object — no HTTP types in extract.
F1 unchanged verified from the artefact itself
(`scores.json`: TP 245 / FP 0 / FN 0, invented 0, determinism true,
5 recipe hashes) — matches PHASE3’s quote exactly.

## Final statement

**YES — Batch 4 security sign-off; Batch 5 entry clears.** The egress
power is fenced exactly as designed: config-only keys, load-time
endpoint validation, resolve-free (normal-resolver, honestly stated)
operator endpoints, atomic reservation with reported-actuals settle,
fail-closed audited scope gates before network, and a cited-answer
contract whose output can do nothing but be text. Accepted residuals
(tight list):

1. Repair-round provider-error releases the whole reservation
   (first call’s usage unrecorded) — PHASE3 (f); fix before relying
   on llm: budgets for cost control.
2. `LlmConfig` derives `Debug` over `api_key`; invalid-base-url errors
   echo the configured URL (userinfo included). No current log path
   prints either — harden before first debug-logging of config/errors.
3. Cross-host redirect denial is implemented but untested by a
   redirecting stub; userinfo/query in `base_url` accepted at load.
4. Citation support is syntactic; refusal floor is gameable by
   keyword-stuffed pages; answer markdown links survive verbatim
   (text-mode consumption; Studio escapes).
5. Async `llm:` paths (batch/session/CLI extract) honestly
   `configuration_required`; no live-endpoint smoke (hermetic stub
   only, by design).
6. Unreported-usage providers charge the estimate floor forever
   (integrity over liveness, stated); token estimate is chars/4
   planning-only and can over-reserve.

Batch 5 inheritance (named, not Batch 4 findings): screencast frames
are page content (`untrusted_web_content`) end-to-end; live-view
tickets must be single-use, short-lived, session+principal-bound with
revocation on close (Batch 1/2 precedents); HITL takeover reuses the
elicitation gate rather than a parallel confirmation path.
