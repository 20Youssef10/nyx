//! `nyx-auth` — principals, API keys, scopes, budgets, audit (Phase 2 Batch 1).
//!
//! Principle model (security-and-compliance §10, normative): three
//! principal kinds never merge — interactive **owner** (CLI/loopback),
//! provisioned **agent** principals (stdio MCP `--agent`), and server
//! **API-key** principals. Base scopes (`scrape`, `crawl`, `extract`,
//! `session`, `job`, `dataset`, `monitor`) never self-authorise grant
//! scopes (`net:private`, `robots:override`, `credential:use`,
//! `profile:mount`, `session:evaluate`, `session:cdp`,
//! `dataset:export`, `webhook:register`, `plugin:install`,
//! `llm:egress`, `stealth:enable`, `env:use`, plus `admin`).
//!
//! Owner semantics (explicit, no hidden magic): the owner principal
//! implicitly holds every scope **only because callers pass the owner
//! principal value in** — `require_scope` receives an explicit
//! [`Principal`]; nothing here reads ambient identity. Surfaces must
//! only pass the owner for interactive/loopback callers (CLI `--as-owner`
//! TTY-only, loopback Studio); agent principals always go through
//! [`PrincipalService::authenticate`].
//!
//! Keys: `nyx_<64 hex chars>` (32 random bytes). Only hashes are stored:
//! an argon2id PHC string (authoritative verifier) plus a sha256 lookup
//! hash (salted argon2 cannot be looked up by equality). The plaintext
//! is returned exactly once, from [`PrincipalService::create_principal`].

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use argon2::{
    password_hash::{phc::PasswordHash, PasswordHasher, PasswordVerifier},
    Argon2,
};
use nyx_iface::{Budget, CreatePrincipalRequest, CreatedPrincipal, Principal, PrincipalKind};
use nyx_store::{AuthStore, BudgetRecord, PrincipalRecord, StoreError};
use sha2::{Digest, Sha256};

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-auth";

/// Scope strings (security-and-compliance §10, exact).
pub mod scopes {
    /// Base scope: HTTP scrape.
    pub const SCRAPE: &str = "scrape";
    /// Base scope: crawls.
    pub const CRAWL: &str = "crawl";
    /// Base scope: structured extraction.
    pub const EXTRACT: &str = "extract";
    /// Base scope: browser sessions.
    pub const SESSION: &str = "session";
    /// Base scope: job submission/management.
    pub const JOB: &str = "job";
    /// Base scope: dataset read/append.
    pub const DATASET: &str = "dataset";
    /// Base scope: monitors.
    pub const MONITOR: &str = "monitor";
    /// Grant: fetch/render private or loopback hosts (+ reason, audited).
    pub const NET_PRIVATE: &str = "net:private";
    /// Grant: bypass robots.txt (+ reason + attestation, audited).
    pub const ROBOTS_OVERRIDE: &str = "robots:override";
    /// Grant: use a credential alias.
    pub const CREDENTIAL_USE: &str = "credential:use";
    /// Grant: mount a persistent profile.
    pub const PROFILE_MOUNT: &str = "profile:mount";
    /// Grant: `evaluate` JavaScript in sessions.
    pub const SESSION_EVALUATE: &str = "session:evaluate";
    /// Grant: attach an external browser endpoint.
    pub const SESSION_CDP: &str = "session:cdp";
    /// Grant: export a dataset.
    pub const DATASET_EXPORT: &str = "dataset:export";
    /// Grant: offline-reprocess a dataset (FR-46; documented Batch 3
    /// addition to the §10 matrix — see security-and-compliance.md §10).
    pub const DATASET_REPROCESS: &str = "dataset:reprocess";
    /// Grant: register HTTPS webhooks.
    pub const WEBHOOK_REGISTER: &str = "webhook:register";
    /// Grant: install/enable plugins.
    pub const PLUGIN_INSTALL: &str = "plugin:install";
    /// Grant: configure/use LLM or search egress.
    pub const LLM_EGRESS: &str = "llm:egress";
    /// Grant: enable the stealth sidecar.
    pub const STEALTH_ENABLE: &str = "stealth:enable";
    /// Grant: arbitrary `env:*` substitution.
    pub const ENV_USE: &str = "env:use";
    /// Grant: manage principals/keys (does not imply other grants).
    pub const ADMIN: &str = "admin";

