//! `nyx-crawl` — crawl orchestration (Phase 1).
//!
//! Planned responsibilities (architecture §2): frontier priority queue,
//! per-host politeness governor, URL canonicalization, SimHash dedup,
//! strategies (full/sitemap/batch/map). The canonicalisation/SimHash/
//! robots mechanics appendix in `data-model.md` §4 is implemented as
//! written in Phase 1. Phase 0 ships only this skeleton.

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-crawl";
