# ADR-0005: SQLite-first storage; Postgres/S3 as scale-out backends

- **Status:** Accepted (13 Dec 2026, Phase 0 gate — S2 green on CI, run 49159276378)
- **Date:** 2026-12
- **Deciders:** Nyx project owner + planning suite

## Context

Nyx persists jobs, pages, snapshots, datasets, schedules, monitors, principals, and
audit events. The incumbent patterns:

- Apify invented the model that matters (datasets, request queues, KV stores as platform
  primitives) but it is closed and metered (compute-units, prepaid expiry).
- Crawl4AI in OSS mode has "unnamed storage per run" with exports; the server mode
  keeps storage per-instance; no cross-engine story.
- Firecrawl self-host keeps Redis/Postgres in its stack for queues — meaningful ops
  burden before first crawl.

The laptop story demands: zero-config, zero-daemon, crash-safe storage in the single
binary (ADR-0003). The team-server and cluster stories demand: shared durable state,
leases, and object storage. The same *logical* model must serve both (data model is a
product feature — datasets are user-visible entities, not internal rows).

## Decision

1. **SQLite (WAL) is the default engine** for all state, living at `~/.nyx/nyx.db`,
   with **content-addressed blobs on local disk** (`~/.nyx/blobs/…`). Zero external
   dependencies for local operation. Concurrency rules per `data-model.md` §6 (**no process file-lock** — SQLite WAL
   arbitrates): each process serialises its own writes, retries `SQLITE_BUSY` with
   backoff before failing retryable (`storage_busy`), any personality claims queued
   jobs atomically while alive (lease/fencing columns in **all** backends), and only
   `nyx serve` fires schedules (scheduler lease). This execution model is
   Spike-S1-gated (Phase 1 entry) and is not asserted as proven by this ADR's
   acceptance.
2. **One storage trait, three backends**: `SQLite` (default), `Postgres` (state) +
   `S3-compatible object store` (blobs) for server/cluster mode. No code path in callers
   changes; config selects the backend. Lease columns (`lease_owner`, `lease_until`, `heartbeat_at`, `fencing_token`) exist in **all** backends (SQLite claims are guarded updates; PG cluster claims use `SELECT … FOR UPDATE SKIP LOCKED`). Backends land in Phase 2 with `nyx-server`; cluster workers follow in Phase 4.
3. **Blobs are always content-addressed** (sha256) regardless of backend — snapshot
   cache, dedup, monitor diffs, and artifact idempotence all depend on this (`data-
   model.md` §4).
4. **Redis is not required.** Cluster mode uses Postgres for frontier/queue leases
   (SELECT … FOR UPDATE SKIP LOCKED); Redis is an optional accelerator a user may add
   for frontier hot paths, never a prerequisite. This is the "Postgres is already
   there" simplification: server-mode operators almost always have PG anyway.
5. Migrations are versioned and run automatically on binary upgrade, with a backup and
   a documented rollback; `nyx store gc` handles blob GC with LRU + reference rules.

## Consequences

**Positive:**

- Local-first is real: `nyx` on a laptop is a complete product with durable state,
  resumable jobs, and crash safety (WAL) — no daemons.
- One data model across topologies; datasets/snapshots behave identically locally and
  at cluster scale (export, dedup, monitors).
- SQLite's reputation in this class of tool is now strong (embedded analytics-class
  workloads); 100k-page crawls stay comfortable (NFR-6) with blobs off the DB.
- Team adoption path: `nyx serve --mode server` + Postgres config flip; no migration
  tooling beyond the automatic schema set.

**Negative / costs:**

- SQLite concurrent-writer discipline: WAL multi-process model (per-process serialised writer, atomic claims, bounded `SQLITE_BUSY` retry then retryable `storage_busy` — no degraded blob-only mode)
  and validated by Spike S1 (Phase 1) rather than asserted; `serve`, when running, is preferred executor and sole scheduler.
  This is a real constraint but bounded and documented.
- Blob GC complexity (reference tracking across jobs/datasets/monitors) — engineering
  cost accepted for cache correctness; `--dry-run` first-class.
- ClickHouse-class analytics for big datasets deferred behind the trait (brainstorm
  §E4) — export to Parquet covers the interim need.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| Postgres-required always | Kills zero-config laptop mode; first-crawl friction contradicts the wedge |
| Files/JSONL only | Cannot express jobs/schedules/monitors/principals with integrity; no resumability |
| Embedded RocksDB/redb | No SQL surface for the query patterns (dataset cursors, monitor diffs, audit queries); SQLite's tooling ecosystem wins for operators (they can inspect the DB with standard tools) |
| Redis-backed queue default | Extra daemon for laptop mode; PG leases are sufficient and PG is present in the topology where clusters matter |

## References

- `../03-specs/data-model.md` (schemas, content addressing, GC, locking)
- `../03-specs/architecture.md` §7 (storage & data path), §4 (topologies)
- ADR-0003 (single binary), ADR-0010 (monorepo — migrations owned centrally)
