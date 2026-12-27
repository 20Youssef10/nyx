//! `nyx-plugin-api` — plugin *types* only: the v1 internal strategy slot.
//!
//! In v1 there is no external plugin runtime: extraction strategies are
//! internal Rust implementations selected through the `plugin:<id>` slot
//! (FR-43a). The WASM Component Model host (`nyx-plugin-runtime`,
//! FR-43b, ADR-0009) lands in Phase 5 behind these same types. This crate
//! therefore carries trait/type definitions and nothing else — no engine
//! dependencies beyond `nyx-iface` types (architecture §2).

use std::collections::BTreeMap;
use std::sync::Arc;

pub use nyx_iface::ExtractSpec;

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
pub trait StrategySlot: Send + Sync {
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

/// In-process registry of strategy slots for one host (Batch 3,
/// FR-43a internal slot only). Registration is a host/composition
/// act — there is no loading, discovery, or enablement path in v1:
/// an unregistered `plugin:<id>` is `configuration_required` at
/// the extraction layer, never a silent miss. The map is a
/// `BTreeMap`, so id listings are sorted and deterministic.
#[derive(Default)]
pub struct StrategySlotRegistry {
    slots: BTreeMap<String, Arc<dyn StrategySlot>>,
}

impl StrategySlotRegistry {
    /// An empty registry (the v1 default: every `plugin:<id>`
    /// honestly unavailable until a host registers an internal
    /// implementation).
    pub fn new() -> Self {
        StrategySlotRegistry {
            slots: BTreeMap::new(),
        }
    }

    /// Register one slot implementation under its stable `id()`.
    /// Returns the id. Re-registering an id replaces the entry
    /// (host composition, not page-driven — never reachable from
    /// page content).
    pub fn register(&mut self, slot: Arc<dyn StrategySlot>) -> String {
        let id = slot.id().to_string();
        self.slots.insert(id.clone(), slot);
        id
    }

    /// Resolve `plugin:<id>` to its registered implementation.
    pub fn get(&self, id: &str) -> Option<Arc<dyn StrategySlot>> {
        self.slots.get(id).cloned()
    }

    /// Whether `id` is registered.
    pub fn contains(&self, id: &str) -> bool {
        self.slots.contains_key(id)
    }

    /// Registered slot ids, sorted (deterministic).
    pub fn ids(&self) -> Vec<String> {
        self.slots.keys().cloned().collect()
    }
}
