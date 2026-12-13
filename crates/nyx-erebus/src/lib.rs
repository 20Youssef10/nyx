//! `nyx-erebus` — OPTIONAL stealth sidecar (Phase 5, counsel-gated).
//!
//! **This crate is workspace-excluded and is never linked into the default
//! `nyx` binary** (ADR-0008). It ships as a separate native artefact the
//! operator installs and explicitly enables; core code never imports it.
//! Integration is only via the local sidecar protocol (`nyx-plugin-api`
//! types) posed against interceptor traits owned by `nyx-fetch` /
//! `nyx-render`; erebus never patches core and never bypasses `nyx-fetch`
//! egress policy. Scope of the v0 cut (roadmap Phase 5): proxy routing,
//! patched-runtime adapter, and CAPTCHA-solver adapters/BYO solver
//! accounts — built only after the Phase 5 counsel-review gate.
//!
//! Phase 0 ships only this contract stub.

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-erebus";
