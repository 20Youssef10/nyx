//! `nyx-store` — storage traits and backends (Phase 1 SQLite; Phase 2
//! Postgres/S3).
//!
//! Planned responsibilities (architecture §2, data-model.md): storage
//! trait with SQLite (default, WAL), Postgres (state), and S3-compatible
//! blob backends; content-addressed blobs (`sha256:…` refs in the DB);
//! versioned migrations; two-phase GC. Lease/fencing columns exist in
//! *all* backends; writes are serialised per process with bounded
//! `SQLITE_BUSY` retry (Spike S1). There is deliberately **no** file-lock
//! single-writer model and **no** `--no-lock` blob mode.
//! Phase 0 ships only this skeleton.

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-store";
