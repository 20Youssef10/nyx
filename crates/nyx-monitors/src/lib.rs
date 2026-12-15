//! `nyx-monitors` — change watching (Phase 2 Batch 3, FR-32).
//!
//! [`MonitorService::check_once`] fetches every target (shared
//! `nyx-fetch` SSRF/robots policy with the service's fetch options —
//! default no-grant policy: monitors carry no principal in the Batch 1
//! type, so private hosts are refused unless the operator configured
//! grants on the service), snapshots + SimHashes via the store, and
//! compares against the latest captured baseline for the URL:
//! no prior capture records a baseline only; distance **> threshold**
//! (default 3) inserts a `DiffEvent` and dispatches `monitor.changed`.
//! Fetch failures stamp `last_error` and never emit diffs.

use std::sync::Arc;

use nyx_fetch::{fetch_url_with_cache, FetchOptions, RobotsCache};
use nyx_jobs::webhooks::{DispatchConfig, WebhookTransport};
use nyx_store::{now_unix, DiffRecord, MonitorRecord, StateStore, Store, StoreError};

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-monitors";

/// Per-target outcome of one monitor check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetOutcome {
    /// First capture for this URL: baseline recorded, no event.
    Baseline {
        /// Target URL.
        url: String,
    },
    /// Distance within threshold: no event.
    Unchanged {
        /// Target URL.
        url: String,
        /// SimHash distance vs baseline.
        distance: u32,
    },
    /// Distance above threshold: DiffEvent recorded + dispatched.
    Changed {
        /// Target URL.
        url: String,
        /// SimHash distance vs baseline.
        distance: u32,
        /// Diff identifier inserted.
        diff_id: String,
    },
    /// Fetch failed for this target (no diff; last_error stamped).
    Failed {
        /// Target URL.
        url: String,
        /// Error detail.
        error: String,
    },
}

/// Monitor service failures.
#[derive(Debug)]
pub enum MonitorError {
    /// Store failure.
    Store(StoreError),
    /// Monitor not found.
    NotFound(String),
}

impl std::fmt::Display for MonitorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MonitorError::Store(e) => write!(f, "{e}"),
            MonitorError::NotFound(id) => write!(f, "monitor {id} not found"),
        }
    }
}

impl std::error::Error for MonitorError {}

impl From<StoreError> for MonitorError {
    fn from(e: StoreError) -> Self {
        MonitorError::Store(e)
    }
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

/// Monitor checking service over any [`StateStore`] backend
/// (default SQLite; `serve` wires [`nyx_store::AnyStore`]).
pub struct MonitorService<S: StateStore + Send + Sync + 'static = Store> {
    store: Arc<S>,
    transport: Arc<dyn WebhookTransport>,
    dispatch_cfg: DispatchConfig,
    fetch_options: FetchOptions,
}

