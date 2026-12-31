//! Shared synchronous scrape/map execution (Phase 2 Batch 2).
//!
//! One implementation serves the CLI embedded personality and the REST
//! surface: fetch (SSRF/robots policy in `nyx-fetch`) → snapshot blob
//! persisted via the store → extraction (`nyx-extract`, markdown +
//! links, optional schema ladder). The browser-render path stays in
//! `nyx-cli` for now (Gate B wiring); REST `render=always` answers
//! `configuration_required` honestly instead of silently HTTP-scraping.

use std::time::Instant;

use nyx_auth::AuthError;
use nyx_fetch::{FetchError, FetchOptions};
use nyx_iface::{
    ErrorBody, ErrorDetail, ExtractResultData, ExtractSpec, LinksInfo, MapRequest, MapResult,
    PageMetadata, Provenance, ScrapeResult, Usage,
};
use nyx_store::{now_unix, StateStore, Store, StoreError};

/// Canonical api-spec §8 error code for a fetch failure. Moved here in
/// Batch 2 (was `nyx-cli::scrape_error_code`) so every surface shares
/// one table; the CLI function delegates to this.
pub fn fetch_error_code(error: &FetchError) -> &'static str {
    match error {
        FetchError::SsrfBlocked(_) => "ssrf_blocked",
        FetchError::RobotsDisallowed(_) => "robots_disallow",
        FetchError::TooLarge { .. } => "too_large",
        FetchError::Timeout => "timeout",
        FetchError::TooManyRedirects => "too_many_redirects",
        FetchError::InvalidUrl(_) => "invalid_url",
        FetchError::Http(_) => "http_error",
    }
}

fn fetch_error_status(error: &FetchError) -> u16 {
    match error {
        FetchError::SsrfBlocked(_) | FetchError::RobotsDisallowed(_) => 403,
        FetchError::TooLarge { .. } => 413,
        FetchError::Timeout => 504,
        FetchError::TooManyRedirects | FetchError::Http(_) => 502,
        FetchError::InvalidUrl(_) => 400,
    }
}

/// Execution failures mapped to the uniform api-spec §8 error model.
#[derive(Debug)]
pub enum JobError {
    /// Fetch-layer failure (SSRF, robots, timeout, size, HTTP transport).
    Fetch(FetchError),
    /// Store failure (`storage_busy` when the retry budget exhausts).
    Store(StoreError),
    /// Auth failure (authn/scope/budget) from `nyx-auth`.
    Auth(AuthError),
    /// Operation needs configuration that is absent (HTTP 503).
    ConfigurationRequired(String),
    /// Caller request is malformed for this op (HTTP 400).
    InvalidRequest(String),
    /// Internal execution failure (HTTP 500).
    Internal(String),
    /// Export quarantined by the D10 secret scan (HTTP 422).
    ExportQuarantined(String),
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JobError::Fetch(e) => write!(f, "{e}"),
            JobError::Store(e) => write!(f, "{e}"),
            JobError::Auth(e) => write!(f, "{e}"),
            JobError::ConfigurationRequired(m) => write!(f, "{m}"),
            JobError::InvalidRequest(m) => write!(f, "{m}"),
            JobError::Internal(m) => write!(f, "internal error: {m}"),
            JobError::ExportQuarantined(m) => write!(f, "export quarantined: {m}"),
        }
    }
}

impl std::error::Error for JobError {}

impl From<FetchError> for JobError {
    fn from(e: FetchError) -> Self {
        JobError::Fetch(e)
    }
}

impl From<StoreError> for JobError {
    fn from(e: StoreError) -> Self {
        JobError::Store(e)
    }
}

impl From<AuthError> for JobError {
    fn from(e: AuthError) -> Self {
        JobError::Auth(e)
    }
}

