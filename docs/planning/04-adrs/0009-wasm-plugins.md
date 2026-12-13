# ADR-0009: WASM Component Model as the plugin runtime ("actors without Docker")

- **Status:** Accepted (13 Dec 2026, Phase 0 gate — S2 green on CI, run 49159276378)
- **Date:** 2026-12
- **Deciders:** Nyx project owner + planning suite

## Context

The platform tier needs an extension mechanism: custom extraction logic, pipeline
stages, custom delivery, site-specific glue. The field's precedent:

- **Apify's Actors** — Docker containers as the plugin unit. Powerful (any runtime,
  any dependency) but heavy: container cold starts, image distribution/registry,
  compute-unit metering, and an execution model that requires someone's datacenter.
  Apify's own CU economics exist substantially because actors are containers.
- Firecrawl ships "plugins" only as cloud-hosted integrations; Crawl4AI's extension
  story is Python-level (strategies/classes in-process); Browser Use extends via
  Python/TS APIs.

Nyx's constraints make Docker-actors incoherent: local-first single binary (ADR-0003),
no metered compute (ADR-0002), and a security posture that must sandbox third-party code
on user laptops (security doc). At the same time, the community must be able to extend
in *any* language (Rust-only extension would throttle ecosystem growth — the classic
graveyard of excellent-but-monoculture tools).

The WASM Component Model (wit-bindgen/wasmtime) has matured into exactly this niche:
language-agnostic components with **uneven toolchain maturity** (Rust first-class; Python via `componentize-py`; JS/TS via `jco`; Go only via TinyGo/`componentize-go` — upstream Go emits core modules, not components), millisecond
instantiation, deterministic execution, and capability-scoped host functions.

## Decision

**The v2 (Phase 5) plugin runtime is WASM components (wasmtime host in
`nyx-plugin-runtime`, GA per FR-43b); v1 ships only the internal `plugin:<id>` trait
slot and host-interface types in `nyx-plugin-api` (FR-43a) — no external code runtime
and no wasmtime in the v1 binary.** Exposing capability-scoped host interfaces:

1. **Plugin unit** = a content-hashed WASM component (a signature is **required** for indexed/official distribution — pinned publisher keys with rotation/revocation; unsigned hash-only components are local-development only and load with a loud warning) declaring:
   entry points (extraction strategy, pipeline stage, delivery sink, session action
   hook), capabilities (fetch, storage read/write, clock, random), and resource caps
   (fuel/bytes/wall-clock). Discovery: `~/.nyx/plugins/` + lockfile pinning versions
   (supply-chain hygiene: hashes pinned, updates explicit).
2. **Host functions are narrow and capability-gated**: a plugin gets network access
   only if `fetch` granted (and then only through the politeness/SSRF-guarded fetcher);
   storage only via dataset append APIs; never ambient filesystem/process. **Incompatible combinations are refused at load**: `secrets.<alias>` together with `fetch`/network egress, and `secrets.<alias>` together with session-action hooks (a plugin that can both read a secret and send it out is an exfiltration channel by construction).
3. **Plugin types**: v1 ships only the internal `plugin:<id>` trait slot (`extractor` strategies implemented in-process by the core team). GA types (v2/Phase 5): `extractor` (joins the extraction ladder as
   `plugin:<id>` strategy — ADR-0006), `chunker`, `filter`, `webhook formatter/
   delivery`, `session action` (custom verbs beyond core action language), and
   `monitor` post-processor.
4. **"Actors without Docker"**: an Apify-style recipe (input schema, runs, appends to
   dataset, scheduled) is expressible as job + WASM plugin running locally in the same
   process — a marketplace pattern *without* the marketplace's infrastructure or take
   rate. Distribution is via the project-operated plugin index from Phase 5 (owner
   decision, 13 Dec 2026: read-only, hash-/signature-pinned, with a publisher-key
   registry (rotation/revocation) and a published AUP/abuse process; operating it is
   an owned operations commitment, not a maybe). Until then, discovery is local
   (`~/.nyx/plugins/` + lockfile pinning, point 1).
5. **Resource honesty**: fuel/memory caps enforced by the host; plugin faults degrade
   to clear errors (`plugin.error` events) with the job continuing where safe
   (pipeline stages marked failed, not the whole run).

## Consequences

**Positive:**

- Extension in any language, sandboxed by construction, instant in-process — the
  ecosystem story that lets the community do the long tail (site-specific parsers,
  delivery targets, transforms) without the core team scaling.
- Direct answer to Apify's actor model with dramatically lighter mechanics; scheduled
  plugin jobs give no-code users the actor pattern locally.
- Capability model gives enterprises a reviewable security story for third-party code
  (this is what makes a *platform* (not just a library) adoptable in VPCs).
- Deterministic fuel/caps fit the budget/quota primitives (principals pay budgets for
  what plugins actually consume — honest metering for *agents* only, never for money).

**Negative / risks:**

- WASM Component Model is newer machinery: toolchain versions, WIT interface evolution,
  wasmtime upgrades. Mitigation: narrow WIT surface (few interfaces, stable-versioned),
  CI matrix testing components built from Rust/Python/TS templates (Go template experimental until it passes the same capability tests). Pin wasmtime + wit-bindgen + guest toolchains to **one** WASI snapshot and re-verify the choice at Phase 5 GA design: wasmtime ships monthly majors (v51 by Nov 2026) and mismatched WIT pins fail instantiation.
- Some plugin ideas genuinely need native code (heavy parsers, browser-adjacent hooks) —
  the escape hatch is the out-of-process sidecar pattern over a local protocol
  (brainstorm §J4), documented but discouraged; kept out of v1.
- Plugin authoring has learning cost; mitigated by templates in
  Rust/Python/TypeScript (Go experimental until it passes the same capability tests)
  and first-class examples in `plugins/`.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| Docker actors (Apify model) | Contradicts local-first/single-binary; registry+ops burden; the compute-metering machinery that makes Apify's economics necessary |
| Embedded Lua/JS scripting | Easier authoring but weaker sandbox/dependency story; JS engine in-process is slower to isolate than WASM and lacks language reach |
| Native dynamic libraries (dylibs) | Security nightmare (unsandboxed native code on user machines); versioning/ABI pain |
| Out-of-process gRPC sidecars only | Heavier deployment (process supervision), worse latency; kept as escape hatch, not the primary pattern |

## References

- `../01-research/competitive-analysis.md` §2 (Apify actor model + CU economics)
- `../02-vision/brainstorm.md` §10 (Decision J option analysis)
- `../03-specs/architecture.md` §2 (`nyx-plugin-runtime`), §8 (security)
- `../05-engineering/security-and-compliance.md` §4 (sandbox/capability policy)
- ADR-0006 (plugin-as-strategy), ADR-0008 (erebus plugs in here)
