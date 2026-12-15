//! Offline reprocessing executor (Batch 3, FR-46 / P0).
//!
//! Re-runs the extraction ladder over a dataset's **existing**
//! snapshots (no fetch, no render) and publishes a new immutable
//! dataset version (data-model §2.3): items land under the
//! version-scoped dataset name `{source}@v{seq}` with payloads, the
//! `DatasetVersion` row records recipe/pipeline/options hashes and
//! coverage, and missing snapshots are counted — never invented.
//! Deterministic strategies only (`auto|css|xpath|jsonld`); `llm:*` /
//! `plugin:*` fail validation rather than silently producing
//! non-deterministic output.

use nyx_store::{DatasetVersionRecord, Store};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::JobError;

/// Pipeline version stamped on new artefacts when the request does not
/// pin one (extraction-spec §5 versioning contract).
pub const PIPELINE_VERSION: &str = "0.1.0";

const DETERMINISTIC_STRATEGIES: [&str; 4] = ["auto", "css", "xpath", "jsonld"];

fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::fill(&mut buf);
    let mut out = String::with_capacity(bytes * 2);
    for b in &buf {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Outcome of one reprocess run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReprocessOutcome {
    /// New version sequence within the source dataset.
    pub version_seq: i64,
    /// Version-scoped output dataset name (`{source}@v{n}`).
    pub output_dataset: String,
    /// Source items seen.
    pub processed: usize,
    /// Items appended to the new version.
    pub extracted: usize,
    /// Source snapshots absent (counted, never invented).
    pub missing_snapshots: usize,
    /// Items that failed extraction/append.
    pub failed: usize,
}

/// Effective reprocess inputs after recipe/schema resolution.
pub struct ReprocessRequest {
    /// Source dataset name.
    pub dataset_name: String,
    /// Source dataset entity id (for the version row).
    pub dataset_entity_id: String,
    /// Effective JSON Schema.
    pub schema: serde_json::Value,
    /// Recipe id when a recipe supplied the schema.
    pub recipe_id: Option<String>,
    /// Recipe hash when a recipe supplied the schema.
    pub recipe_hash: Option<String>,
    /// Pipeline version (request or [`PIPELINE_VERSION`]).
    pub pipeline_version: String,
    /// Strategy (deterministic allowlist enforced here).
    pub strategy: String,
}

/// Execute one reprocessing run (see module docs).
pub async fn execute_reprocess(
    store: &Store,
    job_id: &str,
    req: ReprocessRequest,
    now: i64,
) -> Result<ReprocessOutcome, JobError> {
    if !DETERMINISTIC_STRATEGIES.contains(&req.strategy.as_str()) {
        return Err(JobError::InvalidRequest(format!(
            "strategy '{}' is not deterministic; reprocess allows auto|css|xpath|jsonld (LLM/plugin strategies are labelled and excluded from the determinism guarantee)",
            req.strategy
        )));
    }
    // Next version sequence (single-writer assumption documented in
    // module docs; the version row insert computes the same seq).
    let existing = store.list_dataset_versions(&req.dataset_entity_id).await?;
    let version_seq = existing.last().map(|v| v.version_seq + 1).unwrap_or(1);
    let output_dataset = format!("{}@v{version_seq}", req.dataset_name);
    store
        .create_dataset(&format!("ds_{output_dataset}"), &output_dataset, now)
        .await?;

    let options_hash = sha256_hex(&format!(
        "{}:{}:{}",
        req.strategy,
        req.pipeline_version,
        req.schema.to_string()
    ));

    let mut processed = 0usize;
    let mut extracted = 0usize;
    let mut missing_snapshots = 0usize;
    let mut failed = 0usize;
    let mut after: Option<(i64, i64, String)> = None;
    loop {
        let page = store
            .list_dataset_items_page(&req.dataset_name, after.clone(), 500)
            .await?;
        if page.is_empty() {
            break;
        }
        for item in &page {
            processed += 1;
            let body = match store.get_snapshot_body(&item.snapshot_id).await? {
                Some(b) => b,
                None => {
                    missing_snapshots += 1;
                    continue;
                }
            };
            let html = String::from_utf8_lossy(&body);
            let outcome =
                nyx_extract::extract_record(&html, Some(&item.url_key), &req.schema, &req.strategy);
            let payload_json = match outcome.records.first() {
                Some(rec) => {
                    serde_json::to_string(&rec.data).unwrap_or_else(|_| "null".to_string())
                }
                None => json!({"__validation": outcome.validation}).to_string(),
            };
            match store
                .append_dataset_item_with_payload(
                    job_id,
                    &output_dataset,
                    &item.url_key,
                    &item.snapshot_id,
                    Some(&payload_json),
                    now,
                )
                .await?
            {
                true => extracted += 1,
                false => {
                    // Duplicate url_key within this run's output (source
                    // had the URL from multiple jobs): first wins.
                    failed += 1;
                }
            }
        }
        let last = page.last().expect("non-empty page");
        after = Some((last.created_at, last.seq, last.url_key.clone()));
    }

    let coverage = json!({
        "snapshots_present": processed - missing_snapshots,
        "snapshots_missing": missing_snapshots,
        "processed": processed,
        "extracted": extracted,
        "failed": failed,
    });
    let version = store
        .create_dataset_version(&DatasetVersionRecord {
            id: format!("ver_{}", random_hex(8)),
            dataset_id: req.dataset_entity_id.clone(),
            version_seq: 0, // computed in-statement by the store
            job_id: Some(job_id.to_string()),
            recipe_hash: req.recipe_hash.clone(),
            pipeline_version: Some(req.pipeline_version.clone()),
            options_hash: Some(options_hash),
            coverage_json: coverage.to_string(),
            created_at: now,
        })
        .await?;
    let _ = store
        .record_event(
            job_id,
            "reprocess",
            &json!({
                "version_seq": version.version_seq,
                "output_dataset": output_dataset,
                "coverage": coverage,
            })
            .to_string(),
            now,
        )
        .await;
    Ok(ReprocessOutcome {
        version_seq: version.version_seq,
        output_dataset,
        processed,
        extracted,
        missing_snapshots,
        failed,
    })
}

/// Resolve the effective schema for a reprocess spec: explicit
/// `schema` wins; otherwise `recipe_id` looks up a recipes row.
pub async fn resolve_reprocess_request(
    store: &Store,
    dataset_name: &str,
    dataset_entity_id: &str,
    schema: Option<serde_json::Value>,
    recipe_id: Option<String>,
    pipeline_version: Option<String>,
    strategy: String,
) -> Result<ReprocessRequest, JobError> {
    let (effective_schema, recipe_hash) = if let Some(schema) = schema {
        (schema, None)
    } else if let Some(rid) = &recipe_id {
        let recipe = store
            .get_recipe(rid)
            .await?
            .ok_or_else(|| JobError::ConfigurationRequired(format!("recipe '{rid}' not found")))?;
        let parsed: serde_json::Value = serde_json::from_str(&recipe.schema_json)
            .map_err(|e| JobError::InvalidRequest(format!("recipe schema invalid: {e}")))?;
        let hash = sha256_hex(&recipe.schema_json);
        (parsed, Some(hash))
    } else {
        return Err(JobError::InvalidRequest(
            "reprocess requires spec.schema or spec.recipe_id".into(),
        ));
    };
    Ok(ReprocessRequest {
        dataset_name: dataset_name.to_string(),
        dataset_entity_id: dataset_entity_id.to_string(),
        schema: effective_schema,
        recipe_id,
        recipe_hash,
        pipeline_version: pipeline_version.unwrap_or_else(|| PIPELINE_VERSION.to_string()),
        strategy,
    })
}
