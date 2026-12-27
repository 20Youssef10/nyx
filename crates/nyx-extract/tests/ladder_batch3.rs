//! Phase 3 Batch 3 ladder completion tests: heuristic learning
//! determinism (same frozen inputs ⇒ byte-identical artefact and
//! identical `recipe_hash`), recipe application on a held-out
//! page, recipe file roundtrip + rejection matrix, and the
//! `plugin:<id>` internal slot shape (registered in-tree test
//! strategy proves the slot; unregistered ids are honest
//! `configuration_required`).

use std::sync::Arc;

use nyx_extract::{
    extract_record, extract_record_runtime, extract_record_with_recipe, learn_recipe,
    parse_recipe_json, recipe_to_json, snapshot_id_for_html, validate_recipe, LearnInput, Recipe,
    SlotOutcome, StrategySlot, StrategySlotRegistry,
};
use nyx_iface::ExtractSpec;

fn template_page(name: &str, price: &str, sku: &str) -> String {
    format!(
        "<html><body><main><h1>{name}</h1><dl>\
         <dt>Price</dt><dd>{price}</dd>\
         <dt>SKU</dt><dd>{sku}</dd></dl></main></body></html>"
    )
}

fn schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "required": ["name", "price", "sku"],
        "properties": {
            "name": {"type": "string"},
            "price": {"type": "number"},
            "sku": {"type": "string"}
        }
    })
}

fn training_inputs() -> Vec<LearnInput> {
    [
        ("Alpha Widget", "1.50", "AW-1"),
        ("Beta Widget", "2.50", "BW-2"),
        ("Gamma Widget", "3.50", "GW-3"),
    ]
    .iter()
    .map(|(name, price, sku)| {
        let html = template_page(name, price, sku);
        LearnInput {
            snapshot_id: snapshot_id_for_html(&html),
            html,
        }
    })
    .collect()
}

#[test]
fn learner_is_byte_deterministic_and_recipe_applies_to_held_out_page() {
    let inputs = training_inputs();
    let first = learn_recipe(&inputs, &schema()).expect("learn first");
    let second = learn_recipe(&inputs, &schema()).expect("learn second");
    // Byte-identical artefact (serialised form) and hash.
    assert_eq!(
        recipe_to_json(&first).unwrap(),
        recipe_to_json(&second).unwrap()
    );
    assert_eq!(first.recipe_hash, second.recipe_hash);
    assert_eq!(first, second);
    validate_recipe(&first).expect("learned recipe validates");
    // Learned fields are css locators only — never plugin/llm/semantic.
    for (field, spec) in &first.fields {
        assert_eq!(spec.strategy, "css", "field {field} strategy");
        assert!(
            spec.support.ends_with("/3"),
            "field {field}: {}",
            spec.support
        );
    }
    assert_eq!(first.source_snapshots.len(), 3);

    // Held-out page (same template, unseen values) via the pinned recipe.
    let held_out = template_page("Delta Widget", "4.50", "DW-4");
    let out = extract_record_with_recipe(&held_out, None, &schema(), "heuristic", Some(&first));
    assert_eq!(out.records.len(), 1, "validation: {}", out.validation);
    let record = &out.records[0];
    assert_eq!(record.provenance.strategy, "heuristic");
    assert_eq!(
        record.provenance.recipe_hash.as_deref(),
        Some(first.recipe_hash.as_str())
    );
    assert_eq!(record.data["name"], "Delta Widget");
    assert_eq!(record.data["price"], 4.5);
    assert_eq!(record.data["sku"], "DW-4");

    // Double-run determinism of application outputs.
    let again = extract_record_with_recipe(&held_out, None, &schema(), "heuristic", Some(&first));
    assert_eq!(
        serde_json::to_string(&out.records).unwrap(),
        serde_json::to_string(&again.records).unwrap()
    );
}