impl JobError {
    /// Canonical §8 code.
    pub fn code(&self) -> &'static str {
        match self {
            JobError::Fetch(e) => fetch_error_code(e),
            JobError::Store(StoreError::Busy) => "storage_busy",
            JobError::Store(StoreError::LeaseLost) => "conflict",
            JobError::Store(_) => "internal",
            JobError::Auth(AuthError::InvalidCredentials | AuthError::Revoked) => "authn_failed",
            JobError::Auth(AuthError::ScopeMissing { .. }) => "authz_scope_missing",
            JobError::Auth(AuthError::BudgetExceeded { .. }) => "budget_exceeded",
            JobError::Auth(AuthError::InvalidRequest(_)) => "invalid_request",
            JobError::Auth(AuthError::Hash(_) | AuthError::Store(_)) => "internal",
            JobError::ConfigurationRequired(_) => "configuration_required",
            JobError::InvalidRequest(_) => "invalid_request",
            JobError::Internal(_) => "internal",
            JobError::ExportQuarantined(_) => "export_quarantined",
        }
    }

    /// HTTP status this error maps to on REST. Documented choices where
    /// the spec leaves the number open: budget_exceeded → 429,
    /// timeout → 504, too_large → 413, http_error → 502,
    /// storage_busy → 503 (retryable).
    pub fn status(&self) -> u16 {
        match self {
            JobError::Fetch(e) => fetch_error_status(e),
            JobError::Store(StoreError::Busy) => 503,
            JobError::Store(StoreError::LeaseLost) => 409,
            JobError::Store(_) => 500,
            JobError::Auth(AuthError::InvalidCredentials | AuthError::Revoked) => 401,
            JobError::Auth(AuthError::ScopeMissing { .. }) => 403,
            JobError::Auth(AuthError::BudgetExceeded { .. }) => 429,
            JobError::Auth(AuthError::InvalidRequest(_)) => 400,
            JobError::Auth(AuthError::Hash(_) | AuthError::Store(_)) => 500,
            JobError::ConfigurationRequired(_) => 503,
            JobError::InvalidRequest(_) => 400,
            JobError::Internal(_) => 500,
            JobError::ExportQuarantined(_) => 422,
        }
    }

    /// Whether retrying may succeed.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            JobError::Fetch(FetchError::Timeout)
                | JobError::Fetch(FetchError::Http(_))
                | JobError::Fetch(FetchError::TooManyRedirects)
                | JobError::Store(StoreError::Busy)
        )
    }

    /// Actionable hint, when one exists.
    pub fn hint(&self) -> Option<String> {
        match self {
            JobError::Fetch(FetchError::SsrfBlocked(_)) => Some(
                "Private/loopback targets need the net:private grant scope and a recorded allow-private-host reason."
                    .into(),
            ),
            JobError::Fetch(FetchError::RobotsDisallowed(_)) => Some(
                "Respect robots.txt, or submit with robots:override scope and a recorded reason."
                    .into(),
            ),
            JobError::Auth(AuthError::ScopeMissing { scope }) => {
                Some(format!("Ask an admin to grant scope '{scope}'."))
            }
            JobError::Auth(AuthError::BudgetExceeded { budget, limit, .. }) => Some(format!(
                "Daily {budget} budget is {limit}; it resets at 00:00 UTC."
            )),
            JobError::ConfigurationRequired(m) => Some(m.clone()),
            JobError::ExportQuarantined(m) => Some(format!("Remove the secret-like content, then retry: {m}")),
            _ => None,
        }
    }

    /// Render as the uniform §8 error envelope for `op`.
    pub fn into_error_body(self, op: &str) -> ErrorBody {
        let (code, message, status, retryable, hint) = (
            self.code(),
            self.to_string(),
            self.status(),
            self.retryable(),
            self.hint(),
        );
        let mut detail = ErrorDetail::new(code, &message, status);
        detail.op = Some(op.to_string());
        detail.retryable = retryable;
        detail.hint = hint;
        ErrorBody::new(detail)
    }
}

