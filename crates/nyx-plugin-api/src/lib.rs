//! `nyx-plugin-api` — plugin *types* only: the v1 internal strategy slot.
//!
//! In v1 there is no external plugin runtime: extraction strategies are
//! internal Rust implementations selected through the `plugin:<id>` slot
//! (FR-43a). The WASM Component Model host (`nyx-plugin-runtime`,
//! FR-43b, ADR-0009) lands in Phase 5 behind these same types. This crate
//! therefore carries trait/type definitions and nothing else — no engine
//! dependencies beyond `nyx-iface` types (architecture §2).

use nyx_iface::ExtractSpec;

/// Outcome of one strategy-slot attempt. `None`-equivalent exhaustion of
/// the ladder is represented by the caller, never by invented fields:
/// missing stays missing (extraction-spec §3).
#[derive(Debug, Clone, PartialEq)]
pub enum SlotOutcome {
    /// The slot produced a record value (schema validation happens in
    /// `nyx-extract`, outside the slot).
    Produced(serde_json::Value),
    /// The slot declines; the ladder continues.
    Declined,
}

/// The internal strategy slot. Implementations are chosen by
/// `ExtractSpec.strategy == "plugin:<id>"` in v1; the same trait shape is
/// what the v2 WASM host will expose across the component boundary.
pub trait StrategySlot {
    /// Stable slot identifier (the `<id>` in `plugin:<id>`, and the
    /// `strategy` stamp written into provenance).
    fn id(&self) -> &'static str;

    /// Attempt extraction for one page snapshot.
    ///
    /// `html` is the snapshot bytes; `spec` is the caller's extraction
    /// request. Implementations must be pure functions of their inputs
    /// (determinism contract, api-spec §10) and must never invent fields
    /// that are absent from the page.
    fn extract(&self, html: &str, spec: &ExtractSpec) -> SlotOutcome;
}
