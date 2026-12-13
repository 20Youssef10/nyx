# Nyx — Repository Structure (Monorepo)

> The concrete tree governing ADR-0010. Crate responsibilities are normative (see also
> `../03-specs/architecture.md` §2). Naming conventions: Rust crates `nyx-<domain>`; one
> binary crate (`nyx`) — libraries only otherwise; components named after Nyx's pantheon
> only when the concept deserves its own brand (Erebus = stealth); everything else plain.

```text
nyx/                                 # the monorepo root (this planning suite seeds docs/)
├── Cargo.toml                       # workspace: members = ["crates/*"]
├── rust-toolchain.toml              # pinned toolchain
├── justfile (canonical)              # build, test, bench, gen targets (thin wrappers)
├── .github/                         # workflows: rust.yml, sdks.yml, ui.yml, bench.yml,
│                                    #   security.yml (cargo/npm audit, SBOM, repro-build),
│                                    #   release.yml (lockstep tagging) ; CODEOWNERS
├── LICENSE                          # Apache-2.0 (ADR-0002) + NOTICE
├── CONTRIBUTING.md / GOVERNANCE.md / SECURITY.md / CODE_OF_CONDUCT.md
│
├── crates/                          # the engine (Rust workspace members)
│   ├── nyx-iface/                   # typed operation set; source of truth for all
│   │                                #   projections (REST/MCP/CLI/SDK); schemars schemas
│   ├── nyx-fetch/                   # HTTP fetcher: pooling, robots.txt, conditional GET,
│   │                                #   retries, SSRF guard, size/type guards
│   ├── nyx-render/                  # engine-agnostic BrowserRuntime trait + Chromium/CDP reference adapter (BiDi/other adapters separate),
│   │                                #   screencast, HAR, PDF; BrowserRuntime trait
│   ├── nyx-crawl/                   # frontier, politeness governor, canonicalization,
│   │                                #   SimHash dedup, strategies (full/sitemap/batch/map)
│   ├── nyx-extract/                 # sanitize → readability → markdown; extraction
│   │                                #   ladder; chunking/filtering; token estimation
│   ├── nyx-jobs/                    # queue, scheduler (cron), run lifecycle, events,
│   │                                #   webhooks (HMAC), leases (cluster)
│   ├── nyx-store/                   # storage trait + SQLite/Postgres + blob store;
│   │                                #   migrations; GC
│   ├── nyx-auth/                    # principals, keys, scopes, budgets, audit log
│   ├── nyx-monitors/                # watch sets, diffing, diff events
│   ├── nyx-plugin-api/              # plugin trait/WIT types only (v1 slot; no engine deps beyond nyx-iface)
│   ├── nyx-plugin-runtime/          # wasmtime host, WIT interfaces, capability grants (v2 GA; workspace-excluded until Phase 5)
│   ├── nyx-mcp/                     # MCP server: stdio + streamable HTTP
│   ├── nyx-server/                  # axum REST + SSE + OpenAPI gen + metrics +
│   │                                #   static Studio assets
│   ├── nyx-cli/                     # the `nyx` binary: clap, config, TTY progress
│   └── nyx-erebus/                  # OPTIONAL stealth plugin (ADR-0008): not a default
│                                    #   workspace member; built as a separate native sidecar artefact, published separately (never a Cargo feature of `nyx`)
│
├── sdks/
│   ├── nyx-python/                  # PyPI: `nyx-py` (import `nyx`) — sync+async, generated models,
│   │   ├── pyproject.toml           #   SSE/webhook helpers, embedded launcher
│   │   ├── src/nyx/…
│   │   └── tests/
│   └── nyx-ts/                      # npm: `@nyx-js/sdk` — same shape
│       ├── package.json
│       ├── src/
│       └── tests/
│
├── ui/                              # Nyx Studio (bundled into nyx-server's static dir)
│   ├── package.json                 # Vite + React build → dist/ (locked stack)
│   └── src/…                        # jobs viewer, dataset browser, session live view,
│                                    #   schedule editor, monitor list, exports
│
├── plugins/                         # plugin examples & templates (ADR-0009)
│   ├── templates/                   # rust / python / go / ts component templates
│   ├── example-extractor-rs/
│   ├── example-chunker-py/
│   └── example-webhook-fmt-ts/
│
├── deploy/
│   ├── docker/Dockerfile            # distroless-style single image: nyx serve
│   ├── docker-compose.yml           # nyx + postgres (server mode quickstart)
│   ├── k8s/                         # manifests + community helm chart (serve/worker; compose is the official quickstart — trigger-based deferral, owner decision 13 Dec 2026)
│   └── nix/                         # flake for reproducible dev env
│
├── bench/                           # NyxBench: corpora, harness, golden outputs
│   ├── corpora/                     # fixtures + consenting-target lists + robots policy
│   ├── harness/                     # rust bench runner (also exposed as `nyx bench`)
│   └── results/                     # published results (methodology + raw data)
│
├── docs/                            # user-facing docs site content (mdBook — locked)
│                                    #   self-hosting guide, plugin authoring, API ref,
│                                    #   stealth/erebus legal page, this planning suite
├── tests/                           # cross-crate integration tests + golden snapshot
│                                    #   tests + agent-loop scenario tests
└── scripts/                         # dev tooling (codegen checks, release chores)
```