impl<S: StateStore + Send + Sync + 'static> MonitorService<S> {
    /// Production service (reqwest webhook transport, default fetch policy).
    pub fn new(store: Arc<S>) -> Self {
        MonitorService {
            store,
            transport: Arc::new(nyx_jobs::webhooks::ReqwestTransport),
            dispatch_cfg: DispatchConfig::default(),
            fetch_options: FetchOptions::default(),
        }
    }

    /// Service with injected transport/fetch options (tests).
    pub fn with_transport(
        store: Arc<S>,
        transport: Arc<dyn WebhookTransport>,
        dispatch_cfg: DispatchConfig,
        fetch_options: FetchOptions,
    ) -> Self {
        MonitorService {
            store,
            transport,
            dispatch_cfg,
            fetch_options,
        }
    }

    /// Check one monitor now: fetch every target, compare baselines,
    /// record diffs + dispatch `monitor.changed` above threshold.
    /// Stamps `last_checked_at`/`last_error` on the monitor row.
    pub async fn check_once(
        &self,
        monitor_id: &str,
        now: i64,
    ) -> Result<Vec<TargetOutcome>, MonitorError> {
        let monitor = self
            .store
            .get_monitor(monitor_id)
            .await?
            .ok_or_else(|| MonitorError::NotFound(monitor_id.to_string()))?;
        let cache = RobotsCache::new();
        // Synthetic baseline job row (idempotent by key) — pages rows
        // for monitor captures live under `monitor_{id}`.
        let baseline_job = format!("monitor_{monitor_id}");
        self.store
            .enqueue_job(
                &baseline_job,
                "monitor.run",
                "{}",
                Some(&format!("monitor-job:{monitor_id}")),
                now,
            )
            .await?;
        let mut outcomes = Vec::new();
        let mut first_error: Option<String> = None;
        for url in &monitor.targets {
            let outcome = self
                .check_target(&monitor, &baseline_job, url, &cache, now)
                .await;
            if let TargetOutcome::Failed { error, .. } = &outcome {
                if first_error.is_none() {
                    first_error = Some(error.clone());
                }
            }
            outcomes.push(outcome);
        }
        self.store
            .update_monitor_checked(monitor_id, now, first_error.as_deref())
            .await?;
        Ok(outcomes)
    }

    async fn check_target(
        &self,
        monitor: &MonitorRecord,
        baseline_job: &str,
        url: &str,
        cache: &RobotsCache,
        now: i64,
    ) -> TargetOutcome {
        let fetched = match fetch_url_with_cache(url, &self.fetch_options, cache).await {
            Ok(f) => f,
            Err(e) => {
                return TargetOutcome::Failed {
                    url: url.to_string(),
                    error: e.to_string(),
                };
            }
        };
        let html = String::from_utf8_lossy(&fetched.body);
        let extraction = nyx_extract::extract(
            &html,
            Some(&fetched.final_url),
            &nyx_extract::ExtractOptions::default(),
        );
        let simhash = nyx_crawl::simhash_of_text(&extraction.markdown);
        let content_type = fetched
            .headers
            .iter()
            .find(|(name, _)| name == "content-type")
            .map(|(_, value)| value.clone());
        let snapshot_id = match self
            .store
            .put_snapshot(&fetched.body, content_type.as_deref(), now)
            .await
        {
            Ok(id) => id,
            Err(e) => {
                return TargetOutcome::Failed {
                    url: url.to_string(),
                    error: e.to_string(),
                };
            }
        };
        let prior = match self.store.latest_page_by_url(url).await {
            Ok(p) => p,
            Err(e) => {
                return TargetOutcome::Failed {
                    url: url.to_string(),
                    error: e.to_string(),
                };
            }
        };
        let outcome = match &prior {
            None => TargetOutcome::Baseline {
                url: url.to_string(),
            },
            Some(old) => {
                let distance = nyx_crawl::hamming_distance(old.simhash, simhash);
                if distance > monitor.threshold {
                    let diff_id = format!("dif_{}", random_hex(8));
                    let record = DiffRecord {
                        id: diff_id.clone(),
                        monitor_id: monitor.id.clone(),
                        url: url.to_string(),
                        snapshot_before: old.snapshot_id.clone(),
                        snapshot_after: snapshot_id.clone(),
                        simhash_distance: distance,
                        created_at: now,
                    };
                    match self.store.append_diff(&record).await {
                        Ok(()) => {
                            nyx_jobs::webhooks::emit_event_detached(
                                Arc::clone(&self.store),
                                Arc::clone(&self.transport),
                                self.dispatch_cfg.clone(),
                                "monitor.changed",
                                serde_json::json!({
                                    "monitor_id": monitor.id,
                                    "url": url,
                                    "diff_id": diff_id,
                                    "simhash_distance": distance,
                                    "snapshot_before": record.snapshot_before,
                                    "snapshot_after": record.snapshot_after,
                                }),
                                now,
                            );
                            TargetOutcome::Changed {
                                url: url.to_string(),
                                distance,
                                diff_id,
                            }
                        }
                        Err(e) => TargetOutcome::Failed {
                            url: url.to_string(),
                            error: e.to_string(),
                        },
                    }
                } else {
                    TargetOutcome::Unchanged {
                        url: url.to_string(),
                        distance,
                    }
                }
            }
        };
        // Advance the baseline to this capture (after comparison).
        if let Err(e) = self
            .store
            .upsert_page_baseline(
                baseline_job,
                url,
                &fetched.final_url,
                i64::from(fetched.status),
                &snapshot_id,
                simhash,
                now,
            )
            .await
        {
            return TargetOutcome::Failed {
                url: url.to_string(),
                error: format!("baseline upsert: {e}"),
            };
        }
        outcome
    }

    /// Check every enabled monitor whose interval has elapsed
    /// (never-checked monitors are due immediately). Sequential —
    /// serve tick calls this once per second; due-gating keeps it cheap.
    pub async fn check_all_due(&self, now: i64) -> Result<Vec<Vec<TargetOutcome>>, MonitorError> {
        let monitors = self.store.list_monitors().await?;
        let mut results = Vec::new();
        for monitor in &monitors {
            if !monitor.enabled {
                continue;
            }
            let due = match monitor.last_checked_at {
                None => true,
                Some(last) => last + monitor.check_interval_secs.max(1) <= now,
            };
            if due {
                results.push(self.check_once(&monitor.id, now).await?);
            }
        }
        Ok(results)
    }
}

/// Convenience: check all due monitors with the wall clock (serve loops).
pub async fn check_all_due_now<S: StateStore + Send + Sync + 'static>(
    service: &MonitorService<S>,
) -> Result<usize, MonitorError> {
    let results = service.check_all_due(now_unix()).await?;
    Ok(results.len())
}