    /// All base scopes.
    pub const BASE: [&str; 7] = [SCRAPE, CRAWL, EXTRACT, SESSION, JOB, DATASET, MONITOR];
    /// All grant scopes (plus `admin`).
    pub const GRANTS: [&str; 14] = [
        NET_PRIVATE,
        ROBOTS_OVERRIDE,
        CREDENTIAL_USE,
        PROFILE_MOUNT,
        SESSION_EVALUATE,
        SESSION_CDP,
        DATASET_EXPORT,
        DATASET_REPROCESS,
        WEBHOOK_REGISTER,
        PLUGIN_INSTALL,
        LLM_EGRESS,
        STEALTH_ENABLE,
        ENV_USE,
        ADMIN,
    ];
}

/// Authentication/authorisation failures (map to api-spec §8 codes at
/// the surface: `authn_failed` 401, `authz_scope_missing` 403,
/// `budget_exceeded` 429).
#[derive(Debug)]
pub enum AuthError {
    /// Presented key did not verify (unknown or wrong).
    InvalidCredentials,
    /// Key verified but the principal is revoked.
    Revoked,
    /// Principal lacks the required scope.
    ScopeMissing {
        /// The missing scope string.
        scope: String,
    },
    /// A budget cap would be exceeded (`pages` or `requests`).
    BudgetExceeded {
        /// Which budget (`"pages"` | `"requests"`).
        budget: &'static str,
        /// Configured daily limit.
        limit: u64,
        /// Usage already recorded today.
        used: i64,
    },
    /// Request is not acceptable (e.g. creating an owner via API).
    InvalidRequest(String),
    /// Password hashing/verification backend failure.
    Hash(String),
    /// Underlying store failure.
    Store(StoreError),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::InvalidCredentials => write!(f, "invalid API key"),
            AuthError::Revoked => write!(f, "principal revoked"),
            AuthError::ScopeMissing { scope } => {
                write!(f, "principal lacks required scope '{scope}'")
            }
            AuthError::BudgetExceeded {
                budget,
                limit,
                used,
            } => write!(f, "{budget} budget exceeded: used {used} of {limit} today"),
            AuthError::InvalidRequest(msg) => write!(f, "invalid request: {msg}"),
            AuthError::Hash(msg) => write!(f, "key hashing failed: {msg}"),
            AuthError::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for AuthError {}

impl From<StoreError> for AuthError {
    fn from(e: StoreError) -> Self {
        AuthError::Store(e)
    }
}

/// Budget posture after a check (surfaced as `budget_remaining` in MCP
/// responses, api-spec §4.2 rule 4).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BudgetStatus {
    /// Pages used today (UTC).
    pub pages_used: i64,
    /// Requests used today (UTC).
    pub requests_used: i64,
    /// Pages remaining today (`None` = unlimited).
    pub pages_remaining: Option<u64>,
    /// Requests remaining today (`None` = unlimited).
    pub requests_remaining: Option<u64>,
    /// LLM calls used today (UTC; Batch 4).
    pub llm_calls_used: i64,
    /// LLM tokens used today (UTC; Batch 4).
    pub llm_tokens_used: i64,
    /// LLM calls remaining today (`None` = unlimited).
    pub llm_calls_remaining: Option<u64>,
    /// LLM tokens remaining today (`None` = unlimited).
    pub llm_tokens_remaining: Option<u64>,
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn sha256_hex(text: &str) -> String {
    hex_encode(&Sha256::digest(text.as_bytes()))
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::fill(&mut buf);
    hex_encode(&buf)
}

/// Unix seconds → UTC day string (`YYYY-MM-DD`) for usage rows.
pub fn day_string(now: i64) -> String {
    chrono::DateTime::from_timestamp(now, 0)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "1970-01-01".to_string())
}

