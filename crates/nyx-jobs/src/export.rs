//! Dataset export executor (Batch 3, FR-30): stream dataset items to
//! a content-addressed artefact blob in jsonl/csv/parquet, with the
//! D10 secret-scan quarantine: any secret-like pattern in a URL or
//! payload fails the job (`export_quarantined`) and **no artefact is
//! written** — the temp file is deleted first.

use std::io::Write as _;
use std::sync::Arc;

use nyx_store::{DatasetItemRecord, StateStore};
use serde_json::json;

use crate::JobError;

/// Outcome of a successful export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOutcome {
    /// Content-addressed artefact snapshot id.
    pub artifact_snapshot_id: String,
    /// Items exported.
    pub items: usize,
    /// Format written (`jsonl` | `csv` | `parquet`).
    pub format: String,
}

/// Export failures (mapped to job error kinds by the executor).
#[derive(Debug)]
pub enum ExportError {
    /// Store/IO failure via JobError.
    Job(JobError),
    /// Secret-like pattern found; export quarantined (D10).
    Quarantined {
        /// Detector label that matched.
        pattern: &'static str,
        /// Offending item URL (for the diagnostic).
        url: String,
    },
}

impl From<nyx_store::StoreError> for ExportError {
    fn from(e: nyx_store::StoreError) -> Self {
        ExportError::Job(JobError::Store(e))
    }
}

impl From<JobError> for ExportError {
    fn from(e: JobError) -> Self {
        ExportError::Job(e)
    }
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::Job(e) => write!(f, "{e}"),
            ExportError::Quarantined { pattern, url } => {
                write!(f, "export quarantined: {pattern} pattern in item {url}")
            }
        }
    }
}

impl std::error::Error for ExportError {}

/// Content type per export format.
pub fn export_content_type(format: &str) -> &'static str {
    match format {
        "csv" => "text/csv",
        "parquet" => "application/vnd.apache.parquet",
        _ => "application/x-ndjson",
    }
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// D10 secret-pattern detector set. Returns the detector label on the
/// first hit. Heuristic by design (false positives quarantine loudly
/// rather than leaking silently — owner override is an audit-recorded
/// Batch 3+ refinement, not a silent pass).
pub fn find_secret_pattern(text: &str) -> Option<&'static str> {
    // nyx_<64 hex> bearer tokens.
    let mut search_from = 0;
    while let Some(rel) = text[search_from..].find("nyx_") {
        let start = search_from + rel + 4;
        let token: String = text[start..].chars().take(64).collect();
        if token.chars().count() == 64 && is_hex(&token) {
            return Some("nyx_bearer_token");
        }
        search_from = start;
    }
    // AKIA[0-9A-Z]{16} AWS access key ids.
    let mut search_from = 0;
    while let Some(rel) = text[search_from..].find("AKIA") {
        let start = search_from + rel + 4;
        let token: String = text[start..].chars().take(16).collect();
        if token.chars().count() == 16
            && token
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
        {
            return Some("aws_access_key_id");
        }
        search_from = start;
    }
    // sk-… API keys (sk-, then >=16 [A-Za-z0-9_-]).
    let mut search_from = 0;
    while let Some(rel) = text[search_from..].find("sk-") {
        let start = search_from + rel + 3;
        let run: String = text[start..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if run.len() >= 16 {
            return Some("sk_token");
        }
        search_from = start;
    }
    // PEM private-key blocks.
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY-----") {
        return Some("private_key_block");
    }
    None
}

fn scan_item(item: &DatasetItemRecord) -> Result<(), ExportError> {
    if let Some(pattern) = find_secret_pattern(&item.url_key) {
        return Err(ExportError::Quarantined {
            pattern,
            url: item.url_key.clone(),
        });
    }
    if let Some(payload) = &item.payload {
        if let Some(pattern) = find_secret_pattern(payload) {
            return Err(ExportError::Quarantined {
                pattern,
                url: item.url_key.clone(),
            });
        }
    }
    Ok(())
}

