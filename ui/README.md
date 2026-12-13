# Nyx Studio (ui/)

Bundled web dashboard, served by `nyx-server` under `/ui` (repo-structure.md).
Locked stack: Vite + React, built to `dist/` and embedded in the server
binary's static assets. Studio is Phase 2 work (roadmap): runs viewer,
dataset browser + CSV export, schedule editor, monitor list.

Phase 0 ships only this placeholder manifest — no scaffolded app, no CI ui
job yet. Forms in v1 are hand-built for the six core operations and
parity contract-tested against the `nyx-iface` schemas (architecture §6.5).
