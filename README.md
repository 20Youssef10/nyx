<p align="left"><img src="brand/nyx-logo.png" alt="Nyx logo" width="120"></p>

# Nyx

> **The night crawler.**
>
> Nyx (Νύξ, Greek goddess of the night) is a fully open-source, agent-native web
> data engine: it crawls, scrapes, extracts, and acts on the web — locally or
> self-hosted — through one Rust binary, one HTTP API, one CLI, one MCP server,
> and SDKs. **100% free, forever, with no monetisation**: no accounts, no
> telemetry, no paid tiers.

## Status

**Phase 0 (Foundation) — started 13 Dec 2026, in a private repository.**
There is no public release yet and nothing to install. Phase 0 delivers the
monorepo skeleton, the `nyx-iface` operation set with the Spike S2
five-surface projection proof, CI, and the fixture/golden harness; see
[`docs/phase0/PHASE0.md`](docs/phase0/PHASE0.md) for the live exit-criteria
tracker. The full design suite is in [`docs/planning/`](docs/planning/README.md)
(the `research-docs/` tree is its pre-move source; see that README).

Planned once Phase 1 lands (not available yet):

```bash
nyx scrape https://example.com          # URL → clean Markdown
nyx crawl https://example.com/docs      # polite site crawl → dataset
nyx mcp --agent my-agent                # stdio MCP for agent CLIs
nyx serve                               # REST + MCP + Studio on :7410
```

## Principles

1. **Local-first.** Everything works offline on one machine; no Nyx-operated
   hosts are ever contacted. `nyx` alone is a complete product.
2. **Free forever.** Apache-2.0, no accounts, no credits, no rate limits
   imposed by us, no upsell (ADR-0002).
3. **Agent-native.** MCP is a first-class surface; agents get identity,
   scopes, and budgets.
4. **Deterministic by default.** Extraction is LLM-free first; LLMs are
   opt-in bring-your-own-key strategies.
5. **Polite by default.** robots.txt honoured, per-host rate limits,
   conditional requests — with explicit override knobs for authorised use.
6. **One engine, every surface.** CLI, REST, MCP, SDKs, and Studio drive the
   same `nyx-iface` operation set.
7. **Benchmarked in public.** Superiority claims are only made when NyxBench
   results back them.

Render-path containment is TCP-only: HTTP(S)/WebSocket browser
traffic goes through Nyx's filtering proxy; WebRTC/QUIC UDP egress
is **not** contained and `network_isolated` remains unclaimed
(Phase 3 Batch 0 spike verdict — see `SECURITY.md` and
`docs/phase3/spike-r1-netns.md`).

## Layout

| Path | What |
|---|---|
| `crates/` | Rust workspace: `nyx-iface` (operation set, source of truth), engine crates, `nyx-server`, `nyx-mcp`, `nyx-cli` (the `nyx` binary) |
| `sdks/` | Python (`nyx-py`, import `nyx`) and TypeScript (`@nyx-js/sdk`) clients — generated models + hand-written helpers; they locate the binary via `NYX_BINARY`/PATH and never touch the DB |
| `bench/` | NyxBench corpora, fixture site + fixture server, golden outputs |
| `docs/planning/` | The design suite (vision, specs, ADRs, engineering, delivery) |
| `docs/phase0/` | Phase 0 execution tracker, ADR review, trademark check |

`nyx-erebus` (stealth sidecar) and `nyx-plugin-runtime` (WASM host, v2) are
workspace-excluded source stubs — see ADR-0008/ADR-0009.

## Development

Canonical commands live in the [`justfile`](justfile) (`just lint`, `just test`,
`just gen`). CI (GitHub Actions) is the verification path: formatted,
clippy-clean, dependency-direction-checked, and `just gen` must produce a
clean diff. Contributions are under the Developer Certificate of Origin —
see [`CONTRIBUTING.md`](CONTRIBUTING.md). Security reports:
[`SECURITY.md`](SECURITY.md).

## Storage backends

SQLite + local files work offline by default. Set
`NYX_DATABASE_URL=postgres://…` for a Postgres state backend and
`NYX_BLOB_BACKEND=s3` (with `NYX_S3_BUCKET`, optional
`NYX_S3_ENDPOINT`/`NYX_S3_REGION`, credentials via the usual AWS env
vars) for S3-compatible blob storage; `nyx doctor` reports the
selected pairing. See `docs/phase2/PHASE2.md` §Batch 5 for the full
env reference.

## Licence

Apache-2.0 — see [`LICENSE`](LICENSE) and [`NOTICE`](NOTICE). No CLA, ever
(ADR-0002). The word-mark is under trademark review (Phase 0 exit criterion);
the license choice is not affected.