fn csv_escape(field: &str) -> String {
    if field.contains(',') || field.contains('"') || field.contains('\n') || field.contains('\r') {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// Execute a dataset export end-to-end (stream → temp file → scan →
/// content-addressed blob). Caller (executor) records job completion.
pub async fn execute_export<S: StateStore>(
    store: &S,
    job_id: &str,
    dataset_name: &str,
    format: &str,
    now: i64,
) -> Result<ExportOutcome, ExportError> {
    if !matches!(format, "jsonl" | "csv" | "parquet") {
        return Err(JobError::InvalidRequest(format!(
            "unsupported export format '{format}' (expected jsonl|csv|parquet)"
        ))
        .into());
    }
    let ext = match format {
        "csv" => "csv",
        "parquet" => "parquet",
        _ => "jsonl",
    };
    let tmp_path = std::env::temp_dir().join(format!("nyx-export-{job_id}.{ext}"));
    let mut items_written = 0usize;
    // Helper closure for the quarantine-cleanup path.
    let cleanup = |path: &std::path::Path| {
        let _ = std::fs::remove_file(path);
    };
    let result =
        write_export_stream(store, dataset_name, format, &tmp_path, &mut items_written).await;
    if let Err(e) = result {
        cleanup(&tmp_path);
        return Err(e);
    }
    let bytes =
        std::fs::read(&tmp_path).map_err(|e| JobError::Store(nyx_store::StoreError::Io(e)))?;
    cleanup(&tmp_path);
    let artifact_snapshot_id = store
        .put_snapshot(&bytes, Some(export_content_type(format)), now)
        .await?;
    Ok(ExportOutcome {
        artifact_snapshot_id,
        items: items_written,
        format: format.to_string(),
    })
}

async fn write_export_stream<S: StateStore>(
    store: &S,
    dataset_name: &str,
    format: &str,
    tmp_path: &std::path::Path,
    items_written: &mut usize,
) -> Result<(), ExportError> {
    match format {
        "parquet" => write_parquet(store, dataset_name, tmp_path, items_written).await,
        _ => write_delimited(store, dataset_name, format, tmp_path, items_written).await,
    }
}

async fn write_delimited<S: StateStore>(
    store: &S,
    dataset_name: &str,
    format: &str,
    tmp_path: &std::path::Path,
    items_written: &mut usize,
) -> Result<(), ExportError> {
    let mut file = std::fs::File::create(tmp_path)
        .map_err(|e| JobError::Store(nyx_store::StoreError::Io(e)))?;
    if format == "csv" {
        file.write_all(b"url,snapshot_id,payload_json\n")
            .map_err(|e| JobError::Store(nyx_store::StoreError::Io(e)))?;
    }
    let mut after: Option<(i64, i64, String)> = None;
    loop {
        let page = store
            .list_dataset_items_page(dataset_name, after.clone(), 500)
            .await?;
        if page.is_empty() {
            break;
        }
        let mut buf = String::new();
        for item in &page {
            scan_item(item)?;
            if format == "csv" {
                buf.push_str(&format!(
                    "{},{},{}\n",
                    csv_escape(&item.url_key),
                    csv_escape(&item.snapshot_id),
                    csv_escape(item.payload.as_deref().unwrap_or(""))
                ));
            } else {
                let payload_value: serde_json::Value = item
                    .payload
                    .as_deref()
                    .and_then(|p| serde_json::from_str(p).ok())
                    .unwrap_or(serde_json::Value::Null);
                let line = json!({
                    "url": item.url_key,
                    "snapshot_id": item.snapshot_id,
                    "payload": payload_value,
                    "seq": item.seq,
                });
                buf.push_str(&line.to_string());
                buf.push('\n');
            }
            *items_written += 1;
        }
        file.write_all(buf.as_bytes())
            .map_err(|e| JobError::Store(nyx_store::StoreError::Io(e)))?;
        let last = page.last().expect("non-empty page");
        after = Some((last.created_at, last.seq, last.url_key.clone()));
    }
    Ok(())
}

fn parquet_schema() -> Result<parquet::schema::types::Type, Box<dyn std::error::Error>> {
    use parquet::basic::{LogicalType, Repetition, Type as PhysicalType};
    use parquet::schema::types::{PrimitiveTypeBuilder, Type};
    let field = |name: &'static str| {
        PrimitiveTypeBuilder::new(name, PhysicalType::BYTE_ARRAY)
            .with_logical_type(Some(LogicalType::String))
            .with_repetition(Repetition::REQUIRED)
            .build()
    };
    Ok(Type::group_type_builder("nyx_dataset")
        .with_fields(vec![
            Arc::new(field("url")?),
            Arc::new(field("snapshot_id")?),
            Arc::new(field("payload_json")?),
        ])
        .build()?)
}

async fn write_parquet<S: StateStore>(
    store: &S,
    dataset_name: &str,
    tmp_path: &std::path::Path,
    items_written: &mut usize,
) -> Result<(), ExportError> {
    use parquet::data_type::{ByteArray, ByteArrayType};
    use parquet::file::properties::WriterProperties;
    use parquet::file::writer::SerializedFileWriter;

    let schema =
        parquet_schema().map_err(|e| JobError::Internal(format!("parquet schema: {e}")))?;
    let props = Arc::new(WriterProperties::builder().build());
    let file = std::fs::File::create(tmp_path)
        .map_err(|e| JobError::Store(nyx_store::StoreError::Io(e)))?;
    let mut writer = SerializedFileWriter::new(file, Arc::new(schema), props)
        .map_err(|e| JobError::Internal(format!("parquet writer: {e}")))?;
    let mut after: Option<(i64, i64, String)> = None;
    loop {
        let page = store
            .list_dataset_items_page(dataset_name, after.clone(), 500)
            .await?;
        if page.is_empty() {
            break;
        }
        for item in &page {
            scan_item(item)?;
        }
        let n = page.len();
        let def: Vec<i16> = vec![1; n];
        let rep: Vec<i16> = vec![0; n];
        let columns: [Vec<ByteArray>; 3] = [
            page.iter()
                .map(|i| ByteArray::from(i.url_key.as_str()))
                .collect(),
            page.iter()
                .map(|i| ByteArray::from(i.snapshot_id.as_str()))
                .collect(),
            page.iter()
                .map(|i| ByteArray::from(i.payload.as_deref().unwrap_or("")))
                .collect(),
        ];
        let mut row_group = writer
            .next_row_group()
            .map_err(|e| JobError::Internal(format!("parquet row group: {e}")))?;
        for col in &columns {
            // 60.2.0: next_column() -> Result<Option<SerializedColumnWriter>>
            let mut column_writer = row_group
                .next_column()
                .map_err(|e| JobError::Internal(format!("parquet column: {e}")))?
                .ok_or_else(|| {
                    JobError::Internal("parquet: row group has no next column".into())
                })?;
            column_writer
                .typed::<ByteArrayType>()
                .write_batch(col, Some(&def), Some(&rep))
                .map_err(|e| JobError::Internal(format!("parquet write_batch: {e}")))?;
            column_writer
                .close()
                .map_err(|e| JobError::Internal(format!("parquet column close: {e}")))?;
        }
        row_group
            .close()
            .map_err(|e| JobError::Internal(format!("parquet row group close: {e}")))?;
        *items_written += n;
        let last = page.last().expect("non-empty page");
        after = Some((last.created_at, last.seq, last.url_key.clone()));
    }
    writer
        .close()
        .map_err(|e| JobError::Internal(format!("parquet close: {e}")))?;
    Ok(())
}
