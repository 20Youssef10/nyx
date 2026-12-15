# Phase 2 Batch 0 — probe spikes

> Dated **15 Dec 2026**. Method: crates.io API, docs.rs, PyPI JSON API and
> the MCP specification site, accessed 15 Dec 2026 — primary sources only,
> no facts quoted from memory. Workspace constraint applied throughout:
> Rust MSRV floor **1.94** (`Cargo.toml` `rust-version`), licence rule D1
> (Apache-2.0/MIT-compatible only, verified per crate). Each probe ends
> with a verdict (adopt / defer / reject), evidence URLs + access date,
> and the fallback if the adoption fails later. No code was written.

## Summary

| Probe | Verdict | Key figure |
|---|---|---|
| S6 Elicitation/MRTR (rmcp) | **Adopt** (server-side; client-conditional at runtime) | rmcp 3.13.0 has `elicitation` + `request-state` features; MRTR examples upstream |
| Parquet writer | **Adopt** `parquet` 60.2.0, feature-trimmed | Apache-2.0, rust 1.88, updated 2026-11-21 |
| Cron | **Adopt** `croner` 5.0.2 (replaces architecture §2's `cron-schedule`) | MIT, rust 1.85, updated 2026-12-10 |
| `object_store` (S3) | **Adopt** pinned `0.14.2` | MIT/Apache-2.0, rust 1.85; 0.14.3 needs rust 1.95 > floor 1.94 |
| Postgres dialect | **Proceed** (WS4 plan viable) | 10 tables, 57 query sites; RETURNING/ON CONFLICT already PG-shaped |
| Python transport | **Adopt** `httpx` (D5 satisfied) | 0.29.0, BSD-3-Clause, requires-python ≥3.10 |
| Studio embed | **Adopt** `rust-embed` 8.14.0 | MIT, rust 1.80, `axum-ex` feature matches axum 0.8 |

## S6 — Elicitation / MRTR in rmcp 3.13

**Evidence (accessed 15 Dec 2026).**

- crates.io `rmcp` 3.13.0 (published 2026-12-09, Apache-2.0, rust_version
  1.88): feature set includes **`elicitation`** (pulls `dep:url`) and
  **`request-state`** (pulls `dep:hmac`, `dep:zeroize`, `base64`), plus
  `transport-streamable-http-server` — <https://crates.io/api/v1/crates/rmcp/3.13.0>
- docs.rs `rmcp` 3.13.0 model index contains `InputRequiredResult`,
  `requestState`/`RequestState`, MRTR and elicitation types —
  <https://docs.rs/rmcp/3.13.0/rmcp/model/>
- rust-sdk README (main): server-side `ctx.peer.elicit::<T>()` and
  `elicit_url(...)` with `elicit_safe!` schema whitelisting; client-side
  `ClientHandler::create_elicitation()` matched on
  `ElicitRequestParams::FormElicitationParams` / `UrlElicitationParams`
  against declared `ClientCapabilities::elicitation`
  (`with_form` / `with_url`); examples
  `examples/servers/src/elicitation_stdio.rs`,
  `elicitation_enum_inference.rs`, `mrtr.rs` —
  <https://github.com/modelcontextprotocol/rust-sdk>
- rust-sdk README MRTR section: a server answers `tools/call` with
  `InputRequiredResult` + opaque `requestState` (SEP-2322); the SDK
  **only forwards it to peers that negotiated 2026-07-28 or newer** —
  older peers get a protocol error. `requestState` is untrusted: use
  `RequestStateCodec` (HMAC-sealed, `request-state` feature) or keep
  state server-side with an opaque handle. Client helpers
  (`call_tool`) drive MRTR automatically up to `DEFAULT_MRTR_MAX_ROUNDS` (10).
- MCP 2026-07-28 elicitation spec: form mode = flat JSON-Schema subset
  (string/number/boolean/enum, multi-select arrays only); servers **MUST
  NOT** request sensitive information via form mode; clients declare
  `elicitation` in `_meta.io.modelcontextprotocol/clientCapabilities` per
  request (empty object ≡ form only); servers **MUST NOT** send modes the
  client did not declare —
  <https://modelcontextprotocol.io/specification/2026-07-28/client/elicitation>

**Conclusion.** A form-mode elicitation gate for spike tools
(`principal_create/revoke`, `webhook_register`, `dataset_export`,
`dataset_reprocess`, `monitor_create` with webhook) is implementable in
`nyx-mcp` on rmcp 3.13: enable `elicitation` + `request-state`, return
`InputRequiredResult` with an HMAC-sealed `requestState` binding
(principal, op, parameter hash, expiry), and execute only on the
accept round. **Client caveats:** the client must declare the
`elicitation` capability and implement `create_elicitation`; this probe
obtained **no primary-source transcript of ≥2 named real clients**
honouring it — that remains a Batch 4 acceptance artefact (live client
smoke), not a Batch 0 blocker. Nyx must pre-check declared capabilities
and **fail closed** (`elicitation_unavailable`, `api-spec.md` §4.3/§8)
when absent, never emitting MRTR into the void.

**Verdict: adopt** (Nyx-side; runtime-conditional on client capability).
**Fallback (D2):** Studio confirmation UI as the manual path; privileged
MCP actions refuse without it. Kill criterion from the plan is **not**
triggered at server-API level.

## Parquet writer

**Evidence (accessed 15 Dec 2026).**

- `parquet` 60.2.0 (apache/arrow-rs, published 2026-11-21, **Apache-2.0**,
  rust_version **1.88** ≤ 1.94): features include `arrow` (default),
  `async` (futures+tokio), codecs (snap/brotli/flate2/lz4/zstd),
  `object_store` — <https://crates.io/api/v1/crates/parquet/60.2.0>
- docs.rs 60.2.0 `SerializedFileWriter` streaming API (`next_row_group`) —
  <https://docs.rs/parquet/60.2.0/parquet/file/writer/struct.SerializedFileWriter.html>
- `parquet2` 0.17.2: Apache-2.0 but **last published 2023-04-13** — unmaintained —
  <https://crates.io/api/v1/crates/parquet2/0.17.2>

**Conclusion.** Adopt `parquet` **feature-trimmed**: `default-features =
false` + `async` + the codecs we ship, avoiding the default Arrow stack
(arrow-array/arrow-buffer/arrow-data/…). The export schema is Nyx-owned
and primitive (`seq`, url, dedup_key, payload JSON as binary/string,
timestamps) — no Arrow types needed; a small schema-mapping layer in the
export job suffices. Streaming row-group writes keep NFR-5 (never
materialise the dataset). `cargo deny` licence verification runs at
implementation (D1).

**Verdict: adopt `parquet` 60.2.0.** **Fallback:** defer the Parquet
format (JSONL/CSV ship; FR-30 recorded met-with-residual) if binary-size
or build-time drag proves unacceptable in Batch 3. `parquet2`: **reject**
(stale).

## Cron

**Evidence (accessed 15 Dec 2026).**

- `cron_schedule` 0.3.1 (the crate behind architecture §2's
  `cron-schedule`): MIT, but **last published 2023-09-26**, blockchain
  ("NEAR") oriented, no declared rust_version —
  <https://crates.io/api/v1/crates/cron_schedule/0.3.1>
- `croner` 5.0.2: **MIT**, rust_version **1.85**, published **2026-12-10**,
  active; features `chrono` (default) / `jiff`, `find_next` API on docs.rs —
  <https://crates.io/api/v1/crates/croner/5.0.2>,
  <https://docs.rs/croner/5.0.2/croner/struct.Cron.html>
- `cron` 0.15.0: MIT OR Apache-2.0, updated 2025-01-14, chrono + chrono-tz
  deps — viable but older than croner —
  <https://crates.io/api/v1/crates/cron/0.15.0>

**Conclusion.** The plan's named dependency (`cron-schedule`) fails the
maintenance check. Adopt `croner` 5.0.2 for 5-field parsing + next-fire,
with the timezone basis (UTC per `data-model.md` timestamps; DST-local
only if a schedule explicitly asks) decided and table-tested at Batch 1.
A hand-rolled parser remains feasible (small surface) but buys DST/tz
edge-case risk for no saving — not recommended.

**Verdict: adopt `croner`.** **Fallback:** `cron` 0.15.0, then custom.
Architecture §2's dependency name is updated in Batch 1.

## object_store (S3 backend)

**Evidence (accessed 15 Dec 2026).**

- `object_store` 0.14.2 (apache/arrow-rs-object-store, published
  2026-09-15, **MIT/Apache-2.0**, rust_version **1.85**): features `aws`
  (aws-base/md-5, reqwest+rustls, aws-lc-rs), `fs` (default), `azure`,
  `gcp`, `http` — <https://crates.io/api/v1/crates/object_store/0.14.2>
- `object_store` 0.14.3 (published 2026-12-13) declares rust_version
  **1.95**, above the workspace floor 1.94 — **cannot be adopted yet** —
  <https://crates.io/api/v1/crates/object_store/0.14.3>
- docs.rs 0.14.2 `AmazonS3Builder`: `from_env()` reads
  `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` / `AWS_DEFAULT_REGION` /
  `AWS_ENDPOINT` / `AWS_ENDPOINT_URL_S3` (precedence over endpoint) /
  `AWS_SESSION_TOKEN` / web-identity role assumption; `AmazonS3ConfigKey`
  + builder setters (`with_bucket_name`, `allow_http`, …) —
  <https://docs.rs/object_store/0.14.2/object_store/aws/struct.AmazonS3Builder.html>

**Conclusion.** The crate hand-rolls SigV4 over reqwest (no aws-sdk-rust
drag) and surfaces env/config auth cleanly — exactly Nyx's
S3-compatible (incl. MinIO, via `allow_http` + custom endpoint) need.
Pin **0.14.2** (`features = ["aws"]`, fs default stays) until the
workspace MSRV floor reaches 1.95, then bump deliberately.

**Verdict: adopt `object_store` =0.14.2.** **Fallback:** thin hand-rolled
S3 PUT/GET over the existing reqwest stack if `aws-lc-rs` build
requirements break a CI cell (check at Batch 5).

## Postgres dialect inventory (`crates/nyx-store`)

Inventory method: regex sweep over `crates/nyx-store/src/lib.rs`
(15 Dec 2026) — 10 `CREATE TABLE IF NOT EXISTS` statements, 57
`sqlx::query` call sites, 2 `query_scalar`, 3 explicit `.begin()`
transactions. Workspace sqlx is currently SQLite-only
(`features = ["sqlite-bundled", …, "runtime-tokio"/"tls-rustls-ring-webpki"]`,
`Cargo.toml:60`); Batch 5 adds the `postgres` feature alongside.

| Statement group | SQLite-isms found | PG port | Effort |
|---|---|---|---|
| DDL (`SCHEMA` v1→v3 arrays) | `AUTOINCREMENT` ×1; integer bools; TEXT timestamps | `GENERATED … AS IDENTITY`; keep TEXT RFC3339 (uniform) or timestamptz — decide Batch 5; per-backend DDL arrays (plan recommendation) | Medium, one-time |
| Claims (`claim_frontier`, `_batch`, `release_frontier`, scheduler lease) | `UPDATE … WHERE url = (SELECT … LIMIT 1) RETURNING` ×10 RETURNING total; `ON CONFLICT` seq counters ×12 | PG: `SELECT … FOR UPDATE SKIP LOCKED` claim variant behind same trait method; RETURNING/ON CONFLICT are PG-native (SQLite borrowed them) | Medium |
| `complete_page` tx (pages/snapshot/dataset/frontier) | `INSERT OR IGNORE` ×12 (links); upserts | `ON CONFLICT DO NOTHING` / `DO UPDATE` | Low–medium |
| Events (`record_event`, `record_events_batch`) | seq-counter `INSERT … ON CONFLICT … RETURNING next` | Same SQL shape in PG | Low |
| Pragmas / health | `PRAGMA` ×2 (integrity_check, busy_timeout/WAL/synchronous=NORMAL) | No PG equivalent — `health()` maps per backend | Low (bounded set) |
| Placeholders | `?NNN` style counted ~202 occurrences | `$n` rewrite per statement; sqlx binds positionally in both dialects | Mechanical, wide |

Blob handling is filesystem-only today (content-addressed under
`~/.nyx/blobs`); the S3 side is the `object_store` probe above, not SQL.

**Verdict: proceed** — no structural blocker; the dialect-bound set is
small and enumerable. Per-backend versioned DDL arrays behind the
storage trait (WS4), contract suite on both backends before callers
migrate. **Fallback:** sqlx `migrate!` file sets per backend if the DDL
arrays outgrow hand-maintenance (not expected in Phase 2).

## SDK transport (Python `httpx`, TS fetch, launcher)

**Evidence (accessed 15 Dec 2026).**

- PyPI `httpx` 0.29.0: classifiers include **License :: OSI Approved ::
  BSD License** (BSD-3-Clause — permissive, licence-clean under D1);
  `requires_python >=3.10` (SDK floor is ≥3.11); core deps
  anyio/certifi/httpcore/idna — <https://pypi.org/pypi/httpx/json>
- Current stubs (in-repo): `sdks/nyx-python/pyproject.toml` declares
  `dependencies = []` (zero-dep today) and `src/nyx/__init__.py` is
  binary-discovery only; `sdks/nyx-ts/src/index.ts` likewise discovery
  only, no HTTP client yet.

**Conclusion.** One `httpx` transport serves both clients (`Client` +
`AsyncClient`, same API) — the D5 condition is met. For TS, Node LTS
22/24/26 ships a stable global `fetch`; the SSE helper consumes the
response body stream — **no new TS dependency**. Embedded launcher
design note (unchanged from plan, mechanics confirmed against stubs):
discovery `NYX_BINARY` → PATH → remote (already stubbed in both SDKs);
spawn path binds an ephemeral loopback port (bind-to-0 then hand off —
accepting the small reserve/release race), spawns `nyx serve` with a
dedicated state dir, polls `/healthz` with a deadline, and kills only
the child it spawned on exit; remote construction never touches a local
binary.

**Verdict: adopt `httpx`** for Python; **fetch-native** for TS.
**Fallback:** stdlib-only sync reference client (documented) if httpx
ever fails the licence/MSRV re-check at implementation.

## Studio embed (rust-embed vs include_dir)

**Evidence (accessed 15 Dec 2026).**

- `rust-embed` 8.14.0: **MIT**, rust_version **1.80**, published
  2026-11-11; features include **`axum-ex`** (axum 0.8 + tokio +
  mime_guess — matches workspace axum 0.8), `compression` (include-flate,
  opt-in), `debug-embed` (fs load in dev) —
  <https://crates.io/api/v1/crates/rust-embed/8.14.0>
- `include_dir` 0.7.4: MIT, rust 1.64, but **last published 2024-06-17**
  (~2.5 years stale) — <https://crates.io/api/v1/crates/include_dir/0.7.4>

**Conclusion.** Adopt `rust-embed` 8.14.0 with `axum-ex`, without
compression initially (measure binary-size delta at Batch 7; the UI
bundle is the size either way). Build contract: Vite builds `ui/dist/`
(**not committed**); CI builds the UI first, copies `dist/` into the
`nyx-server` embed path (or feeds it as a build artefact the release
build consumes), and axum serves `/ui` with SPA fallback to
`index.html` and immutable caching for hashed assets. The per-push Rust
gate never builds the UI (own `ui.yml` job).

**Verdict: adopt `rust-embed`.** **Fallback:** `include_dir` (same
contract, older crate) if rust-embed's macro build time bites.

## Follow-ups handed to later batches

- Batch 1: `cargo deny` verification for every adopted crate; update
  architecture §2 (`cron-schedule` → `croner`); sqlx `postgres` feature
  decision recorded at Batch 5 implementation.
- Batch 4: real-client elicitation transcript (≥1 named client, ideally
  2) as an artefact — Batch 0 verified the server API, not client uptake.
- Batch 5: `aws-lc-rs` build check on all claimed CI cells; MSRV-floor
  bump decision for `object_store` 0.14.3.
- Batch 7: binary-size measurement with/without rust-embed compression.