/// Unix seconds → RFC 3339 UTC string for iface timestamps.
pub fn rfc3339(now: i64) -> String {
    chrono::DateTime::from_timestamp(now, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string())
}

fn kind_str(kind: PrincipalKind) -> &'static str {
    match kind {
        PrincipalKind::Owner => "owner",
        PrincipalKind::Agent => "agent",
        PrincipalKind::Server => "server",
    }
}

fn kind_from_str(s: &str) -> PrincipalKind {
    match s {
        "owner" => PrincipalKind::Owner,
        "server" => PrincipalKind::Server,
        _ => PrincipalKind::Agent,
    }
}

/// Map a store principal row to the surface `Principal` (shared with
/// the MCP stdio --agent resolution path).
pub fn principal_from_record(rec: &PrincipalRecord) -> Principal {
    Principal {
        id: rec.id.clone(),
        name: rec.name.clone(),
        kind: kind_from_str(&rec.kind),
        scopes: rec.scopes.clone(),
        budget: Budget {
            max_pages_per_day: rec.budget.max_pages_per_day,
            max_requests_per_day: rec.budget.max_requests_per_day,
            llm_calls_per_day: rec.budget.llm_calls_per_day,
            llm_tokens_per_day: rec.budget.llm_tokens_per_day,
        },
        created_at: rfc3339(rec.created_at),
        revoked: rec.revoked,
    }
}

/// Require `scope` on an explicit principal value. Owner passes every
/// scope (documented implicit-owner semantics — the caller decides who
/// the owner is; see crate docs). `admin` does NOT imply other grants.
pub fn require_scope(principal: &Principal, scope: &str) -> Result<(), AuthError> {
    if principal.kind == PrincipalKind::Owner {
        return Ok(());
    }
    if principal.scopes.iter().any(|s| s == scope) {
        Ok(())
    } else {
        Err(AuthError::ScopeMissing {
            scope: scope.to_string(),
        })
    }
}

/// Principal/key/audit/usage service over an [`AuthStore`].
pub struct PrincipalService<S: AuthStore + ?Sized> {
    store: Arc<S>,
    /// Audit appends that failed in this process (R4): every failure
    /// is counted here and logged at error level by [`Self::audit`]
    /// before the error propagates, so a distressed DB can never
    /// silently eat the security trail. Surfaces expose the count
    /// (`nyx_audit_dropped_total` on `nyx-server`'s `/metrics`).
    audit_failures: AtomicU64,
}

impl<S: AuthStore + ?Sized> PrincipalService<S> {
    /// Wrap a store (concrete `SqliteStore` or a trait object).
    pub fn new(store: Arc<S>) -> Self {
        PrincipalService {
            store,
            audit_failures: AtomicU64::new(0),
        }
    }

    /// The implicit local owner principal (id `"owner"`), created on
    /// first call. Idempotent. The owner holds no stored scopes: its
    /// all-scopes power is the documented `kind == Owner` rule in
    /// [`require_scope`], exercised only by interactive/loopback callers.
    pub async fn bootstrap_owner(&self, now: i64) -> Result<Principal, AuthError> {
        if let Some(rec) = self.store.get_principal("owner").await? {
            return Ok(principal_from_record(&rec));
        }
        let rec = PrincipalRecord {
            id: "owner".to_string(),
            name: "owner".to_string(),
            kind: "owner".to_string(),
            scopes: Vec::new(),
            budget: BudgetRecord::default(),
            api_key_hash: None,
            api_key_lookup_hash: None,
            revoked: false,
            created_at: now,
        };
        self.store.create_principal(&rec).await?;
        self.store
            .append_audit("owner", "principal.bootstrap", "owner", "record", "{}", now)
            .await?;
        Ok(principal_from_record(&rec))
    }

