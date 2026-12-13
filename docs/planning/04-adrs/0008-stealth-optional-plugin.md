# ADR-0008: Stealth/anti-detection ships as an optional, off-by-default plugin (`nyx-erebus`)

- **Status:** Accepted (13 Dec 2026, Phase 0 gate — S2 green on CI, run 49159276378)
- **Date:** 2026-12
- **Deciders:** Nyx project owner + planning suite

## Context

The anti-bot reality (research):

- Detection stacks: IP reputation, TLS/JA4+ fingerprinting, JS challenges, behavioral
  analysis, device fingerprints, plus automation tells (`navigator.webdriver`, CDP
  runtime objects, headless markers).
- Evasion tooling is commoditized OSS: nodriver, patchright, camoufox, curl_cffi — one
  2026 benchmark (7 tools, 31 Cloudflare targets, 651 verdicts) found only nodriver
  passing every gate; commercial APIs cluster at 74–99% success.
- Incumbents gate these capabilities behind paid clouds (Firecrawl/Browserbase/Steel
  cloud features; Browser Use cloud = stealth + CAPTCHA + residential at $0.06/hr) —
  the OSS tiers deliberately omit them.
- Legal reality: circumvention is the loaded term — hiQ does not settle public-data scraping under the CFAA (Ninth-Circuit preliminary-injunction posture; the case ended in a 2022 consent judgment with a permanent injunction against hiQ)
  — and *bypassing technical barriers* is the active risk vector regardless; GDPR adds
  personal-data constraints. Vendors visibly split into compliance-led vs full-stealth
  positioning.

Nyx's owner constraints: pure OSS, no metered gating — so "gate it for revenue" is off
the table. The question is only *where stealth lives* and *what the default posture is*.

## Decision

**Stealth is a separate, optional plugin crate — `nyx-erebus` — off by default, not
compiled into default builds, requiring explicit acknowledgment to enable, and
audit-stamped when active.** The core engine is **polite by default** (robots.txt
honored, identifiable User-Agent, rate limits — never marketed as "compliant":
respecting robots.txt neither grants permission nor cures contract, copyright or
privacy exposure; `security-and-compliance.md` §7), with no fingerprint spoofing
and no CAPTCHA solving in core.

Mechanics:

1. `nyx-erebus` integrates only via the local sidecar protocol (`nyx-plugin-api` types; fetch/render interceptor traits are owned by `nyx-fetch`/`nyx-render`)
   Core never imports or links it.
2. Capabilities: proxy routing (any provider; rotating/sticky/dedicated), fingerprint
   consistency manager (coherent UA/TZ/locale/fingerprint profiles — the honest,
   non-spoofing baseline lives in core profiles; spoofing depth lives here), patched
   runtime adapters (nodriver/patchright/camoufox-style builds) as pluggable runtimes
   behind the `BrowserRuntime` trait, CAPTCHA solver adapters (external service
   integrations, BYO account).
3. Enabling requires: install of the plugin + the `stealth:enable` grant scope +
   `allow_stealth = true` config acknowledgment (`security-and-compliance.md` §10) +
   the docs' plain-language legal disclaimer (user accepts
   responsibility for target-site TOS compliance). Default builds and `cargo install
   `nyx` never ship it; it is a separately-built native **sidecar artefact** (workspace-excluded crate, separate release, own README) invoked out-of-process — there is **no** Cargo feature that pulls it into the `nyx` binary.
4. Every run under stealth carries `stealth: true` in the audit record and job metadata
   — the logs are honest about what happened (an audit-grade project never lies to its
   own records).
5. Core keeps a *legitimate* set of always-on hygiene features (not stealth, just
   reality): real browser profiles (a browser *is* the fingerprint), conditional GETs,
   polite rates, cookie jar correctness — because politeness *reduces* blocks without
   any evasion.

## Consequences

**Positive:**

- Core adoptability: enterprises and compliance-sensitive users review a clean,
  no-circumvention engine — an enterprise-reviewable core that emits audit evidence for the operator's own compliance scope (Nyx confers no certification — `security-and-compliance.md` §9).
- Power users (research, authorized testing, own-site QA behind WAFs, the hard 20% of
  crawling) get the tooling locally instead of paying Browserbase/Steel — capability
  without a meter, consistent with the no-monetization ethos.
- Legal exposure is **reduced and explicit, not contained** — the disclaimer communicates risk, it does not transfer it, and a Phase 5 counsel review gates exactly which capabilities (including any CAPTCHA-solver adapters) ship: the project ships evasion as a clearly
  labeled component with user acknowledgment, the standard OSS pattern for
  dual-use tooling; audit stamps keep operational honesty.
- Plugin boundary keeps the arms race out of the core's complexity budget — stealth
  churns fast; core shouldn't.

**Negative / costs:**

- The plugin is real engineering (proxy rotation, fingerprint consistency, adapters)
  with its own maintenance treadmill; scheduled in roadmap Phase 5 as a v2 deliverable
  with a first cut of proxy routing + patched-runtime adapter + **CAPTCHA-solver adapters** (owner decision, 13 Dec 2026: included in v0 with BYO solver-service accounts, still behind the counsel-review gate).
- Some users will demand "just works" evasion in core; we say no in public, with the
  legal reasoning — a deliberate, defensible positioning cost.
- Benchmarking stealth (success rates on protected targets) must be published
  responsibly (methodology, corpora, no target-shaming) — NyxBench stealth suite runs
  against *consented* targets (own infrastructure + public benchmark sites) only.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| Full stealth in core, default on | Kills enterprise/core adoptability; concentrates legal exposure on the whole project; contradicts polite-by-default principle |
| No stealth, ever (strict-clean) | Forfeits the hard 20% to paid clouds — precisely the gated-feature pattern we criticize; users would bolt on nodriver themselves with zero guardrails/honesty |
| Stealth as a paid cloud offering | Monetization is forbidden by owner mandate |
| Stealth as compile-time feature flag in the same crate | Too easy to enable accidentally; separate crate + config acknowledgment makes the choice visible and reviewable |

## References

- `../01-research/market-and-trends.md` §2.2 (arms race), §3 (legal)
- `../01-research/competitive-analysis.md` Part 2 (substrate table: nodriver/patchright/
  camoufox/curl_cffi)
- `../02-vision/product-vision.md` §8 (non-goal 4), §5.5 (honest modularity)
- `../05-engineering/security-and-compliance.md` §7 (dual-use policy)
- ADR-0004 (runtime trait — patched runtimes plug here), ADR-0009 (plugin mechanics)
