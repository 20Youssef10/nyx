//! `nyx-fetch` — HTTP fetcher (Phase 1).
//!
//! Planned responsibilities (architecture §2): connection pooling,
//! robots.txt client, conditional GET, retry/backoff, size/type guards,
//! and the SSRF guard (resolve-once, reject mixed answers, pinned-IP
//! connect with SNI verification, per-redirect revalidation —
//! `security-and-compliance.md`). Synchronous mirror: nothing here may
//! bypass the shared politeness governor in `nyx-crawl`.
//!
//! Phase 0 ships only this skeleton; no fetching behaviour exists yet.

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-fetch";
