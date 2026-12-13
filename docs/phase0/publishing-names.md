# Nyx — Publishing names decision (Phase 0, 13 Dec 2026)

**Decision owner:** project owner (ShinZero), recorded at Phase 0.
**Supersedes:** the placeholder distribution names used during scaffolding
(`nyx` on PyPI, `@nyx/sdk` on npm), which probes showed to be unavailable
or unclaimable (`trademark-preliminary.md`, same date).

## Decision

| Surface | Public name | Status / evidence (13 Dec 2026) |
|---|---|---|
| Binary + GitHub repo | `nyx` (`20Youssef10/nyx`, private → public at Phase 1 0.1) | Repo exists; bare `github.com/nyx` login is someone else's, which is fine |
| PyPI distribution | **`nyx-py`** (import name stays `nyx`) | `pypi.org/pypi/nyx-py/json` → 404 (free). `nyx` itself is taken (Tor monitor); `nyx-sdk`/`nyx-engine` also free — `nyx-py` chosen to mirror the `nyx-js` language split |
| npm | **`@nyx-js/sdk`** | `@nyx-js/sdk` → 404 (package free); scope `@nyx-js` is an npm org the owner already controls. Bare `nyx` npm is taken (2014 blogging platform); `@nyx` scope appears held by an unrelated account — not used |
| crates.io | `nyx-*` crate names as-is (`nyx-iface`, …) | `nyx-iface`, `nyx-sdk`, `nyx-py` → 404 (free); bare `nyx` taken (2.2.3). Crates stay `publish = false` in v1 (spec: Rust-as-library is not a v1 commitment) |
| Docker image | **`nyx-js/nyx`** | Docker Hub user/org `nyx-js` probed 404 on 13 Dec 2026 (looks registrable); **owner action: register the `nyx-js` Docker Hub org** before first image publication. Until then images are built locally only |
| Homebrew/docs domains | — | Deferred to Phase 4 release work |

## Rationale

- The language-suffix split (`nyx-py` / `@nyx-js/sdk`) is clearer than
  `nyx-sdk` everywhere and matches the owner's existing `nyx-js` npm org.
- Import names are unaffected: Python stays `import nyx`, TypeScript stays
  `import { Nyx } from "@nyx-js/sdk"`.
- Scoped npm name prevents impersonation squatting on the SDK surface.

## Follow-ups (pre-publication gates, not Phase 0 blockers)

1. Owner registers Docker Hub org `nyx-js` and claims `nyx-js/nyx`.
2. Professional trademark clearance (USPTO/EUIPO/company registers;
   NYM Technologies "NYX" lead first) — see `trademark-preliminary.md`.
   This record settles *registry availability*, not trademark rights.
3. Do **not** placeholder-publish `nyx-py`/`@nyx-js/sdk` before clearance;
   names were verified free on 13 Dec 2026 and are re-probed at publication.
4. Flip `sdks/nyx-ts/package.json` `"private": true` only at publication.

Recorded in ADR-0002 (decision point 4) and ADR-0010/ADR-0003/api-spec /
repo-structure / risks R14.
