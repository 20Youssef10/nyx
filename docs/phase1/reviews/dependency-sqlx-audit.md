# Dependency audit — `sqlx` 0.8.6 / RUSTSEC-2026-0459 in `libsqlite3-sys`

- **Date:** 14 December 2026
- **Type:** read-only dependency assessment and decision memo. No code, manifests or
  lockfile were changed for this report; no local builds were run (per repo policy,
  Rust verification runs on GitHub Actions).
- **Scope:** the failing `cargo-audit` Security workflow
  (`.github/workflows/security.yml` lines 24–28, `rustsec/audit-check@v2` against the
  committed `Cargo.lock`, lock commit `95890da`, 13 Dec 2026), the pinned `sqlx`
  0.8.6 → `sqlx-sqlite` 0.8.6 → `libsqlite3-sys` 0.30.1 chain, and the three actual
  usage files: `crates/nyx-store/src/lib.rs`,
  `crates/nyx-store/tests/spike_s1.rs`,
  `crates/nyx-store/src/bin/nyx-s1-harness.rs` (the harness uses `nyx-store` only;
  it contains no direct `sqlx` calls). A repo-wide search confirms no other crate
  calls `sqlx` at HEAD (`71b0d9a`).
- **External access date:** every web figure below was accessed **14 Dec 2026**;
  source URL + date are given inline.

## Decision summary (for the owner)

**Recommendation: option (a) — upgrade `sqlx` to 0.9.1 and raise the workspace
`rust-version` floor from 1.89 to 1.94, in one dedicated change, before Phase 1 exit.**

- Option (b) is arithmetically impossible: `sqlx-sqlite` 0.8.6 requires
  `libsqlite3-sys ^0.30.1`, so the patched ≥0.39.0 cannot be selected on the 0.8 line
  (evidence in §3b).
- Option (c), switching to the system SQLite (`sqlite-unbundled`), would not clear
  the lockfile-version-based audit failure on 0.8.6 and would break the
  local-first single-binary deployment assumption (evidence in §3c).
- Option (d), a temporary audit-ignore, is viable only as a short bridge (expiry
  ≤30 days); it leaves the vulnerable bundled SQLite compiled in and buys little
  now that the MSRV cost is at its lifetime minimum (pre-release, nothing published
  under the 1.89 floor) (§3d, §4).
- Expected code breakage from 0.8.6 → 0.9.1 on *our* surface is **low, plausibly
  zero** (§3a): of the 0.9 breaking changes, the two that touch our call sites
  (`SqlSafeStr` on `query*()`, and the `SqliteValue`/`SqliteValueRef` restrictions)
  are satisfied by the way Nyx already writes SQL and decodes rows. This must still
  be proven by the CI compile + Spike S1 suite, not assumed.
- The real cost is the MSRV floor change 1.89 → 1.94, itemised in §4. CI is
  unaffected (the pinned toolchain is 1.100.1); the cost falls on future
  from-source builders on rustc 1.89–1.93, of whom there are currently none who
  hold a promise from us.

## 1. The vulnerability — RUSTSEC-2026-0459

### 1.1 What it is

- **Advisory:** RUSTSEC-2026-0459, "`libsqlite3-sys` via C SQLite CVE-2026-119375",
  category `memory-exposure`; reported 30 Oct 2026, issued 9 Nov 2026. Source:
  https://rustsec.org/advisories/RUSTSEC-2026-0459.html (accessed 14 Dec 2026).
- **Affected:** `libsqlite3-sys` **0.6.0 up to (not including) 0.39.0** when built
  with the `bundled` feature; **patched: ≥0.39.0**. The OSV record encodes exactly
  this range (`introduced: 0.6.0`, `fixed: 0.39.0`). Sources:
  https://api.osv.dev/v1/vulns/RUSTSEC-2026-0459 (accessed 14 Dec 2026);
  https://rustsec.org/advisories/RUSTSEC-2026-0459.html (accessed 14 Dec 2026).
