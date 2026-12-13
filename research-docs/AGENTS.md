# AGENTS.md — Nyx research-docs

Docs-only planning suite for **Nyx** (planned Rust web-data engine). **No code, manifests, CI, or build exists in this repo** — the `nyx` binary, `just gen`, SDKs etc. in the specs are *planned* (Phase 0+), never run them. Not a git repo: back up (`cp -a . ../research-docs.backup-<date>`) before mass edits.

## Authority (when docs disagree)

- Read order: `README.md` (map) → `01-research/` → `02-vision/` → `03-specs/` → `04-adrs/` → `05-engineering/` → `06-delivery/`.
- **`03-specs/product-spec.md` §8 is the authoritative v1/v2 scope ledger** (roadmap defers to it). v1.0 = Phase 3 exit; Phases 4–5 = v2.0/v2.x.
- `testing-and-benchmarks.md` §6 gates are normative for quality bars (fidelity ≥ best competitor OSS tier **and** ≥ previous release; Phase 1 interim bar is Crawl4AI-OSS-only).
- All 10 ADRs are **Proposed** until the Phase 0 acceptance gate in `06-delivery/roadmap.md`; downstream "normative/binding" language applies on acceptance, supersede only via RFC after that.
- `02-vision/strategy-challenges.md` is **proposal-only** — do not treat its proposals as requirements until adopted into specs at the Phase 0 gate.

## Locked owner decisions (do not relitigate)

- Apache-2.0, **no monetisation/accounts/telemetry/marketplace fees**; local-first single binary `nyx` (+ `serve`/`mcp`/`worker` modes); monorepo.
- Tagline: **“The night crawler.”**
- Rust core; Python/TS are SDKs only (never DB-direct; SDK locates binary via `NYX_BINARY`/PATH, **no bundling in v1**).
- MCP 2026-07-28 target via **official rmcp (pinned 3.x)**; stateless (`server/discover` + per-request `_meta`, no handshake/session/resumable-SSE assumptions); 2025-11-25 compat. Sampling/Roots/Logging are deprecated — never build on them.
- Browser layer is **engine-agnostic**: `BrowserRuntime` capability trait, no engine-protocol types above it. Chromium/CDP (chromiumoxide pinned 0.9.x) is the v1 reference adapter; Firefox/WebKit via BiDi/classic-WebDriver adapters later (probed capabilities per version; no BiDi screencast assumption).
- Browser download is **never mandatory**: managed pinned runtime (Nyx-signed manifest) *or* operator-installed browser (system mode, `nyx doctor`) *or* remote endpoint.
- Platforms (Linux/macOS/Windows/WSL2/Docker × x86_64/ARM) are **claimed per cell only where CI builds + launches a browser + passes contract tests**; unproven cells ship labelled experimental. Native-Windows cells await the Phase 1 spike.
- Extraction is **deterministic-first**: CSS/XPath → JSON-LD → semantic → heuristic → LLM (BYO) → plugin. Missing stays missing; every record carries provenance.
- Stealth (`nyx-erebus`, incl. CAPTCHA-solver adapters in v0) ships only as a **separate native sidecar, never linked into the default binary**, counsel-gated at Phase 5. Core is polite-by-default, never "compliant".
- Plugin index will be **operated, read-only, signed** (Phase 5); WASM runtime is v2 — v1 has only the internal `slot`. Unsigned plugins are local-dev only.

## Traps specific to these specs

- **Determinism** = pure pipeline only: same snapshot + options (incl. `recipe_id`/`recipe_hash`, plugin hashes) + pipeline version + *deterministic* strategy. Heuristic *learning* is a separate meta-op emitting versioned recipes; LLM strategies excluded. Render determinism is given snapshot bytes, not given URL.
- **Storage/execution model is spike-gated (S1)**: only `nyx serve` fires schedules (scheduler lease); any personality claims jobs atomically (lease/fencing columns in *all* backends); per-process serialised writer + bounded `SQLITE_BUSY` retry. There is **no** file-lock single-writer model and **no** `--no-lock` blob mode — do not reintroduce either.
- **SSRF**: fetch path = resolve-once, reject mixed answers, pinned-IP connect + SNI verify, per-redirect revalidation. Render path = all Chromium traffic through the Nyx filtering proxy/Fetch interception (Chromium does not inherit fetch guards).
- **Prompt injection**: page content is `source_trust: untrusted_web_content` — it never authorises tools, credentials, scopes, private hosts, or `evaluate`. Consequential MCP actions use elicitation (form mode in v1; secrets never via MCP form).
- **Identities never merge**: owner (interactive CLI/loopback), provisioned agent principals (stdio `nyx mcp --agent <name>`; `--as-owner` TTY-only), server API-key principals. Dangerous powers need grant scopes (`net:private`, `credential:use`, `session:evaluate`, … — matrix in `security-and-compliance.md` §10).
- **Profiles**: persistence mechanism is undecided pending Spike S3; only cookie+localStorage restore is claimed, IndexedDB experimental. Credentialed profiles never share a browser process or mount over external endpoints without attestation.
- Optional MCP ops (`answer`, `search`) are **always advertised** and return `configuration_required` (HTTP 503) until configured — never hide them.
- Live view transport is WebSocket (`WS /v1/sessions/{id}/view`, ticketed), single input owner. CLI `session watch` is v1.1.
- Webhooks via API are **HTTPS only**; `file:`/`command:` handlers are owner-local config only (argv array, no shell).
- Version floors (Dec 2026): Rust MSRV ≥1.88, Python **3.11+**, Node **supported LTS only (22/24/26)**. Chromiumoxide 0.9.x is pre-1.0/quiet since Apr 2026 — pin exactly, vendor budget exists.
- Research figures in `01-research/` are a **13 Dec 2026 verified snapshot**: re-verify before quoting any price/star/legal claim externally. Legal posture: *hiQ* is narrow (9th Cir. preliminary stage, ended in consent judgment against hiQ) — never cite it as settled nationwide law. `strategy-challenges.md` proposals citing Common Crawl/Wayback/BiDi include their verified caveats inline; reuse them, don't re-derive.

## Editing & verification (docs-only)

- Match the surrounding file's spelling (suite mixes artefacts/artifacts); write new prose in British English. Keep relative links and `§` references valid when moving sections — § numbers are load-bearing.
- After edits run: local-link check, fence-balance check, and a stale-marker sweep. Compact version:

```bash
python3 - <<'PY'
import re, pathlib
root = pathlib.Path('.')
bad = [(str(p), m.group(1)) for p in sorted(root.rglob('*.md'))
       for m in re.finditer(r'\[[^\]]*\]\(([^)]+)\)', p.read_text(errors='replace'))
       if not m.group(1).startswith(('http','#','mailto:'))
       and m.group(1).split('#')[0] and not (p.parent/m.group(1).split('#')[0]).resolve().exists()]
print('broken links:', bad)  # extraction-spec placeholder image examples are intentional false positives
print('unbalanced fences:', [str(p) for p in root.rglob('*.md') if p.read_text().count(chr(96) * 3) % 2])
PY
grep -rn '421 configuration\|only advertised\|--no-lock\|CDP-ish\|make gen\|Nyq Studio' --include='*.md' . | grep -v 'AGENTS.md'  # expect: no hits
```

- Prefer counted, asserted text replacements over blind rewrites; each batch should report replacement counts. No local builds/tests exist to run — say so rather than inventing commands.
- User-level rules still apply: no builds/tests on this machine, verify external facts via primary sources (they change fast), ask before genuine product decisions not already locked above.
