//! Spike S2 contract tests (architecture §6.1): the utoipa-rendered
//! OpenAPI component schemas must agree with the schemars schemas derived
//! from the same `nyx-iface` types, per operation. Equivalence here means
//! identical property sets and identical `required` sets for the spike
//! types; deeper structural equality is pinned by the committed
//! `docs/api/openapi.json` diff gate.

use std::collections::BTreeSet;

use nyx_iface::{CrawlSpec, MapRequest, ScrapeRequest};
use serde_json::Value;

fn openapi() -> Value {
    serde_json::from_str(&nyx_server::openapi_pretty_json()).expect("openapi json parses")
}

/// Property names of a schema object, handling a direct `properties`
/// object or a single-level `allOf` wrapper (some derives wrap).
fn properties_of(schema: &Value) -> BTreeSet<String> {
    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
        return props.keys().cloned().collect();
    }
    if let Some(all_of) = schema.get("allOf").and_then(Value::as_array) {
        for member in all_of {
            let props = properties_of(member);
            if !props.is_empty() {
                return props;
            }
        }
    }
    BTreeSet::new()
}

/// `required` names of a schema object (same unwrapping as above).
fn required_of(schema: &Value) -> BTreeSet<String> {
    if let Some(req) = schema.get("required").and_then(Value::as_array) {
        return req
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
    }
    if let Some(all_of) = schema.get("allOf").and_then(Value::as_array) {
        for member in all_of {
            let req = required_of(member);
            if !req.is_empty() {
                return req;
            }
        }
    }
    BTreeSet::new()
}

fn assert_schema_agrees<T: schemars::JsonSchema>(name: &str) {
    let doc = openapi();
    let component = &doc["components"]["schemas"][name];
    assert!(
        !component.is_null(),
        "OpenAPI components missing schema {name}"
    );
    let schemars_schema =
        serde_json::to_value(schemars::schema_for!(T)).expect("schemars schema serialises");
    assert_eq!(
        properties_of(component),
        properties_of(&schemars_schema),
        "property drift between utoipa and schemars for {name}"
    );
    assert_eq!(
        required_of(component),
        required_of(&schemars_schema),
        "required drift between utoipa and schemars for {name}"
    );
}

#[test]
fn spike_paths_exist() {
    let doc = openapi();
    for path in [
        "/v1/scrape",
        "/v1/crawl",
        "/v1/jobs/{id}",
        "/v1/jobs/{id}/events",
        "/v1/artifacts/{snapshot_id}/screenshot",
        "/healthz",
        "/openapi.json",
    ] {
        assert!(doc["paths"].get(path).is_some(), "missing path {path}");
    }
    // The binary leg: the screenshot response is image/png.
    let text = doc.to_string();
    assert!(
        text.contains("image/png"),
        "binary artefact content type missing from OpenAPI document"
    );
    // The SSE leg: job events are text/event-stream.
    assert!(
        text.contains("text/event-stream"),
        "SSE content type missing from OpenAPI document"
    );
}

#[test]
fn scrape_and_crawl_schemas_agree() {
    assert_schema_agrees::<ScrapeRequest>("ScrapeRequest");
    assert_schema_agrees::<CrawlSpec>("CrawlSpec");
    assert_schema_agrees::<MapRequest>("MapRequest");
}

#[test]
fn openapi_is_stable_json() {
    // Rendering twice must be byte-identical (the `just gen` clean gate
    // depends on deterministic rendering).
    assert_eq!(
        nyx_server::openapi_pretty_json(),
        nyx_server::openapi_pretty_json()
    );
    let doc = openapi();
    let version = doc["openapi"].as_str().unwrap_or("");
    assert!(
        version.starts_with("3.1"),
        "expected OpenAPI 3.1.x, got {version}"
    );
}