- Our locked `libsqlite3-sys` **0.30.1** (`Cargo.lock` lines 1335–1343, checksum
  `2e99fb…`) sits squarely inside the affected range. The bundled SQLite in
  0.39.0 is 3.54.0 and in 0.39.1 is 3.54.1; 0.39.0 was published 24 Oct 2026 and
  0.39.1 on 25 Oct 2026 (https://crates.io/api/v1/crates/libsqlite3-sys,
  accessed 14 Dec 2026). Later releases exist — 0.40.0 (11 Nov 2026) and 0.41.0
  (10 Dec 2026), same source — but note §3a: sqlx 0.9.1's bound excludes 0.41.0.
- **Root cause (SQLite upstream):** SQLite < 3.54.0 returns uninitialised
  page-cache memory when a process opens a database together with a sibling
  `-wal` file whose header declares a *smaller page size* than the database.
  WAL recovery never cross-checks the two page sizes; the read path short-reads
  the frame into a full-size pager buffer without zero-filling the tail, and
  page-cache buffers are recycled without zeroing. A record on the affected page
  declaring a payload longer than the frame actually supplied then surfaces the
  recycled tail bytes through ordinary SQL. The reporter verified this on
  SQLite 3.53.4 (x86-64 Linux) with a canary marker leaking from one table's
  cached pages into another table's query result; the bug report also notes the
  disclosed bytes can include internal pointer material. Source:
  https://sqlite.org/bugs/info/2026-08-17T15:54:41Z (accessed 14 Dec 2026).
- **Severity:** CVSS 4.0 score **6.8 (MEDIUM)**,
  `AV:L/AC:L/AT:N/PR:N/UI:P/VC:H/VI:N/VA:N/SC:N/SI:N/SA:N` — local vector, low
  complexity, no privileges, passive user interaction; confidentiality impact on
  the vulnerable system **High**, integrity and availability **None** on both the
  vulnerable and subsequent systems. Source:
  https://rustsec.org/advisories/RUSTSEC-2026-0459.html (accessed 14 Dec 2026).
- **Bundled-sqlcipher caveat (not us):** the advisory notes `bundled-sqlcipher`
  in 0.39.x still bundles affected SQLite 3.53.4 via `sqlcipher-src`. Nyx does
  not enable any sqlcipher feature (workspace features at `Cargo.toml` line 53;
  no `sqlcipher` string anywhere in `crates/nyx-store/`), so this does not apply.
  Source: https://rustsec.org/advisories/RUSTSEC-2026-0459.html (accessed 14 Dec 2026).

### 1.2 Are we actually running the vulnerable code? Yes — `bundled` is on

Two independent pieces of local evidence, either sufficient alone:

1. `sqlx` 0.8.6's `sqlite` feature expands to
   `["_sqlite", "sqlx-sqlite/bundled", "sqlx-macros?/sqlite"]`, and the workspace
   enables `features = ["sqlite", …]` (`Cargo.toml` line 53). Source:
   https://crates.io/api/v1/crates/sqlx/0.8.6 (accessed 14 Dec 2026).
