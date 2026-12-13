//! `nyx-plugin-runtime` — WASM Component Model host (v2 GA, Phase 5).
//!
//! **Workspace-excluded until Phase 5** (ADR-0009, FR-43b): in v1 only the
//! internal `nyx-plugin-api` strategy slot exists, and v1.0 exit must not
//! depend on wasmtime. When GA lands, this crate hosts sandboxed WASM
//! components with capability grants (fetch/store/extract via `nyx-iface`
//! ops only), a single pinned WASI snapshot, hash/signature pinning, and
//! per-plugin resource caps. Unsigned components remain local-dev only.
//!
//! Phase 0 ships only this contract stub.

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-plugin-runtime";
