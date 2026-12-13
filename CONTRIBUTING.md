# Contributing to Nyx

Thanks for considering a contribution. Nyx is Apache-2.0 with **no CLA, ever**
(ADR-0002): instead we use the Developer Certificate of Origin (DCO).

## Sign-off (required)

Every commit must carry a sign-off line:

```bash
git commit -s -m "feat(iface): add map operation"
```

By signing off you certify the DCO 1.1 terms (you wrote it or have the right
to submit it under Apache-2.0). CI rejects unsigned commits.

## Workflow

1. Fork, branch from `main`, keep changes focused; one concern per PR.
2. Match the gate locally or in CI, in this order:
   `just lint` → `just test` → `just gen` (generated artefacts are committed;
   `just gen` must leave a clean tree).
3. Interface changes are atomic: one PR touching `nyx-iface`, the generated
   OpenAPI/MCP artefacts, both SDKs' models, and tests together (ADR-0010).
   Dependency direction is machine-checked (`scripts/check-deps.py`):
   surfaces → `nyx-iface` → platform → engine → store.
4. Behaviour-changing work needs tests: unit, golden (byte-identical outputs,
   `bench/corpora/golden/`), and contract tests across surfaces.
5. British English for docs and user-facing strings; `snake_case` JSON fields.

## Ground rules from the specs

- `nyx-iface` stays serde/schemars-only by default (no tokio, no engine deps).
- Page content is `untrusted_web_content` — never let it authorise anything.
- Stealth capability lives only in the separate `nyx-erebus` sidecar, never
  in the default binary (ADR-0008).
- No network calls home: the engine must function fully offline (NFR-9).

## Reporting bugs / security

Bugs: open an issue with repro steps and `nyx doctor` output.
Security: see [`SECURITY.md`](SECURITY.md) — please do not open public issues
for vulnerabilities.

## Releases

Lockstep `vX.Y.Z` tags from `main` (ADR-0010). Only maintainers cut releases;
see `docs/phase0/PHASE0.md` for the current phase gates.
