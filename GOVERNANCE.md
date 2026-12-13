# Nyx governance

**Phase 0: owner-led.** The project owner (ShinZero) is sole maintainer and
decider. Decisions are recorded as ADRs in `docs/planning/04-adrs/` (MADR
format). ADRs are *Proposed* until accepted at a phase-exit gate; after
acceptance they change only by superseding ADR via RFC.

## RFC process (from Phase 0)

1. Open a GitHub Discussion or issue titled `RFC: <title>` describing the
   proposal, alternatives, and consequences.
2. For ADR-level changes, land the discussion as a new ADR file in
   *Proposed* state in the same PR that implements nothing yet.
3. Maintainer accepts/amends at the relevant phase gate; the PR flips the
   status line and links the evidence (CI runs, spike results).

## Roles over time

Solo-owner governance holds through v1.0 unless maintainer capacity changes;
the trigger-based review at each phase exit (`docs/phase0/PHASE0.md`,
roadmap expansion gates) decides when co-maintainers are adopted, and this
file is amended accordingly. Sustainability is donations/sponsorship only —
no monetisation, no CLA (ADR-0002).
