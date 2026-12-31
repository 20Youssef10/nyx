//! Own-corpus lexical recall (P7, FR-47; Batch 7 factoring).
//!
//! Factored out of `nyx-mcp` so the MCP `recall` tool and REST
//! `GET /v1/recall` share one implementation. v0 lexical scorer:
//! token-overlap over dataset items' payloads + snapshot text
//! (embeddings deferred per plan).
//!
//! Corpus rule (§6 closeout, api-spec §4.3): the searched corpus is
//! scoped to the caller — `caller` None means owner/operator
//! (everything); Some(principal_id) restricts to dataset items and
//! snapshots produced by jobs that principal submitted
//! (`jobs.submitted_by`), snapshots attributed directly to the
//! principal, and sync-scrape snapshots whose schema-v11 origin
//! row (P4R-1) names the principal. Unattributed legacy
//! sync-scrape snapshots remain owner-visible only.

use nyx_iface::{Principal, PrincipalKind, RecallHit, RecallRequest, RecallResult};
use nyx_store::StateStore;

use crate::JobError;

/// Corpus scope for a principal: owner-kind sees the whole store
/// (None); any other principal is scoped to their own jobs' corpus.
pub fn recall_scope(principal: &Principal) -> Option<String> {
    if principal.kind == PrincipalKind::Owner {
        None
    } else {
        Some(principal.id.clone())
    }
}

/// Search the caller's corpus: dataset items first (url + payload +
/// snapshot blob), then snapshots not covered by items. Dedup by
/// snapshot id keeping the higher score; results ranked by score,
/// then url, then snapshot id. `cursor` is a decimal offset.
pub async fn recall_text<S: StateStore>(
    store: &S,
    req: &RecallRequest,
    dataset: Option<&str>,
    caller: Option<&str>,
) -> Result<RecallResult, JobError> {
    let tokens: Vec<String> = {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for raw in req
            .query
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
        {
            if raw.len() >= 2 && seen.insert(raw.to_string()) {
                out.push(raw.to_string());
            }
        }
        out
    };
    if tokens.is_empty() {
        return Ok(RecallResult {
            hits: Vec::new(),
            next_cursor: None,
        });
    }
    let offset: usize = match &req.cursor {
        Some(c) => c
            .parse()
            .map_err(|_| JobError::InvalidRequest("malformed cursor".into()))?,
        None => 0,
    };
    let limit = req.limit.clamp(1, 100) as usize;
    // Corpus (v0) with scanned caps to keep this bounded (see module docs).
    let mut by_snapshot: std::collections::HashMap<String, (f64, RecallHit)> =
        std::collections::HashMap::new();
    let datasets = match dataset {
        Some(name_or_id) => {
            let rec = store
                .get_dataset_by_name(name_or_id)
                .await?
                .or(store.get_dataset_by_id(name_or_id).await?)
                .ok_or_else(|| {
                    JobError::InvalidRequest(format!("dataset '{name_or_id}' not found"))
                })?;
            vec![rec]
        }
        None => store.list_datasets().await?,
    };
    let mut scanned = 0usize;
    for ds in &datasets {
        if scanned > 2000 {
            break;
        }
        let mut after: Option<(i64, i64, String)> = None;
        loop {
            let page = store
                .list_dataset_items_page_scoped(caller, &ds.name, after.clone(), 200)
                .await?;
            if page.is_empty() {
                break;
            }
            for item in &page {
                scanned += 1;
                if scanned > 2000 {
                    break;
                }
                let blob_text = store
                    .get_snapshot_body(&item.snapshot_id)
                    .await?
                    .map(|b| {
                        let t = String::from_utf8_lossy(&b).into_owned();
                        t.chars().take(32_768).collect::<String>()
                    })
                    .unwrap_or_default();
                let haystack = format!(
                    "{} {} {}",
                    item.url_key,
                    item.payload.as_deref().unwrap_or(""),
                    blob_text
                )
                .to_lowercase();
                let (matched, occurrences) = token_stats(&haystack, &tokens);
                if matched == 0 {
                    continue;
                }
                let score = matched as f64 / tokens.len() as f64 + occurrences as f64 * 0.001;
                let snippet =
                    make_snippet(&haystack, &tokens).unwrap_or_else(|| item.url_key.clone());
                let hit = RecallHit {
                    snapshot_id: item.snapshot_id.clone(),
                    url: item.url_key.clone(),
                    score,
                    snippet,
                };
                match by_snapshot.get(&item.snapshot_id) {
                    Some((existing, _)) if *existing >= score => {}
                    _ => {
                        by_snapshot.insert(item.snapshot_id.clone(), (score, hit));
                    }
                }
            }
            let last = page.last().expect("non-empty page");
            after = Some((last.created_at, last.seq, last.url_key.clone()));
        }
    }
    // The uncovered-snapshot sweep only applies to unfiltered recall.
    let recent = if dataset.is_none() {
        store.list_recent_snapshots_scoped(caller, 1000).await?
    } else {
        Vec::new()
    };
    for snap in recent {
        if by_snapshot.contains_key(&snap.snapshot_id) {
            continue;
        }
        let blob_text = store
            .get_snapshot_body(&snap.snapshot_id)
            .await?
            .map(|b| {
                let t = String::from_utf8_lossy(&b).into_owned();
                t.chars().take(32_768).collect::<String>()
            })
            .unwrap_or_default();
        let url = store
            .snapshot_url_scoped(caller, &snap.snapshot_id)
            .await?
            .unwrap_or_else(|| snap.snapshot_id.clone());
        let haystack = format!("{url} {blob_text}").to_lowercase();
        let (matched, occurrences) = token_stats(&haystack, &tokens);
        if matched == 0 {
            continue;
        }
        let score = matched as f64 / tokens.len() as f64 + occurrences as f64 * 0.001;
        let snippet = make_snippet(&haystack, &tokens).unwrap_or_else(|| url.clone());
        by_snapshot.insert(
            snap.snapshot_id.clone(),
            (
                score,
                RecallHit {
                    snapshot_id: snap.snapshot_id.clone(),
                    url,
                    score,
                    snippet,
                },
            ),
        );
    }
    let mut scored: Vec<(f64, String, RecallHit)> = by_snapshot
        .into_iter()
        .map(|(_, (score, hit))| (score, hit.url.clone(), hit))
        .collect();
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.snapshot_id.cmp(&b.2.snapshot_id))
    });
    let total = scored.len();
    let hits: Vec<RecallHit> = scored
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(_, _, hit)| hit)
        .collect();
    let next_cursor = if offset + hits.len() < total {
        Some((offset + hits.len()).to_string())
    } else {
        None
    };
    Ok(RecallResult { hits, next_cursor })
}

fn token_stats(haystack_lower: &str, tokens: &[String]) -> (usize, usize) {
    let mut matched = 0usize;
    let mut occurrences = 0usize;
    for tok in tokens {
        let hits = haystack_lower.matches(tok.as_str()).count();
        if hits > 0 {
            matched += 1;
            occurrences += hits.min(20);
        }
    }
    (matched, occurrences)
}

fn make_snippet(haystack_lower: &str, tokens: &[String]) -> Option<String> {
    let mut best: Option<usize> = None;
    for tok in tokens {
        if let Some(idx) = haystack_lower.find(tok.as_str()) {
            best = Some(best.map_or(idx, |b| b.min(idx)));
        }
    }
    let start = best?;
    let from = start.saturating_sub(80);
    let snippet: String = haystack_lower.chars().skip(from).take(240).collect();
    Some(snippet)
}
