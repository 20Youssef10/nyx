# ADR-0002: Apache-2.0 license, zero monetization, no dual-licensing

- **Status:** Accepted (13 Dec 2026, Phase 0 gate — S2 green on CI, run 49159276378)
- **Date:** 2026-12
- **Deciders:** Nyx project owner + planning suite

## Context

The owner mandates: fully open source, no monetization. Within OSS, the field's license
choices have visible consequences:

- **Firecrawl is primarily AGPL-3.0** (its SDKs and some UI components are MIT). The research documents the fallout: GitHub issue
  (#1964) asking whether it can be self-hosted as an internal microservice — closed by maintainers directing the question to the company rather than answering on the merits — and
  third-party comparisons listing "AGPL on the core engine means a legal chat before
  self-hosting" among the top managed-route complaints. AGPL protects a commercial cloud
  moat — which we do not have and do not want.
- **Crawl4AI, Browser Use, Stagehand, steel-browser are Apache-2.0/MIT-class** and
  reap frictionless enterprise adoption (internal use, bundling, forks) — none of them
  monetize the license boundary.
- Dual-licensing schemes (open core + commercial OEM) require a CLA and a legal entity;
  they are monetization machinery, explicitly out of scope.

The remaining question is whether Apache-2.0 or AGPL ("contribute back protection") fits
Nyx's goals. Community contribution pressure is a *want*; adoption friction is a *kill
risk* for a tool whose whole thesis is "the engine agents grow up on."

## Decision

1. **Apache-2.0** for the entire monorepo (engine, server, CLI, MCP, SDKs, Studio UI,
   deploy manifests, docs).
2. **Zero monetization as policy**: no paid tiers, no SaaS of our own, no marketplace
   commissions, no "enterprise license," no feature flags tied to payment. Accepted
   sustainability channels: donations, sponsorship, community support only. If a hosted
   service ever emerges, it must be a separate entity/brand so the OSS core's
   no-incentive purity is preserved (noted as an explicitly rejected future in
   `../02-vision/brainstorm.md` §1).
3. **DCO (Developer Certificate of Origin)** instead of a CLA — contributions stay
   provenance-clean without copyright assignment machinery. No CLA, ever.
4. Trademark note: "Nyx" is a common word; trademark search is a **Phase 0 exit criterion**;
   the license choice is not affected. **Fallback (owner decision, 13 Dec 2026): if the search finds a conflicting mark, or the `nyx` PyPI/npm/Docker names are unavailable, the project renames before first public publication** — while a rename is still cosmetic, not architectural. The private
   development repository may keep the name `nyx`; the public distribution names
   (PyPI, npm, Docker) must be settled and recorded here before first public
   publication. (Preliminary probes, 13 Dec 2026: bare `nyx` is taken on PyPI, npm
   and crates.io — see the Phase 0 trademark record in `docs/phase0/`.)
   **Owner decision (13 Dec 2026): public distribution names are PyPI `nyx-py`
   (import name `nyx`), npm `@nyx-js/sdk` under the owner's `nyx-js` org, crates
   `nyx-*` (verified free), Docker `shinzero/nyx` (owner's Docker Hub account) —
   evidence and rationale in `docs/phase0/publishing-names.md`. Professional
   trademark clearance remains a pre-publication gate.**

## Consequences

**Positive:**

- Enterprises can embed/bundle Nyx with zero legal review — directly attacks the AGPL
  friction documented for Firecrawl; removes the adoption tax on the primary wedge
  (self-hosted agent web access).
- Vendors of agents/platforms can bundle Nyx as a default local web engine without
  license fear — the distribution flywheel (goal 4 of "surpassing") is license-enabled.
- Community contributions require no CLA; DCO keeps provenance; no dual-license
  complexity in the release pipeline.

**Negative / accepted costs:**

- Competitors can fork and run hosted Nyx-as-a-service commercially. Accepted: OSS
  survival depends on execution and community, not license walls; our "defensible"
  asset is benchmarked quality + ecosystem (plugins, SDKs, agent integrations), not
  legal moats. History in this market: Crawl4AI (Apache) thrives under the same terms.
- No revenue from the project constrains long-term maintenance — mitigated by scope
  discipline (single monorepo, small expert core, plugin-first extension) and the
  roadmap's maintenance-cost realism (`../06-delivery/risks.md`).

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| AGPL-3.0 (Firecrawl) | Maximizes contribute-back but imposes the exact legal-chat friction we criticize; protects a cloud moat we don't have |
| MIT (Browser Use style) | Perfectly viable; Apache-2.0 chosen for the explicit patent grant + NOTICE framework, slightly better enterprise posture; effectively equivalent in spirit |
| MPL-2.0 (file-level copyleft) | Middle ground, but license novelty is adoption friction of its own |
| Dual license + CLA (open-core) | Monetization machinery; owner ruled out monetization |

## References

- `../01-research/competitive-analysis.md` §1 (AGPL friction, issue #1964), §3 (Apache
  incumbents)
- `../02-vision/product-vision.md` §8 (non-goals), §9 (definition of surpassing)
- `../06-delivery/risks.md` (sustainability risks)