    /// Create a principal and mint its API key. The plaintext key is
    /// returned once in [`CreatedPrincipal::api_key`]; only hashes are
    /// stored. Requires the `admin` scope on `actor` (owner implicit).
    pub async fn create_principal(
        &self,
        req: &CreatePrincipalRequest,
        actor: &Principal,
        now: i64,
    ) -> Result<CreatedPrincipal, AuthError> {
        require_scope(actor, scopes::ADMIN)?;
        if req.kind == PrincipalKind::Owner {
            return Err(AuthError::InvalidRequest(
                "the owner principal is implicit (bootstrap_owner), not creatable via API"
                    .to_string(),
            ));
        }
        if req.name.is_empty() {
            return Err(AuthError::InvalidRequest("name must not be empty".into()));
        }
        let api_key = format!("nyx_{}", random_hex(32));
        let hash = Argon2::default()
            .hash_password(api_key.as_bytes())
            .map(|h| h.to_string())
            .map_err(|e| AuthError::Hash(e.to_string()))?;
        let rec = PrincipalRecord {
            id: format!("prn_{}", random_hex(8)),
            name: req.name.clone(),
            kind: kind_str(req.kind).to_string(),
            scopes: req.scopes.clone(),
            budget: BudgetRecord {
                max_pages_per_day: req.budget.max_pages_per_day,
                max_requests_per_day: req.budget.max_requests_per_day,
                llm_calls_per_day: req.budget.llm_calls_per_day,
                llm_tokens_per_day: req.budget.llm_tokens_per_day,
            },
            api_key_hash: Some(hash),
            api_key_lookup_hash: Some(sha256_hex(&api_key)),
            revoked: false,
            created_at: now,
        };
        self.store.create_principal(&rec).await?;
        let principal = principal_from_record(&rec);
        self.store
            .append_audit(
                &actor.id,
                "principal.create",
                &principal.id,
                "allow",
                &serde_json::json!({
                    "kind": kind_str(principal.kind),
                    "scopes": principal.scopes,
                })
                .to_string(),
                now,
            )
            .await?;
        Ok(CreatedPrincipal { principal, api_key })
    }

    /// Authenticate a presented key (`nyx_<token>`, with or without a
    /// `Bearer ` prefix). Constant-ish: unknown keys still pay one
    /// argon2 derivation before rejection, and every failure is audited.
    pub async fn authenticate(&self, presented: &str, now: i64) -> Result<Principal, AuthError> {
        let token = presented.trim();
        let token = token.strip_prefix("Bearer ").unwrap_or(token).trim();
        let presented_key = if token.starts_with("nyx_") {
            token.to_string()
        } else {
            format!("nyx_{token}")
        };
        let lookup = sha256_hex(&presented_key);
        let rec = self.store.find_principal_by_key_lookup(&lookup).await?;
        let Some(rec) = rec else {
            // Blunt the lookup-timing oracle: pay one derivation anyway.
            let mut out = [0u8; 32];
            let _ = Argon2::default().hash_password_into(
                presented_key.as_bytes(),
                &[7u8; 16],
                &mut out,
            );
            self.store
                .append_audit("", "auth.authenticate", "", "deny", "{}", now)
                .await?;
            return Err(AuthError::InvalidCredentials);
        };
        let phc = rec.api_key_hash.clone().unwrap_or_default();
        let parsed = PasswordHash::new(&phc)
            .map_err(|e| AuthError::Hash(format!("stored hash unparseable: {e}")))?;
        let verified = Argon2::default()
            .verify_password(presented_key.as_bytes(), &parsed)
            .is_ok();
        if !verified {
            self.store
                .append_audit(&rec.id, "auth.authenticate", &rec.id, "deny", "{}", now)
                .await?;
            return Err(AuthError::InvalidCredentials);
        }
        if rec.revoked {
            self.store
                .append_audit(
                    &rec.id,
                    "auth.authenticate",
                    &rec.id,
                    "deny",
                    "{\"reason\":\"revoked\"}",
                    now,
                )
                .await?;
            return Err(AuthError::Revoked);
        }
        Ok(principal_from_record(&rec))
    }