/// Options for [`execute_scrape`].
#[derive(Debug, Clone)]
pub struct ScrapeExecutionOptions {
    /// Fetch-layer policy (SSRF grants, robots override, timeouts).
    pub fetch: FetchOptions,
    /// Strip boilerplate before Markdown conversion (default true).
    pub only_main_content: bool,
    /// Optional structured extraction (schema ladder) to run per page.
    pub extract: Option<ExtractSpec>,
    /// Render-path honesty note for `usage.render_reason`, when the
    /// caller drove a render decision (CLI auto/always paths).
    pub render_reason: Option<String>,
    /// Creating principal for the persisted snapshot (P4R-1):
    /// surfaces pass the authenticated principal id so the
    /// sync-scrape snapshot is recorded with a schema-v11 origin
    /// (principal + requested URL) and stays resolvable by its
    /// creator in answer/recall. `None` keeps the historical
    /// unattributed (owner-visible-only) write.
    pub creator_principal_id: Option<String>,
}

impl Default for ScrapeExecutionOptions {
    fn default() -> Self {
        ScrapeExecutionOptions {
            fetch: FetchOptions::default(),
            only_main_content: true,
            extract: None,
            render_reason: None,
            creator_principal_id: None,
        }
    }
}

/// Options for [`execute_map`].
#[derive(Debug, Clone, Default)]
pub struct MapExecutionOptions {
    /// Fetch-layer policy.
    pub fetch: FetchOptions,
    /// Include globs (empty = all links).
    pub include: Vec<String>,
    /// Exclude globs.
    pub exclude: Vec<String>,
}

