//! `nyx-auth` — principals, keys, scopes, budgets, audit (Phase 2).
//!
//! Three principal kinds, never merged (security-and-compliance §10):
//! interactive owner (CLI/loopback), provisioned agent principals
//! (`nyx mcp --agent <name>`), and server API-key principals. Dangerous
//! powers require grant scopes (`net:private`, `credential:use`,
//! `session:evaluate`, …). Phase 0 ships only this skeleton.

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-auth";