## Crate boundary rules (enforced in review + CI)

1. Dependencies flow strictly: surfaces → `nyx-iface` → platform (`jobs/auth/monitors`)
   → engine (`fetch/render/crawl/extract`) → `store`. No upward edges, no lateral
   engine-to-engine shortcuts except `crawl → fetch/render` (orchestrator) and `monitors → jobs` (webhook dispatch only).
2. `nyx-iface` depends only on serde/schemars — it must be importable by generators and
   docs tooling without dragging tokio.
3. Public APIs of internal crates are `pub(crate)`-style by default; the only externally
   stable Rust APIs are `nyx-iface` types and whatever the plugin WIT surface exposes.
   Rust-as-library embedding by third parties is *not* a v1 commitment (SDKs and plugins
   are the extension surface) — avoids premature semver promises.
4. Generated code (OpenAPI, MCP tool schemas, SDK models, CLI docs) is committed for
   reviewability and diff-gated in CI ("just gen" must be clean before merge).
5. Feature flags: `default` = full local binary; `engine-only` (no server/UI) for lean
   builds; `nyx-erebus` is **never** a Cargo feature of the `nyx` binary: a workspace-excluded crate built as a separate sidecar artefact (ADR-0008).

## Versioning & release artifacts

- Tag `vX.Y.Z` → CI produces: static binaries (linux amd64/arm64, macOS universal,
  windows x64/arm64 where Chromium provides builds; cells publish as *supported* only after CI matrix proof (build + browser launch + contract tests), else labelled experimental), Docker image (multi-arch amd64+arm64), PyPI + npm SDKs (compat-pinned), Studio bundle inside
  server binary, SBOMs, checksums (+ platform signatures from Phase 4), GitHub release with changelog.
- Migrations run on startup (`nyx serve` / first CLI use) with pre-backup and rollback
  docs; migration versions tracked in `nyx-store`.
- `nyx doctor` self-diagnoses: binary version, browser runtime status, storage health,
  network egress (nothing to phone home to — checking *absence* is the point), config
  validity, plugin integrity.

## CI stages (path-filtered)

| Trigger | Jobs |
|---|---|
| `crates/**` | fmt + clippy (deny warnings), unit tests, integration tests, golden snapshot tests, coverage, cargo-audit, MSRV check |
| `sdks/**` | SDK unit/type tests against latest released binary (contract tests via openapi-driven mocks + live `nyx serve` container) |
| `ui/**` | lint + build + smoke against server API |
| `bench/**` or nightly | NyxBench subset gates (markdown fidelity, extraction F1, throughput floors) — regression blocks release |
| `plugins/**` | plugin template build matrix (rust/python/go/ts), sandbox escape tests, capability-denial tests |
| release tag | reproducible builds + signing + SBOM + artifact publish (ADR-0003 NFR-9) |