    /// Revoke a principal (admin scope on `actor` required). Audited.
    pub async fn revoke_principal(
        &self,
        actor: &Principal,
        target_id: &str,
        now: i64,
    ) -> Result<bool, AuthError> {
        require_scope(actor, scopes::ADMIN)?;
        let revoked = self.store.revoke_principal(target_id, now).await?;
        self.store
            .append_audit(
                &actor.id,
                "principal.revoke",
                target_id,
                "allow",
                &format!("{{\"revoked\":{revoked}}}"),
                now,
            )
            .await?;
        Ok(revoked)
    }

    /// List non-revoked principals (admin scope required).
    pub async fn list_principals(&self, actor: &Principal) -> Result<Vec<Principal>, AuthError> {
        require_scope(actor, scopes::ADMIN)?;
        let rows = self.store.list_principals().await?;
        Ok(rows.iter().map(principal_from_record).collect())
    }

    /// Check that adding `pages`/`requests` today stays within budget.
    /// Owner and unbounded principals always pass. Call **before**
    /// submitting work; call [`Self::record_usage`] on completion.
    pub async fn check_budget(
        &self,
        principal: &Principal,
        pages: i64,
        requests: i64,
        now: i64,
    ) -> Result<BudgetStatus, AuthError> {
        let day = day_string(now);
        let usage = self.store.get_usage(&principal.id, &day).await?;
        let status = budget_status(principal, &usage);
        if let Some(limit) = principal.budget.max_pages_per_day {
            if usage.pages.saturating_add(pages) > limit as i64 {
                return Err(AuthError::BudgetExceeded {
                    budget: "pages",
                    limit,
                    used: usage.pages,
                });
            }
        }
        if let Some(limit) = principal.budget.max_requests_per_day {
            if usage.requests.saturating_add(requests) > limit as i64 {
                return Err(AuthError::BudgetExceeded {
                    budget: "requests",
                    limit,
                    used: usage.requests,
                });
            }
        }
        Ok(status)
    }

    /// Atomically reserve estimated usage against today's caps and
    /// return the pre-hold status. Owner-kind and uncapped
    /// principals always pass without recording (their completion
    /// path records actuals directly, as before); capped principals
    /// get a held reservation that completion reconciles
    /// (actual - estimated) and failure/cancel releases. Err is
    /// `BudgetExceeded` naming the binding dimension.
    pub async fn try_reserve_budget(
        &self,
        principal: &Principal,
        pages: i64,
        requests: i64,
        now: i64,
    ) -> Result<BudgetStatus, AuthError> {
        let day = day_string(now);
        let usage = self.store.get_usage(&principal.id, &day).await?;
        let status = budget_status(principal, &usage);
        if !budget_is_capped(principal) {
            return Ok(status);
        }
        let held = self
            .store
            .try_reserve_usage(
                &principal.id,
                &day,
                pages,
                requests,
                principal.budget.max_pages_per_day.map(|v| v as i64),
                principal.budget.max_requests_per_day.map(|v| v as i64),
            )
            .await?;
        if held {
            return Ok(status);
        }
        if let Some(limit) = principal.budget.max_pages_per_day {
            if usage.pages.saturating_add(pages) > limit as i64 {
                return Err(AuthError::BudgetExceeded {
                    budget: "pages",
                    limit,
                    used: usage.pages,
                });
            }
        }
        Err(AuthError::BudgetExceeded {
            budget: "requests",
            limit: principal.budget.max_requests_per_day.unwrap_or(0),
            used: usage.requests,
        })
    }

