//! `nyx-monitors` — change watching (Phase 2).
//!
//! Planned responsibilities (architecture §2): watch sets, SimHash and
//! structured diffing, monitor events dispatched through `nyx-jobs`
//! webhooks (the one permitted platform→platform edge, webhook dispatch
//! only). Phase 0 ships only this skeleton.

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-monitors";