/// Host part of an absolute URL (lowercased, port/brackets stripped) —
/// used for SSRF-grant host matching.
pub fn host_of_url(url: &str) -> String {
    let Some(rest) = url.split("://").nth(1) else {
        return String::new();
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let authority = authority.rsplit('@').next().unwrap_or_default();
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next().unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    host.to_lowercase()
}

/// Scrape one URL through the shared pipeline, persisting the snapshot
/// blob + row via `store` (content-addressed; the returned
/// `snapshot_id` is the persisted id). This is the Phase 1 CLI HTTP
/// scrape semantics, now shared with REST.
pub async fn execute_scrape<S: StateStore>(
    store: &S,
    url: &str,
    opts: &ScrapeExecutionOptions,
) -> Result<ScrapeResult, JobError> {
    execute_scrape_inner(url, opts, Some(store)).await
}

/// Identical pipeline without a store (CLI embedded scrape today):
/// no snapshot persistence, `snapshot_id` is the fetch-layer content
/// hash. Kept so the CLI signature/behaviour is unchanged; callers
/// with a store should prefer [`execute_scrape`].
pub async fn execute_scrape_no_store(
    url: &str,
    opts: &ScrapeExecutionOptions,
) -> Result<ScrapeResult, JobError> {
    execute_scrape_inner::<Store>(url, opts, None).await
}

async fn execute_scrape_inner<S: StateStore>(
    url: &str,
    opts: &ScrapeExecutionOptions,
    store: Option<&S>,
) -> Result<ScrapeResult, JobError> {
    let started = Instant::now();
    let outcome = nyx_fetch::fetch_url(url, &opts.fetch).await?;
    let content_type = outcome
        .headers
        .iter()
        .find(|(name, _)| name == "content-type")
        .map(|(_, value)| value.clone());
    let snapshot_id = match store {
        Some(store) => {
            store
                .put_snapshot_with_origin(
                    &outcome.body,
                    content_type.as_deref(),
                    opts.creator_principal_id.as_deref(),
                    Some(url),
                    now_unix(),
                )
                .await?
        }
        None => outcome.snapshot_id.clone(),
    };
    let html = String::from_utf8_lossy(&outcome.body);
    let extract_opts = nyx_extract::ExtractOptions {
        only_main_content: opts.only_main_content,
        ..nyx_extract::ExtractOptions::default()
    };
    let extraction = nyx_extract::extract(&html, Some(&outcome.final_url), &extract_opts);
    let extract = match &opts.extract {
        Some(spec) => {
            let outcome_rec = nyx_extract::extract_record(
                &html,
                Some(&outcome.final_url),
                &spec.schema,
                &spec.strategy,
            );
            match outcome_rec.records.into_iter().next() {
                Some(rec) => Some(ExtractResultData {
                    data: rec.data.clone(),
                    provenance: Provenance {
                        strategy: rec.provenance.strategy.clone(),
                        selector: rec.provenance.selector.clone(),
                        confidence: rec.provenance.confidence,
                        recipe_hash: rec.provenance.recipe_hash.clone(),
                        model: rec.provenance.model.clone(),
                    },
                    validation: rec.validation.clone(),
                }),
                None => Some(ExtractResultData {
                    data: serde_json::Value::Null,
                    provenance: Provenance {
                        strategy: spec.strategy.clone(),
                        selector: None,
                        confidence: 0.0,
                        recipe_hash: None,
                        model: None,
                    },
                    validation: outcome_rec.validation.clone(),
                }),
            }
        }
        None => None,
    };

    let final_host = host_of_url(&outcome.final_url);
    let internal = extraction
        .links
        .iter()
        .filter(|link| host_of_url(link) == final_host)
        .count() as u64;
    let total = extraction.links.len() as u64;
    let markdown_chars = extraction.markdown.chars().count() as u64;

    Ok(ScrapeResult {
        url: url.to_string(),
        final_url: outcome.final_url.clone(),
        snapshot_id,
        status: outcome.status,
        markdown: Some(extraction.markdown),
        links: Some(LinksInfo {
            count: total,
            internal,
            external: total - internal,
            items: extraction.links.clone(),
        }),
        screenshot_id: None,
        extract,
        metadata: PageMetadata {
            title: extraction.metadata.title,
            description: extraction.metadata.description,
            og: extraction.metadata.og,
            published_at: extraction.metadata.published_at,
            lang: extraction.metadata.lang,
            content_type,
        },
        source_trust: nyx_iface::SOURCE_TRUST.to_string(),
        usage: Usage {
            render: false,
            render_reason: opts.render_reason.clone(),
            requests: outcome.requests,
            retries: 0,
            bytes_in: outcome.body.len() as u64,
            duration_ms: started.elapsed().as_millis() as u64,
            markdown_chars,
            token_estimate: markdown_chars / 4,
        },
    })
}

/// Map one URL: fetch and return the link graph (no bodies stored;
/// include/exclude globs applied when supplied — the CLI path passes
/// none and keeps its historical behaviour).
pub async fn execute_map(
    url: &str,
    req: &MapRequest,
    opts: &MapExecutionOptions,
) -> Result<MapResult, JobError> {
    let outcome = nyx_fetch::fetch_url(url, &opts.fetch).await?;
    let html = String::from_utf8_lossy(&outcome.body);
    let extraction = nyx_extract::extract(
        &html,
        Some(&outcome.final_url),
        &nyx_extract::ExtractOptions::default(),
    );
    let include = if opts.include.is_empty() {
        req.include.clone()
    } else {
        opts.include.clone()
    };
    let links: Vec<String> = extraction
        .links
        .into_iter()
        .filter(|link| {
            let path = link_path(link);
            (include.is_empty()
                || include
                    .iter()
                    .any(|g| nyx_crawl::driver::glob_match(g, &path)))
                && !opts
                    .exclude
                    .iter()
                    .any(|g| nyx_crawl::driver::glob_match(g, &path))
        })
        .collect();
    Ok(MapResult {
        url: outcome.final_url.clone(),
        count: links.len() as u64,
        links,
    })
}

fn link_path(url: &str) -> String {
    match url.split("://").nth(1) {
        Some(rest) => match rest.find('/') {
            Some(idx) => rest[idx..].to_string(),
            None => "/".to_string(),
        },
        None => url.to_string(),
    }
}