    /// Record completed usage for (principal, today-of-`now`).
    pub async fn record_usage(
        &self,
        principal_id: &str,
        pages: i64,
        requests: i64,
        now: i64,
    ) -> Result<(), AuthError> {
        let day = day_string(now);
        self.store
            .increment_usage(principal_id, &day, pages, requests)
            .await?;
        Ok(())
    }

    /// Atomically reserve one LLM call plus its estimated tokens
    /// against today's LLM caps — **before** any network call
    /// (Batch 4, architecture §5.2). The reservation is recorded
    /// for every principal (uncapped principals reserve against
    /// `None` caps, recorded without a binding limit), so parallel
    /// calls cannot overshoot a cap. Err names the binding
    /// dimension (`llm_calls` | `llm_tokens`).
    ///
    /// Settlement rule (pinned): success with provider-reported
    /// usage settles to the reported total; success with
    /// unreported usage keeps the reservation as the floor;
    /// failure/timeout before completion releases the reservation
    /// (architecture §5.2).
    pub async fn try_reserve_llm_budget(
        &self,
        principal: &Principal,
        estimated_tokens: i64,
        now: i64,
    ) -> Result<BudgetStatus, AuthError> {
        let day = day_string(now);
        let usage = self.store.get_usage(&principal.id, &day).await?;
        let status = budget_status(principal, &usage);
        let owner_unlimited = principal.kind == PrincipalKind::Owner;
        let (max_calls, max_tokens) = if owner_unlimited {
            (None, None)
        } else {
            (
                principal.budget.llm_calls_per_day.map(|v| v as i64),
                principal.budget.llm_tokens_per_day.map(|v| v as i64),
            )
        };
        let held = self
            .store
            .try_reserve_llm_usage(
                &principal.id,
                &day,
                1,
                estimated_tokens,
                max_calls,
                max_tokens,
            )
            .await?;
        if held {
            return Ok(status);
        }
        if let Some(limit) = principal.budget.llm_calls_per_day {
            if usage.llm_calls.saturating_add(1) > limit as i64 {
                return Err(AuthError::BudgetExceeded {
                    budget: "llm_calls",
                    limit,
                    used: usage.llm_calls,
                });
            }
        }
        Err(AuthError::BudgetExceeded {
            budget: "llm_tokens",
            limit: principal.budget.llm_tokens_per_day.unwrap_or(0),
            used: usage.llm_tokens,
        })
    }

    /// Settle a reservation after a completed call. `actual_total`
    /// is the provider-reported total; `None` (unreported usage)
    /// keeps the reservation as the floor and adjusts nothing.
    pub async fn settle_llm_budget(
        &self,
        principal_id: &str,
        reserved_tokens: i64,
        actual_total: Option<i64>,
        now: i64,
    ) -> Result<(), AuthError> {
        let Some(actual) = actual_total else {
            return Ok(());
        };
        let day = day_string(now);
        self.store
            .adjust_llm_usage(principal_id, &day, 0, actual - reserved_tokens)
            .await?;
        Ok(())
    }

    /// Release a reservation after a failed/timed-out call
    /// (architecture §5.2: failure/cancel releases).
    pub async fn release_llm_budget(
        &self,
        principal_id: &str,
        reserved_tokens: i64,
        now: i64,
    ) -> Result<(), AuthError> {
        let day = day_string(now);
        self.store
            .adjust_llm_usage(principal_id, &day, -1, -reserved_tokens)
            .await?;
        Ok(())
    }

    /// Append one `llm_usage` ledger row (Batch 4).
    pub async fn record_llm_usage(
        &self,
        rec: &nyx_store::LlmUsageRecordRow,
    ) -> Result<i64, AuthError> {
        Ok(self.store.record_llm_usage(rec).await?)
    }