2. The lockfile's `libsqlite3-sys` 0.30.1 entry lists the `cc` crate among its
   dependencies (`Cargo.lock` lines 1339–1343) — `cc` is what compiles the
   bundled C SQLite sources in the `bundled` feature (feature definition
   `"bundled": ["cc", "bundled_bindings"]` in
   https://crates.io/api/v1/crates/libsqlite3-sys/0.40.0, accessed 14 Dec 2026).

So Nyx ships SQLite compiled from the `libsqlite3-sys` copy, not a system
library, and §1.1 applies to the running binary, not merely to the audit graph.

### 1.3 Realistic exploitability for our local store

The advisory's own scoping sentence is the whole ballgame: *"Only a process that
opens a database file, with its `-wal`, that a less trusted party could have
written is exposed."*
(https://rustsec.org/advisories/RUSTSEC-2026-0459.html, accessed 14 Dec 2026.)

**All of the following must hold for exploitation:**

1. The victim process opens a database file **and its sibling `-wal` file**,
   both crafted by a less-trusted party (valid magic, salts and checksums;
   WAL header page size smaller than the database page size; a frame whose
   record over-declares its payload length).
2. Prior queries in the same process have populated/recycled the page cache, so
   there is interesting stale content to leak.
3. A subsequent ordinary read touches the affected page, and the leaked bytes
   land in a value the victim process actually uses or returns.

**What this means for Nyx specifically:**

- **Not exposed via web content.** Attacker-controlled data in Nyx's threat
  model arrives as JSON/text *values* bound as parameters (`?1…?n` throughout
  `crates/nyx-store/src/lib.rs`) into a database Nyx creates itself. Bound
  parameters cannot manufacture a page-size mismatch between a database and its
  WAL; there is no user-supplied SQL anywhere in the store (every statement is
  a string literal or an element of the const `SCHEMA` array, lines 121–169 and
  215). SQL injection is orthogonal to this bug: the trigger is file-level, not
  query-level.
- **Not exposed in normal operation.** `Store::connect` creates the database if
  missing at an operator-chosen local path
  (`SqliteConnectOptions::new().filename(path).create_if_missing(true)
  .journal_mode(SqliteJournalMode::Wal)…`, lines 186–191), so both the database
  and its WAL are written by the same SQLite build with matching page sizes.
  At HEAD nothing outside Spike S1 opens a Nyx database at all: the only
  production-shaped caller is the harness binary taking the DB path from its own
  CLI argument (`nyx-s1-harness.rs` line 32), and the tests use fresh temp files.
  There is no import/restore/open-supplied-database feature.
- **Exposed if and when the precondition is introduced:** any future feature
  that opens a database bundle Nyx did not itself create — restore-from-backup,
  shared/synced data directories, sample datasets, support bundles, or a
  multi-user host where another local user can write the database directory
  (hence AV:L/PR:N). The crafted files would also need to match the Nyx schema
  closely enough that Nyx's fixed SELECTs read the poisoned page back; the
  schema is public code, so that is no barrier once such a feature exists.
  The leaked bytes would be recycled page-cache content of the *victim*
  process — in Nyx terms, whatever previous pages held (job specs, event
  payloads, dataset keys previously read or written in that process), never
  data the attacker supplied directly.
- **No integrity/availability/code-execution impact from this bug alone**
  (CVSS VI:N/VA:N on both systems; §1.1). The SQLite bug report's ASLR-escalation
  remark depends on combining the disclosure with a *second, separate* FTS5
  heap-overflow defect; `nyx-store` uses no FTS5 (no match for
  `fts|FTS|load_extension|deserialize|migrate` in the crate). That is scoping
  information, not a mitigation to rely on.

**Assessment:** likelihood today ≈ negligible (precondition absent by design);
impact if the precondition is ever introduced = medium (confidentiality of
in-process prior database content, CVSS 6.8). The correct reading is therefore
not "ignore it" but "fix it before any feature opens a database Nyx did not
create" — and since the fix is cheap now (§3a, §4), fix it now.

## 2. Current dependency state (local evidence)

| Item | Value | Evidence |
|---|---|---|
| Workspace pin | `sqlx = { version = "0.8.6", default-features = false, features = ["sqlite", "runtime-tokio", "tls-rustls-ring-webpki"] }` | `Cargo.toml` line 53 (comment lines 51–52 record the deliberate 0.8 pin) |
| Resolved tree | `sqlx`/`sqlx-core`/`sqlx-macros`/`sqlx-sqlite` all 0.8.6; `libsqlite3-sys` **0.30.1** | `Cargo.lock` lines 2392–2495, 1335–1343 |
| Workspace MSRV floor | `rust-version = "1.89"` (all member crates inherit it) | `Cargo.toml` line 30; every `crates/*/Cargo.toml` has `rust-version.workspace = true` |
| Pinned toolchain | channel `1.100.1` | `rust-toolchain.toml` line 6 |
| Health of targets | sqlx: 0.8.6 (19 May 2025) → 0.9.0 (21 May 2026) → 0.9.1 (18 Nov 2026); licences unchanged (`MIT OR Apache-2.0` for sqlx/sqlx-sqlite, `MIT` for libsqlite3-sys) | https://crates.io/api/v1/crates/sqlx/0.9.1, https://crates.io/api/v1/crates/sqlx-sqlite/0.9.1, https://crates.io/api/v1/crates/libsqlite3-sys/0.40.0 (all accessed 14 Dec 2026) |

**Our used `sqlx` surface** (exhaustive, by search of the three files):

- `SqliteConnectOptions::{new, filename, create_if_missing, journal_mode(Wal), busy_timeout, foreign_keys}`
  and `SqlitePoolOptions::{new, max_connections, connect_with}` (`lib.rs` lines 186–195; tests lines 479–484, 539–544).
- `sqlx::query` / `query_scalar` / `query_as` with `.bind(...)`, `.execute(...)`,
  `.fetch_one(...)`, `.fetch_optional(...)`, `.fetch_all(...)` (`lib.rs` *passim*;
  tests lines 194, 239, 244, 351, 388–399, 445, 461, 516, 571, 644–652).
- `Row::get` by column name and by index, always decoding **once per column** to
  an owned `String`/`i64` (`lib.rs` lines 283, 339–342, 446, 535, 566–591, 632);
  `QueryResult::rows_affected()` on writes only (lines 396, 434, 607).
- `sqlx::Error::Database(db)` with `db.code()`/`db.message()` for busy detection
  (lines 91–100); `sqlx::SqliteConnection::connect_with` + manual
  `BEGIN EXCLUSIVE`/`ROLLBACK` via `query(...).execute(&mut holder)` in tests only
  (lines 482–513, 542–566). No transaction API, no `RawSql`, no macros
  (`query!`), no migrations, no `SqliteValue` handling anywhere in the crate.

## 3. Options, with evidence

### 3a. Upgrade `sqlx` to 0.9.x + raise workspace `rust-version` to 1.94 — **recommended**

**Why it fixes the audit.** sqlx 0.9.1 declares `rust_version: "1.94.0"`
(https://crates.io/api/v1/crates/sqlx/0.9.1, accessed 14 Dec 2026; same for
sqlx-sqlite 0.9.1: https://crates.io/api/v1/crates/sqlx-sqlite/0.9.1,
accessed 14 Dec 2026), matching the 0.9.0 changelog's MSRV announcement
(https://raw.githubusercontent.com/launchbadge/sqlx/main/CHANGELOG.md,
accessed 14 Dec 2026). Crucially, sqlx-sqlite 0.9.1 re-ranges its
`libsqlite3-sys` requirement to **`>=0.30.1, <0.41.0`**
(https://crates.io/api/v1/crates/sqlx-sqlite/0.9.1/dependencies,
accessed 14 Dec 2026; the 0.9.1 changelog lists the three bound-bumps that got
it there — #4402 allow 0.38.x, #4502 allow 0.39.x, #4525 allow 0.40.x —
in https://raw.githubusercontent.com/launchbadge/sqlx/main/CHANGELOG.md,
accessed 14 Dec 2026). A fresh resolve should therefore pick **0.40.0**
(published 11 Nov 2026; https://crates.io/api/v1/crates/libsqlite3-sys,
accessed 14 Dec 2026), which is inside the patched range, and `libsqlite3-sys`
0.40.0 itself only needs rustc 1.88.0 (https://crates.io/api/v1/crates/libsqlite3-sys/0.40.0,
accessed 14 Dec 2026) — the 1.94 floor is sqlx's, not the sys crate's. Note
0.41.0 (10 Dec 2026, same crates.io source) is *excluded* by the `<0.41.0`
bound; that is fine (0.40.0 already satisfies the RustSec fix range) and a
future sqlx patch will presumably raise the bound as it did three times in 0.9.1.

**API differences that touch our surface** (from the 0.9.0/0.9.1 changelog,
https://raw.githubusercontent.com/launchbadge/sqlx/main/CHANGELOG.md,
accessed 14 Dec 2026; the changelog is the migration record — docs.rs failed
to build sqlx-sqlite 0.9.1, https://docs.rs/sqlx-sqlite/0.9.1/sqlx_sqlite/options/struct.SqliteConnectOptions.html,
accessed 14 Dec 2026, so API presence was verified against the tagged v0.9.1
source instead):

| 0.9 change | Our usage | Expected effect |
|---|---|---|
| #3723: all `query*()` take `impl SqlSafeStr`, implemented **only** for `&'static str` (+ `AssertSqlSafe` wrapper) — https://raw.githubusercontent.com/transact-rs/sqlx/v0.9.1/sqlx-core/src/sql_str.rs (accessed 14 Dec 2026) | Every call site passes a string literal, except `lib.rs` line 215 `sqlx::query(stmt)` where `stmt` iterates the `const SCHEMA: [&str; 6]` (line 121) and is therefore `&'static str` | **No change expected.** The one site to watch on the CI compile is line 215; if the compiler cannot prove `'static` there, wrapping that single call in `AssertSqlSafe(stmt)` (with the audit comment the trait exists to force) is the whole fix. |
| #3928: `SqliteValue` is now `!Sync`, `SqliteValueRef` is `!Send`, and a value decoded as TEXT/BLOB errors if re-decoded as another type — https://raw.githubusercontent.com/transact-rs/sqlx/v0.9.1/sqlx-sqlite/src/value.rs (accessed 14 Dec 2026) | We never hold `SqliteValue`/`Ref`s; `Row::get<T>` decodes each column exactly once to owned `String`/`i64`; where two columns are read they are distinct columns (`lib.rs` lines 566–571, 587–591); `query_as` tuples and `query_scalar` decode once per column | **No change expected.** No double-decode of any column exists in the crate. |
| #3928: SQLite extension loading becomes `unsafe`; new gated features `sqlite-deserialize`, `sqlite-load-extension`, `sqlite-unlock-notify` — tagged source https://raw.githubusercontent.com/transact-rs/sqlx/v0.9.1/sqlx-sqlite/src/options/mod.rs (accessed 14 Dec 2026) | No extension/deserialize use (grep: none) | No breakage. **Feature hygiene:** in 0.9.1 the convenience `sqlite` feature now also enables `sqlite-deserialize` and `sqlite-load-extension` (https://crates.io/api/v1/crates/sqlx/0.9.1, accessed 14 Dec 2026), capabilities Nyx never calls. Prefer explicit `features = ["sqlite-bundled", "sqlite-unlock-notify", "runtime-tokio", "tls-rustls-ring-webpki"]` to preserve the 0.8-era surface (in 0.8.6 `unlock_notify` was forced on by sqlx-sqlite's dependency features, §3b; `extension()` is an `unsafe fn` in 0.9.1, tagged source above). If the busy tests regress without the convenience feature, fall back to plain `"sqlite"` and record why in the PR. |
| #3957/#3960: `SqliteArguments`/`Arguments` lifetimes deleted ("do not borrow bound values") | Binds borrow closure-local owned values; every query is rebuilt per retry attempt inside `retry_busy` and executed before the locals drop | Compatible — strictly more permissive. No stored `Query` objects exist to invalidate. |
| #3821: deprecated `runtime-*-native-tls`/`-rustls` combo features deleted | Workspace uses separate `runtime-tokio` + `tls-rustls-ring-webpki`; both still exist in 0.9.1 (https://crates.io/api/v1/crates/sqlx/0.9.1, accessed 14 Dec 2026) | No change. |
| #3383 `Migrate` trait rework; #3613 `RawSql` gains `DB` parameter; #3674 `Cow` decode lifetime unlinking | No migrate/RawSql usage; decode targets are `String`/`i64` only | None. |
| 0.9.1 #4306: read-only statements now return 0 from `rows_affected()`-style change counts; #4473/#3981: transaction-depth accounting fixed on SQLite auto-rollback | `rows_affected()` read only on INSERT/UPDATE (lines 396, 434, 607); tests drive `BEGIN EXCLUSIVE`/`ROLLBACK` manually on a raw connection; no sqlx transaction API | Behaviour change noted, none expected to bite. **The busy/lock tests are the canary** and must pass in CI. |

Presence of everything else we use was verified in the tagged v0.9.1 source:
`SqliteConnectOptions::{filename, create_if_missing, journal_mode, busy_timeout, foreign_keys}`
(https://raw.githubusercontent.com/transact-rs/sqlx/v0.9.1/sqlx-sqlite/src/options/mod.rs,
accessed 14 Dec 2026), `SqlitePoolOptions::{new, max_connections, connect_with}`
(https://raw.githubusercontent.com/transact-rs/sqlx/v0.9.1/sqlx-core/src/pool/options.rs,
accessed 14 Dec 2026), `Connection::connect_with`
(https://raw.githubusercontent.com/transact-rs/sqlx/v0.9.1/sqlx-core/src/connection.rs,
accessed 14 Dec 2026), `Row::get` (https://raw.githubusercontent.com/transact-rs/sqlx/v0.9.1/sqlx-core/src/row.rs,
accessed 14 Dec 2026), and `Error::Database`/`DatabaseError::{code, message}`
(https://raw.githubusercontent.com/transact-rs/sqlx/v0.9.1/sqlx-core/src/error.rs,
accessed 14 Dec 2026).

**Breakage estimate: low — zero code changes expected, one possible one-line
change** (`AssertSqlSafe` at `lib.rs` line 215) if inference disappoints.
Confidence is medium-high and explicitly provisional: this assessment ran no
builds (repo policy), so the CI compile under the pinned 1.100.1 toolchain is
the proof, and it is cheap to obtain.

### 3b. Bump `libsqlite3-sys` alone within sqlx 0.8.6 — impossible

`sqlx-sqlite` 0.8.6's dependency on `libsqlite3-sys` is
**`req: "^0.30.1"`, `default_features: false`, features
`["pkg-config", "vcpkg", "unlock_notify"]`**
(https://crates.io/api/v1/crates/sqlx-sqlite/0.8.6/dependencies, accessed 14 Dec 2026).
Under Cargo caret semantics for 0.x versions, `^0.30.1` admits
`>=0.30.1, <0.31.0`. There is no patched 0.30.x: the version list runs
0.30.0 → 0.30.1 (26 Jul 2024) → 0.31.0
(https://crates.io/api/v1/crates/libsqlite3-sys, accessed 14 Dec 2026), and
0.30.1 is already what the lockfile resolves. `cargo update -p libsqlite3-sys`
on the 0.8 line can therefore never reach ≥0.39.0. Mixing pieces is also
closed: `sqlx` 0.8.6 pins `sqlx-sqlite =0.8.6` and `sqlx-core =0.8.6` exactly
(https://crates.io/api/v1/crates/sqlx/0.8.6/dependencies, accessed 14 Dec 2026),
while sqlx-sqlite 0.9.1 in turn requires `sqlx-core =0.9.1` exactly
(https://crates.io/api/v1/crates/sqlx-sqlite/0.9.1/dependencies,
accessed 14 Dec 2026) — the upgrade is all-or-nothing across the sqlx family.
A `[patch.crates-io]` fork of `libsqlite3-sys` 0.39+ would fight API drift
(0.39+ is edition 2024 with a raised minimum bundled SQLite,
https://crates.io/api/v1/crates/libsqlite3-sys/0.40.0, accessed 14 Dec 2026)
and leave Nyx maintaining a forked FFI crate indefinitely. Rejected.

### 3c. Dropping `bundled` (system SQLite) — not a fix here

Mechanics: sqlx 0.8.6 offers `sqlite-unbundled` → `sqlx-sqlite/unbundled` →
`libsqlite3-sys/buildtime_bindgen` (https://crates.io/api/v1/crates/sqlx/0.8.6
and https://crates.io/api/v1/crates/sqlx-sqlite/0.8.6, accessed 14 Dec 2026).
The advisory is explicit that a system-linked build "is not affected by the
copy in this crate; its exposure is that of the system library's version"
(https://rustsec.org/advisories/RUSTSEC-2026-0459.html, accessed 14 Dec 2026).
But:

1. **CI stays red.** `cargo audit` matches lockfile *versions* against the
   advisory range [0.6.0, 0.39.0) (https://api.osv.dev/v1/vulns/RUSTSEC-2026-0459,
   accessed 14 Dec 2026); `libsqlite3-sys` would remain 0.30.1 in the lock
   regardless of linkage, so this option still needs option (d) on top.
2. **Deployment regression.** System SQLite ≥3.54.0 becomes a host
   precondition on every platform cell — including Windows, which ships no
   system `libsqlite3` by default — and the build then needs bindgen/libclang
   instead of `cc`. That contradicts the locked "local-first single binary"
   decision (repo `AGENTS.md`) for zero benefit once (a) is available.
3. `bundled` is otherwise the right default for Nyx: it pins one tested SQLite
   across the whole CI matrix. The rusqlite maintainer guidance quoted in the
   0.40.0 readme — bundled "is the right choice for most programs that control
   their own SQLite databases" — matches our case exactly
   (https://crates.io/api/v1/crates/libsqlite3-sys/0.40.0/readme,
   accessed 14 Dec 2026).

Rejected as a primary fix; retained only as a documented fallback if a future
platform cell ever mandates system linkage.

### 3d. Temporary audit-ignore with expiry — bridge only

Mechanism (either, verify on CI which the pinned action honours):

- the action's `ignore` input (comma-separated advisory IDs) —
  https://raw.githubusercontent.com/rustsec/audit-check/main/action.yml
  (accessed 14 Dec 2026); our workflow currently passes no `ignore`
  (`.github/workflows/security.yml` lines 26–28); or
- a committed `.cargo/audit.toml` with `[advisories] ignore = ["RUSTSEC-2026-0459"]`
  and `warn_unused_ignores = true` — location and format per
  https://raw.githubusercontent.com/rustsec/rustsec/main/cargo-audit/audit.toml.example
  (accessed 14 Dec 2026). The cargo-audit README's own guidance is that upgrade
  is "the first and best way" and ignores are for cases where no upgrade exists
  or the advisory demonstrably does not apply
  (https://github.com/rustsec/rustsec/blob/main/cargo-audit/README.md,
  accessed 14 Dec 2026).

Two honest caveats: the config format has **no expiry field** (see the example
above), so expiry is procedural — a dated comment beside the ignore, a tracking
issue, and `warn_unused_ignores` to catch the day the upgrade lands; and here
the "does not apply" claim would be *false* in the bundled sense (§1.2) — only
the narrower claim "precondition absent in current deployment" (§1.3) is true.
If used at all: expiry **13 Jan 2027** (30 days), owner-named, and it must fall
automatically if any feature opening a non-Nyx-created database is scheduled
earlier. Given §3a's low cost, the ignore's only legitimate role is keeping the
Security workflow green for the few days an upgrade PR is in flight — not as
the decision.

## 4. Recommendation and cost

**Do (a) now, as one change, before Phase 1 exit:**

1. `Cargo.toml`: `sqlx 0.8.6 → 0.9.1`; features per §3a hygiene note
   (`sqlite-bundled` + `sqlite-unlock-notify` preferred).
2. `Cargo.toml` `[workspace.package]`: `rust-version "1.89" → "1.94"`; update
   the explanatory comments in `Cargo.toml` (lines 50–52) and
   `rust-toolchain.toml` (lines 2–4). The toolchain channel stays **1.100.1**
   — already far above the new floor, so no CI toolchain change is needed.
3. Regenerate and commit `Cargo.lock`; confirm the diff resolves
   `libsqlite3-sys` **0.40.0** (not 0.30.x, not 0.41.0) and that
   `rustsec/audit-check` goes green with no new advisories from the bumped
   transitive tree (e.g. flume 0.12, futures 0.3.32 per
   https://crates.io/api/v1/crates/sqlx-sqlite/0.9.1/dependencies,
   accessed 14 Dec 2026).
4. One breaking upgrade per change (repo guardrail): land this alone, not
   compounded with other dependency bumps.

**Cost of the MSRV floor change (1.89 → 1.94), itemised:**

- **Users:** none hold a promise yet. The workspace is `publish = false`,
  version `0.1.0`, and the 1.89 floor itself dates from 13 Dec 2026
  (`docs/phase0/PHASE0.md` line 84) — no release has ever shipped under it.
  The product spec's NFR-10 floor ("Rust MSRV ≥1.88, reviewed quarterly",
  `docs/planning/03-specs/product-spec.md` line 269) is a minimum, so 1.94
  remains compliant; the spec text should still be amended to record 1.94 as
  the operative floor so the document stays truthful. SDK consumers
  (Python/TypeScript) are unaffected: they locate a prebuilt `nyx` binary and
  never compile Rust.
- **From-source builders** on rustc 1.89–1.93 lose support. In this timeline
  1.94.0 shipped 5 Mar 2026 (https://raw.githubusercontent.com/launchbadge/sqlx/main/CHANGELOG.md,
  accessed 14 Dec 2026), so the dropped window is toolchains roughly 9–10
  months old at the time of writing — mainly distro-packaged rustc. Acceptable
  pre-1.0; revisit if a distro channel ever matters.
- **CI:** no change required (pinned 1.100.1). But there is still **no MSRV
  job** in `.github/workflows/rust.yml` (lint/test/gen only, all on the pinned
  toolchain) despite `PHASE0.md` line 84 promising one "once the lockfile is
  committed" — the 1.94 floor will be declarative until that job lands; add it
  in this change or ticket it explicitly.
- **Adjacent drift to fix in the same change:** `deploy/docker/Dockerfile`
  line 4 still says `FROM rust:1.88-bookworm` — already below today's 1.89
  floor and never CI-built in Phase 0. Bump it to a ≥1.94 builder image now
  rather than widening the drift.

**Why now rather than (d):** the floor has never been published, the code
surface is three files with no exotic APIs, CI already runs a far newer
rustc, and every month on 0.8.6 widens the gap to the maintained line (0.9.1,
18 Nov 2026). The floor only gets more expensive to raise after v1.0.

## 5. Re-verification checklist if the owner accepts (a)

All on GitHub Actions (no maintainer-machine builds), in order; stop at the
first red step — do not compound fixes into unrelated bumps.

- [ ] Lockfile diff shows `sqlx*` 0.9.1 + `libsqlite3-sys` 0.40.0; Security
      workflow (`cargo-audit`) green, RUSTSEC-2026-0459 gone, nothing new.
- [ ] `just lint` green: fmt, clippy `-D warnings`, `scripts/check-deps.py`
      (any `SqlSafeStr` compile error lands at `lib.rs` line 215 — see §3a).
- [ ] `just test` on the full OS matrix (`rust.yml` test job): all Spike S1
      tests, specifically claim-race exactly-once (multi-Store), scheduler
      exactly-once, stale-owner fencing, bounded-Busy-then-recovers and
      Busy-recovers-within-one-call (the manual `BEGIN EXCLUSIVE` path,
      §3a canary), kill-9 harness resume with zero duplicates, and
      `integrity_check == "ok"`.
- [ ] `just gen` leaves a clean tree (sqlx is internal; no `docs/api` or SDK
      artefact change expected — a diff here means something leaked).
- [ ] Feature surface inspected (`cargo tree -e features -i libsqlite3-sys`
      in CI evidence): `bundled` present; `load-extension`/`deserialize`
      absent if the explicit-features route was taken.
- [ ] Docs updated in the same PR: `Cargo.toml` + `rust-toolchain.toml`
      comments, NFR-10 operative floor, `PHASE0.md` addendum (append, don't
      rewrite history), `deploy/docker/Dockerfile` builder ≥1.94.
- [ ] MSRV job added at toolchain 1.94, or an explicit ticket filed; floor is
      not considered enforced until then.
- [ ] Old-database smoke: a database directory created by the 0.8.6 build
      opens under 0.9.1 (SQLite file format is stable across this jump; the
      kill-9 test covers new-format WAL recovery, so this only needs a
      one-off fixture check or a reasoned note in the PR).

**Watch list after landing:** sqlx-sqlite's `<0.41.0` bound excludes
`libsqlite3-sys` 0.41.0 (10 Dec 2026) until sqlx raises it — re-check on every
sqlx patch release; and re-run this audit question whenever a feature opening
a non-Nyx-created database is proposed, since that is the precondition that
would have made today's advisory live.