#[test]
fn recipe_file_roundtrip_and_rejection_matrix() {
    let recipe = learn_recipe(&training_inputs(), &schema()).expect("learn");
    let text = recipe_to_json(&recipe).unwrap();
    let parsed: Recipe = parse_recipe_json(&text).expect("roundtrip parse");
    assert_eq!(parsed, recipe, "export/import roundtrip is lossless");

    // Tampered hash pin.
    let mut tampered = recipe.clone();
    tampered.recipe_hash =
        "sha256:0000000000000000000000000000000000000000000000000000000000000000".to_string();
    assert!(validate_recipe(&tampered).is_err());

    // Unknown strategy id.
    let mut unknown = recipe.clone();
    unknown.fields.get_mut("price").unwrap().strategy = "telepathy".to_string();
    let err = validate_recipe(&unknown).expect_err("unknown strategy must reject");
    assert!(err.contains("allowlist"), "{err}");

    // Plugin strategy is never a legitimate recipe field.
    let mut plugin = recipe.clone();
    plugin.fields.get_mut("price").unwrap().strategy = "plugin:evil".to_string();
    assert!(validate_recipe(&plugin).is_err());

    // Script-bearing artefact (extra key at top level).
    let mut value = serde_json::to_value(&recipe).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .insert("evaluate".to_string(), serde_json::json!("1+1"));
    assert!(parse_recipe_json(&value.to_string()).is_err());

    // Malformed serialisation.
    assert!(parse_recipe_json("{\"recipe_id\":").is_err());
    assert!(parse_recipe_json("").is_err());
}

/// In-tree slot implementation proving the FR-43a internal slot
/// shape (no loading, no WASM — a plain Rust strategy).
struct FixedSlot;

impl StrategySlot for FixedSlot {
    fn id(&self) -> &'static str {
        "fixed-test"
    }

    fn extract(&self, _html: &str, _spec: &ExtractSpec) -> SlotOutcome {
        SlotOutcome::Produced(serde_json::json!({
            "name": "from the slot",
            "price": 9.25,
            "sku": "SLOT-1",
            "invented_by_slot": "not a schema field"
        }))
    }
}

#[test]
fn plugin_slot_registered_runs_unregistered_is_configuration_required() {
    let schema = schema();
    // Unregistered: honest typed unavailability, no records.
    let unregistered = extract_record(
        "<html><body><h1>X</h1></body></html>",
        None,
        &schema,
        "plugin:fixed-test",
    );
    assert!(unregistered.records.is_empty());
    assert!(
        unregistered.validation.contains("configuration_required"),
        "{}",
        unregistered.validation
    );

    // Registered in-tree: runs as an ordinary deterministic strategy;
    // only schema fields are projected (the slot's extra key is not
    // invented into the record).
    let mut registry = StrategySlotRegistry::new();
    registry.register(Arc::new(FixedSlot));
    assert_eq!(registry.ids(), vec!["fixed-test".to_string()]);
    let out = extract_record_runtime(
        "<html><body><h1>X</h1></body></html>",
        None,
        &schema,
        "plugin:fixed-test",
        None,
        Some(&registry),
    );
    assert_eq!(out.records.len(), 1, "validation: {}", out.validation);
    let record = &out.records[0];
    assert_eq!(record.provenance.strategy, "plugin:fixed-test");
    assert_eq!(record.data["name"], "from the slot");
    assert_eq!(record.data["price"], 9.25);
    assert!(
        !record
            .data
            .as_object()
            .unwrap()
            .contains_key("invented_by_slot"),
        "non-schema slot keys must not be invented into the record"
    );
}

#[test]
fn auto_ladder_prefers_explicit_selectors_then_ladder_order() {
    // css misses, jsonld hits: auto falls through in ladder order.
    let page = r#"<!DOCTYPE html>
<html><head><script type="application/ld+json">
{"@type":"Product","name":"Auto Widget","price":7.5,"sku":"AU-7"}
</script></head><body><main><h1>Auto Widget</h1></main></body></html>"#;
    let schema = serde_json::json!({
        "type": "object",
        "x-jsonld-type": "Product",
        "required": ["name", "price"],
        "properties": {
            "name": {"type": "string", "x-css": ".missing"},
            "price": {"type": "number"},
            "sku": {"type": "string"}
        }
    });
    let out = extract_record(page, None, &schema, "auto");
    assert_eq!(out.records.len(), 1, "validation: {}", out.validation);
    assert_eq!(out.records[0].provenance.strategy, "jsonld");
    assert_eq!(out.records[0].data["price"], 7.5);
}