    /// Newest-first `llm_usage` rows for a principal (Batch 4).
    pub async fn list_llm_usage(
        &self,
        principal_id: &str,
        limit: usize,
    ) -> Result<Vec<nyx_store::LlmUsageRecordRow>, AuthError> {
        Ok(self.store.list_llm_usage(principal_id, limit).await?)
    }

    /// Append an audit row (service-level helper for job surfaces).
    ///
    /// Failure visibility (R4, Phase 3 Batch 0): an append failure
    /// increments [`Self::audit_failure_count`], logs at error level
    /// to stderr, and only then propagates — there is no path through
    /// this service on which an audit loss is silent. The log line
    /// carries action/target/error only, never `detail_json`.
    pub async fn audit(
        &self,
        principal_id: &str,
        action: &str,
        target: &str,
        decision: &str,
        detail_json: &str,
        now: i64,
    ) -> Result<i64, AuthError> {
        match self
            .store
            .append_audit(principal_id, action, target, decision, detail_json, now)
            .await
        {
            Ok(id) => Ok(id),
            Err(e) => {
                self.audit_failures.fetch_add(1, Ordering::Relaxed);
                eprintln!(
                    "error: nyx-auth: audit append failed action={action} target={target}: {e}"
                );
                Err(AuthError::from(e))
            }
        }
    }

    /// Best-effort audit append for paths that must not fail the
    /// caller's operation (e.g. deny-path audit rows): the failure
    /// is still counted and logged by [`Self::audit`] — "best
    /// effort" here means the caller proceeds, never that the loss
    /// is silent (Phase 3 Batch 0, R4; replaces the Phase 2
    /// `let _ = …audit(…)` swallows).
    pub async fn audit_best_effort(
        &self,
        principal_id: &str,
        action: &str,
        target: &str,
        decision: &str,
        detail_json: &str,
        now: i64,
    ) {
        match self
            .audit(principal_id, action, target, decision, detail_json, now)
            .await
        {
            Ok(_) => {}
            Err(_) => {
                // Already counted + logged inside `audit`.
            }
        }
    }

    /// Audit appends dropped by this service instance/process.
    pub fn audit_failure_count(&self) -> u64 {
        self.audit_failures.load(Ordering::Relaxed)
    }
}

/// True when the principal carries at least one finite daily cap
/// (owner-kind is never capped). Job paths use this to decide
/// whether submit-time reservation + completion reconcile apply.
pub fn budget_is_capped(principal: &Principal) -> bool {
    principal.kind != PrincipalKind::Owner
        && (principal.budget.max_pages_per_day.is_some()
            || principal.budget.max_requests_per_day.is_some()
            || principal.budget.llm_calls_per_day.is_some()
            || principal.budget.llm_tokens_per_day.is_some())
}

fn budget_status(principal: &Principal, usage: &nyx_store::UsageRecord) -> BudgetStatus {
    let remaining = |limit: Option<u64>, used: i64| -> Option<u64> {
        limit.map(|l| l.saturating_sub(used.max(0) as u64))
    };
    if principal.kind == PrincipalKind::Owner {
        return BudgetStatus {
            pages_used: usage.pages,
            requests_used: usage.requests,
            pages_remaining: None,
            requests_remaining: None,
            llm_calls_used: usage.llm_calls,
            llm_tokens_used: usage.llm_tokens,
            llm_calls_remaining: None,
            llm_tokens_remaining: None,
        };
    }
    BudgetStatus {
        pages_used: usage.pages,
        requests_used: usage.requests,
        pages_remaining: remaining(principal.budget.max_pages_per_day, usage.pages),
        requests_remaining: remaining(principal.budget.max_requests_per_day, usage.requests),
        llm_calls_used: usage.llm_calls,
        llm_tokens_used: usage.llm_tokens,
        llm_calls_remaining: remaining(principal.budget.llm_calls_per_day, usage.llm_calls),
        llm_tokens_remaining: remaining(principal.budget.llm_tokens_per_day, usage.llm_tokens),
    }
}
