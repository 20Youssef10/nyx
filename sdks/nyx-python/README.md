# Nyx Python SDK (Phase 0 stub)

Planned shape (api-spec §6): `from nyx import Nyx`, local launcher when no
URL is given (finds/spawns `nyx serve`), otherwise talks to a remote
`nyx serve`. Binary discovery is locked: `NYX_BINARY` env var, else `nyx`
on PATH, else remote-only mode. **No binary is bundled into the PyPI
artefact in v1**, and the SDK never touches the database directly.

Phase 0 ships only binary discovery plus a `scrape()` that shells out to
`nyx scrape --json`. Generated models land with the pinned SDK generator
at the Phase 0 S2 closure (see `docs/phase0/PHASE0.md`).

**Publication name:** `nyx-py` (decided 13 Dec 2026; import name stays `nyx`).
The bare PyPI name `nyx` is taken by an unrelated package. See
`docs/phase0/publishing-names.md`; do not publish before the trademark
clearance gate.
