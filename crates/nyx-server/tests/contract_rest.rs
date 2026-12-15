//! Batch 2 REST contract checks: every new route is in the OpenAPI
//! document, secret-shaped fields never appear in any component
//! schema, cursor helpers round-trip, metrics render all series.

use serde_json::Value;

fn openapi() -> Value {
    let text = nyx_server::openapi_pretty_json();
    serde_json::from_str(&text).expect("openapi json parses")
}

#[test]
fn batch2_paths_exist_in_openapi() {
    let doc = openapi();
    let paths = doc["paths"].as_object().expect("paths object");
    for p in [
        "/v1/scrape",
        "/v1/scrape/batch",
        "/v1/crawl",
        "/v1/map",
        "/v1/extract",
        "/v1/extract/batch",
        "/v1/jobs",
        "/v1/jobs/{id}",
        "/v1/jobs/{id}/events",
        "/v1/jobs/{id}/cancel",
        "/metrics",
        "/openapi.json",
        "/healthz",
        "/v1/schedules",
        "/v1/schedules/{id}",
        "/v1/principals",
        "/v1/principals/{id}",
        "/v1/recall",
    ] {
        assert!(paths.contains_key(p), "missing path {p} in OpenAPI doc");
    }
}

#[test]
fn no_secret_or_api_key_in_any_component_schema() {
    let doc = openapi();
    let schemas = doc["components"]["schemas"]
        .as_object()
        .expect("components.schemas");
    // CreatedPrincipal (Batch 7 document) may carry the one-time
    // plaintext `api_key` — allowlisted ONLY there, and nowhere else
    // (in particular never on Principal or WebhookRegistration).
    assert!(schemas.contains_key("CreatedPrincipal"));
    assert!(schemas.contains_key("Principal"));
    assert!(schemas.contains_key("Schedule"));
    assert!(schemas.contains_key("RecallHit"));
    for (name, schema) in schemas {
        if let Some(props) = schema.get("properties").and_then(Value::as_object) {
            // `secret` is banned everywhere except the write-only
            // CreateWebhookRequest *input* schema (Batch 3): it is
            // accepted on registration and never echoed (asserted
            // against live responses in batch3_rest.rs).
            let fields: &[&str] = match name.as_str() {
                // One-time plaintext key: allowed ONLY on CreatedPrincipal.
                "CreatedPrincipal" => &["api_key_hash", "secret"],
                "CreateWebhookRequest" => &["api_key", "api_key_hash"],
                _ => &["api_key", "secret", "api_key_hash"],
            };
            for field in fields {
                assert!(
                    !props.contains_key(*field),
                    "schema {name} must never expose '{field}'"
                );
            }
        }
    }
    // WebhookRegistration exists (secret-free by construction in iface).
    if let Some(hook) = schemas.get("WebhookRegistration") {
        let props = hook
            .get("properties")
            .and_then(Value::as_object)
            .expect("webhook props");
        assert!(!props.contains_key("secret"));
    }
}

#[test]
fn job_cursor_round_trip_and_malformed() {
    let encoded = nyx_server::encode_job_cursor(1_700_000_100, "job_abc123");
    assert_eq!(encoded, "1700000100:job_abc123");
    assert_eq!(
        nyx_server::decode_job_cursor(&encoded),
        Some((1_700_000_100, "job_abc123".to_string()))
    );
    assert_eq!(nyx_server::decode_job_cursor("not-a-cursor"), None);
    assert_eq!(nyx_server::decode_job_cursor("abc:job_1"), None);
    assert_eq!(nyx_server::decode_job_cursor("123:"), None);
}

#[test]
fn metrics_render_all_series() {
    let metrics = nyx_server::Metrics::default();
    let text = metrics.render();
    for name in [
        "nyx_jobs_submitted_total",
        "nyx_jobs_completed_total",
        "nyx_jobs_failed_total",
        "nyx_pages_fetched_total",
        "nyx_requests_total",
    ] {
        assert!(
            text.contains(&format!("# HELP {name}")),
            "missing HELP for {name}"
        );
        assert!(
            text.contains(&format!("# TYPE {name} counter")),
            "missing TYPE for {name}"
        );
        assert!(text.contains(name), "missing sample for {name}");
    }
}
