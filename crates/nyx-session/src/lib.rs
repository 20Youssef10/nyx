//! `nyx-session` — browser-session platform service (Phase 3 Batch 1).
//!
//! Owns the session lifecycle state machine, the durable ActionLog, and
//! the session-wiring **Gate B** controls (architecture §1–§2): every
//! action is grant-checked per session and per navigation, every action
//! (allowed *and* denied) is appended to both the persistent audit log
//! and the durable ActionLog, and the consequential classes
//! (`evaluate`, cdp attach, credential fills, profile mounts)
//! **fail closed** when the audit append fails — on allows and on
//! denials alike. Batch 2 wires the credential/profile classes to
//! the `nyx-vault` lease surfaces behind those same gates.
//!
//! Hosting (architecture §1.6): `nyx serve` is the primary pool owner;
//! stdio `nyx mcp` hosts sessions engine-direct for its process
//! lifetime; CLI `session run` is a one-shot embedded host. There is
//! no cross-process attach except through `serve` or an explicit
//! external CDP endpoint under the `session:cdp` consequential class.
//!
//! Page content is always `source_trust: untrusted_web_content`: it
//! never authorises tools, credentials, scopes, private hosts, or
//! `evaluate`. Snapshot attribution (R9): every session-created
//! snapshot is stored through
//! [`nyx_store::SessionStore::put_snapshot_attributed`] carrying the
//! session id and creating principal id — no owner-invisible class.

pub mod script;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use nyx_auth::{require_scope, scopes, AuthError, PrincipalService};
use nyx_iface::{
    ActionResult, CloseSessionRequest, CreateSessionRequest, ErrorDetail, FillValue, Principal,
    SessionActRequest, SessionAction, SessionBudget, SessionInfo, SessionState, SessionSummary,
    Target,
};
use nyx_store::{now_unix, SessionStore};
use sha2::{Digest, Sha256};

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-session";

/// Default idle TTL in seconds (architecture §1.6).
pub const DEFAULT_IDLE_TTL_S: i64 = 600;
/// Default hard TTL in seconds (architecture §1.6).
pub const DEFAULT_HARD_TTL_S: i64 = 7200;
/// Default per-principal concurrent-session cap (owner is uncapped).
pub const DEFAULT_MAX_CONCURRENT_SESSIONS: usize = 8;
/// Supported engine names (unknown engines refuse `configuration_required`).
pub const SUPPORTED_ENGINES: [&str; 1] = ["chromium"];
/// Evaluate timeout (adapter-enforced result/time caps live in render).
pub const EVALUATE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn sha256_hex(text: &str) -> String {
    hex_lower(&Sha256::digest(text.as_bytes()))
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::fill(&mut buf);
    hex_lower(&buf)
}

/// RFC 3339 UTC formatting (mirrors `nyx-auth::rfc3339` shape).
fn rfc3339(now: i64) -> String {
    chrono::DateTime::from_timestamp(now, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string())
}

/// Origin (`scheme://host[:port]`) of a URL string, for audit detail.
fn origin_of(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(u) => match u.port() {
            Some(p) => format!("{}://{}:{p}", u.scheme(), u.host_str().unwrap_or_default()),
            None => format!("{}://{}", u.scheme(), u.host_str().unwrap_or_default()),
        },
        Err(_) => String::new(),
    }
}

// ---------------------------------------------------------------------------
// errors
// ---------------------------------------------------------------------------

/// Session-service failure (mapped to §8 codes by the surfaces).
#[derive(Debug)]
pub enum SessionError {
    /// Session id unknown **or owned by another principal** (not-found
    /// semantics — existence never leaks across principals).
    NotFound,
    /// Session exists but is closed/failed (terminal).
    Closed,
    /// Principal lacks a required scope (per-action result, or
    /// create-level refusal).
    ScopeMissing(String),
    /// Consequential audit append failed: the action did not execute
    /// (fail-closed, architecture §2.2).
    AuditUnavailable(String),
    /// Per-principal concurrent-session cap reached.
    CapExceeded(String),
    /// Idle/hard TTL expired (session closed by touch).
    Expired(String),
    /// Unknown engine / no browser configured (503 class).
    ConfigurationRequired(String),
    /// Batch-2 class (credential/profile) not yet available: fail-closed.
    NotYetAvailable(String),
    /// Vault failure (locked / not found / origin mismatch / sealed
    /// open failure). Messages are fixed strings from `nyx-vault` —
    /// never secret material.
    Vault(nyx_vault::VaultError),
    /// Render adapter failure.
    Render(nyx_render::RenderError),
    /// Auth backend failure.
    Auth(AuthError),
    /// Store failure.
    Store(nyx_store::StoreError),
    /// Invalid request (bad TTLs, empty batches, …).
    InvalidRequest(String),
}

impl SessionError {
    /// Canonical §8 error code for this failure.
    pub fn code(&self) -> &'static str {
        match self {
            SessionError::NotFound => "not_found",
            SessionError::Closed => "session_closed",
            SessionError::ScopeMissing(_) => "authz_scope_missing",
            SessionError::AuditUnavailable(_) => "storage_busy",
            SessionError::CapExceeded(_) => "budget_exceeded",
            SessionError::Expired(_) => "session_expired",
            SessionError::ConfigurationRequired(_) => "configuration_required",
            SessionError::NotYetAvailable(_) => "configuration_required",
            SessionError::Vault(e) => e.code(),
            SessionError::Render(nyx_render::RenderError::BudgetExceeded(_)) => "budget_exceeded",
            SessionError::Render(nyx_render::RenderError::ElementNotFound(_)) => {
                "element_not_found"
            }
            SessionError::Render(nyx_render::RenderError::StaleRef(_)) => "element_not_found",
            SessionError::Render(nyx_render::RenderError::RobotsDisallowed(_)) => {
                "robots_disallowed"
            }
            SessionError::Render(nyx_render::RenderError::NavigationTimeout(_)) => "action_timeout",
            SessionError::Render(nyx_render::RenderError::UnsupportedCapability(_)) => {
                "configuration_required"
            }
            SessionError::Render(nyx_render::RenderError::EvaluateDenied(_)) => "evaluate_denied",
            SessionError::Render(_) => "navigation_failed",
            SessionError::Auth(AuthError::ScopeMissing { .. }) => "authz_scope_missing",
            SessionError::Auth(_) => "authn_failed",
            SessionError::Store(_) => "storage_busy",
            SessionError::InvalidRequest(_) => "invalid_request",
        }
    }

    /// HTTP status for REST mapping (§8).
    pub fn status(&self) -> u16 {
        match self.code() {
            "not_found" => 404,
            "authz_scope_missing"
            | "authn_failed"
            | "credential_origin_mismatch"
            | "credential_not_found" => 403,
            "configuration_required" => 503,
            "budget_exceeded" => 429,
            "storage_busy" => 503,
            "element_not_found" => 422,
            "action_timeout" => 422,
            _ => 422,
        }
    }

    /// Typed §8 detail for per-action results.
    pub fn detail(&self) -> ErrorDetail {
        let message = match self {
            SessionError::NotFound => "session not found".to_string(),
            SessionError::Closed => "session is closed".to_string(),
            SessionError::ScopeMissing(s) => format!("missing grant scope '{s}'"),
            SessionError::AuditUnavailable(m) => {
                format!("audit append failed; consequential action refused fail-closed: {m}")
            }
            SessionError::CapExceeded(m) => m.clone(),
            SessionError::Expired(m) => m.clone(),
            SessionError::ConfigurationRequired(m) => m.clone(),
            SessionError::NotYetAvailable(m) => m.clone(),
            SessionError::Vault(e) => e.to_string(),
            SessionError::Render(e) => e.to_string(),
            SessionError::Auth(e) => e.to_string(),
            SessionError::Store(e) => e.to_string(),
            SessionError::InvalidRequest(m) => m.clone(),
        };
        let mut detail = ErrorDetail::new(self.code(), &message, self.status());
        detail.retryable = matches!(self, SessionError::AuditUnavailable(_));
        detail
    }
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.detail().message)
    }
}

impl std::error::Error for SessionError {}

impl From<nyx_render::RenderError> for SessionError {
    fn from(e: nyx_render::RenderError) -> Self {
        SessionError::Render(e)
    }
}

impl From<AuthError> for SessionError {
    fn from(e: AuthError) -> Self {
        SessionError::Auth(e)
    }
}

impl From<nyx_store::StoreError> for SessionError {
    fn from(e: nyx_store::StoreError) -> Self {
        SessionError::Store(e)
    }
}

impl From<nyx_vault::VaultError> for SessionError {
    fn from(e: nyx_vault::VaultError) -> Self {
        SessionError::Vault(e)
    }
}

/// Audit-appender abstraction (the persistent `audit_events` log behind
/// `PrincipalService::audit`, injectable for failure-injection tests).
#[async_trait]
pub trait AuditSink: Send + Sync {
    /// Append one audit row; Err means the consequential class fails closed.
    async fn append(
        &self,
        principal_id: &str,
        action: &str,
        target: &str,
        decision: &str,
        detail_json: &str,
        now: i64,
    ) -> Result<i64, AuthError>;
}

/// `AuditSink` over the shared principal service (production wiring).
pub struct PrincipalAuditSink<S: nyx_store::AuthStore + ?Sized> {
    inner: Arc<PrincipalService<S>>,
}

impl<S: nyx_store::AuthStore + ?Sized> PrincipalAuditSink<S> {
    /// Wrap the shared principal service.
    pub fn new(inner: Arc<PrincipalService<S>>) -> Self {
        PrincipalAuditSink { inner }
    }
}

#[async_trait]
impl<S: nyx_store::AuthStore + ?Sized> AuditSink for PrincipalAuditSink<S> {
    async fn append(
        &self,
        principal_id: &str,
        action: &str,
        target: &str,
        decision: &str,
        detail_json: &str,
        now: i64,
    ) -> Result<i64, AuthError> {
        self.inner
            .audit(principal_id, action, target, decision, detail_json, now)
            .await
    }
}

// ---------------------------------------------------------------------------
// driver (adapter boundary above the trait)
// ---------------------------------------------------------------------------

/// Everything the session service needs from one live browser runtime,
/// expressed only in `nyx-iface` types + std (no CDP types above the
/// trait). Motions are performed through the `nyx-render` typed trait
/// surface; extraction/attribution are composed in the service.
#[async_trait]
pub trait SessionDriver: Send {
    /// Navigate (gated path inside the adapter).
    async fn navigate(&mut self, url: &str) -> Result<String, nyx_render::RenderError>;
    /// Current committed URL, when known.
    async fn current_url(&self) -> Option<String>;
    /// Post-render HTML bytes (extraction input; data, never authority).
    async fn page_content(&mut self) -> Result<String, nyx_render::RenderError>;
    /// Interactive element dump (`List` action / failure hints).
    async fn dom_dump(&mut self) -> Result<nyx_iface::ElementDump, nyx_render::RenderError>;
    /// Trusted-input click (dom or coord mode).
    async fn click(
        &mut self,
        target: &Target,
        mode: nyx_iface::ClickMode,
    ) -> Result<(), nyx_render::RenderError>;
    /// Trusted-input fill with literal text (value already resolved).
    async fn fill(&mut self, target: &Target, value: &str) -> Result<(), nyx_render::RenderError>;
    /// Choose an option in a `<select>`.
    async fn select(
        &mut self,
        target: &Target,
        choice: &nyx_iface::SelectChoice,
    ) -> Result<(), nyx_render::RenderError>;
    /// Hover.
    async fn hover(&mut self, target: &Target) -> Result<(), nyx_render::RenderError>;
    /// Scroll.
    async fn scroll(&mut self, spec: &nyx_iface::ScrollSpec)
        -> Result<(), nyx_render::RenderError>;
    /// Press a key chord.
    async fn press_key(
        &mut self,
        key: &str,
        modifiers: &[String],
    ) -> Result<(), nyx_render::RenderError>;
    /// Wait for a condition.
    async fn wait_for(
        &mut self,
        spec: &nyx_iface::WaitSpec,
        timeout: std::time::Duration,
    ) -> Result<(), nyx_render::RenderError>;
    /// Screenshot bytes.
    async fn screenshot(
        &mut self,
        full: bool,
        format: &str,
    ) -> Result<Vec<u8>, nyx_render::RenderError>;
    /// Evaluate JS (grant + elicitation already enforced by the service).
    async fn evaluate(
        &mut self,
        script: &str,
        timeout: std::time::Duration,
    ) -> Result<serde_json::Value, nyx_render::RenderError>;
    /// Orderly close (attached runtimes close the connection only).
    async fn close_driver(&mut self) -> Result<(), nyx_render::RenderError>;
    /// Export storage state for sealed profile persistence (Batch 2).
    /// The result is sealed by the profile provider before it touches
    /// the store; it is never logged here.
    async fn export_storage_state(
        &mut self,
    ) -> Result<nyx_iface::StorageState, nyx_render::RenderError> {
        Err(nyx_render::RenderError::UnsupportedCapability(
            "export_storage_state",
        ))
    }
    /// Import cookies into the browser context.
    async fn import_cookies(
        &mut self,
        _cookies: &[nyx_iface::CookieRecord],
    ) -> Result<(), nyx_render::RenderError> {
        Err(nyx_render::RenderError::UnsupportedCapability(
            "import_cookies",
        ))
    }
    /// Import localStorage entries; the driver must currently be at
    /// `origin` (the service navigates through its gated path first).
    async fn import_local_storage(
        &mut self,
        _origin: &str,
        _entries: &[nyx_iface::LocalStorageEntry],
    ) -> Result<(), nyx_render::RenderError> {
        Err(nyx_render::RenderError::UnsupportedCapability(
            "import_local_storage",
        ))
    }
}

#[async_trait]
impl SessionDriver for nyx_render::ChromiumCdpRuntime {
    async fn navigate(&mut self, url: &str) -> Result<String, nyx_render::RenderError> {
        <nyx_render::ChromiumCdpRuntime as nyx_render::BrowserRuntime>::navigate(self, url).await?;
        Ok(self.page_url().await.unwrap_or_else(|| url.to_string()))
    }
    async fn current_url(&self) -> Option<String> {
        self.page_url().await
    }
    async fn page_content(&mut self) -> Result<String, nyx_render::RenderError> {
        // UFCS to the inherent impl (same-name trait method would recurse).
        nyx_render::ChromiumCdpRuntime::page_content(self).await
    }
    async fn dom_dump(&mut self) -> Result<nyx_iface::ElementDump, nyx_render::RenderError> {
        use nyx_render::BrowserRuntime as _;
        self.dom_dump_interactive().await
    }
    async fn click(
        &mut self,
        target: &Target,
        mode: nyx_iface::ClickMode,
    ) -> Result<(), nyx_render::RenderError> {
        use nyx_render::BrowserRuntime as _;
        self.click_typed(target, mode).await
    }
    async fn fill(&mut self, target: &Target, value: &str) -> Result<(), nyx_render::RenderError> {
        use nyx_render::BrowserRuntime as _;
        self.fill_typed(target, value).await
    }
    async fn select(
        &mut self,
        target: &Target,
        choice: &nyx_iface::SelectChoice,
    ) -> Result<(), nyx_render::RenderError> {
        use nyx_render::BrowserRuntime as _;
        self.select_typed(target, choice).await
    }
    async fn hover(&mut self, target: &Target) -> Result<(), nyx_render::RenderError> {
        <nyx_render::ChromiumCdpRuntime as nyx_render::BrowserRuntime>::hover(self, target).await
    }
    async fn scroll(
        &mut self,
        spec: &nyx_iface::ScrollSpec,
    ) -> Result<(), nyx_render::RenderError> {
        <nyx_render::ChromiumCdpRuntime as nyx_render::BrowserRuntime>::scroll(self, spec).await
    }
    async fn press_key(
        &mut self,
        key: &str,
        modifiers: &[String],
    ) -> Result<(), nyx_render::RenderError> {
        <nyx_render::ChromiumCdpRuntime as nyx_render::BrowserRuntime>::press_key(
            self, key, modifiers,
        )
        .await
    }
    async fn wait_for(
        &mut self,
        spec: &nyx_iface::WaitSpec,
        timeout: std::time::Duration,
    ) -> Result<(), nyx_render::RenderError> {
        use nyx_render::BrowserRuntime as _;
        self.wait_for_typed(spec, timeout).await
    }
    async fn screenshot(
        &mut self,
        full: bool,
        format: &str,
    ) -> Result<Vec<u8>, nyx_render::RenderError> {
        use nyx_render::BrowserRuntime as _;
        self.screenshot_typed(full, format).await
    }
    async fn evaluate(
        &mut self,
        script: &str,
        timeout: std::time::Duration,
    ) -> Result<serde_json::Value, nyx_render::RenderError> {
        <nyx_render::ChromiumCdpRuntime as nyx_render::BrowserRuntime>::evaluate(
            self, script, timeout,
        )
        .await
    }
    async fn close_driver(&mut self) -> Result<(), nyx_render::RenderError> {
        self.close().await
    }
    async fn export_storage_state(
        &mut self,
    ) -> Result<nyx_iface::StorageState, nyx_render::RenderError> {
        // UFCS: SessionDriver and BrowserRuntime both carry this name.
        <nyx_render::ChromiumCdpRuntime as nyx_render::BrowserRuntime>::export_storage_state(self)
            .await
    }
    async fn import_cookies(
        &mut self,
        cookies: &[nyx_iface::CookieRecord],
    ) -> Result<(), nyx_render::RenderError> {
        <nyx_render::ChromiumCdpRuntime as nyx_render::BrowserRuntime>::import_cookies(
            self, cookies,
        )
        .await
    }
    async fn import_local_storage(
        &mut self,
        origin: &str,
        entries: &[nyx_iface::LocalStorageEntry],
    ) -> Result<(), nyx_render::RenderError> {
        <nyx_render::ChromiumCdpRuntime as nyx_render::BrowserRuntime>::import_local_storage(
            self, origin, entries,
        )
        .await
    }
}

/// Exact-host loopback render grant helper for host personalities
/// (serve/CLI) that configure fixture grants without depending on
/// nyx-render directly (dependency-direction rule).
pub fn loopback_grant(scheme: &str, host: &str, principal_label: &str) -> nyx_render::RenderGrant {
    nyx_render::RenderGrant {
        scheme: scheme.to_string(),
        host: host.to_string(),
        port: None,
        reason: format!("session loopback grant principal {principal_label}"),
    }
}

/// Builds a fresh driver for a new session (launch or CDP attach).
#[async_trait]
pub trait SessionDriverFactory: Send + Sync {
    /// Launch a managed driver for `principal` (grants derived inside).
    async fn launch(
        &self,
        principal: &Principal,
        engine: &str,
    ) -> Result<Box<dyn SessionDriver>, SessionError>;
    /// Attach to an external CDP endpoint (FR-21; already allow-list
    /// and grant checked by the service before this call).
    async fn attach(
        &self,
        endpoint: &str,
        principal: &Principal,
    ) -> Result<Box<dyn SessionDriver>, SessionError>;
}

/// Default factory: Chromium/CDP launches through the filtering proxy,
/// mirroring the CLI render launch (discovery + audit sink selection
/// live in the host personality; the factory only carries the policy
/// inputs). `executable = None` uses chromiumoxide detection; hosts
/// that need discovery (CLI) pass the discovered path.
pub struct ChromiumDriverFactory {
    /// Browser executable path (None = chromiumoxide detection).
    pub executable: Option<std::path::PathBuf>,
    /// Disable Chromium sandbox (container deployments only; audited).
    pub no_sandbox: bool,
    /// Loopback/private render grants handed to every launch
    /// (host-configured: production builds add exact-host grants from
    /// the principal's `net:private` scope at create-time below).
    pub private_grants: Vec<nyx_render::RenderGrant>,
}

impl ChromiumDriverFactory {
    /// Factory with proxy defaults and no extra grants.
    pub fn new(executable: Option<std::path::PathBuf>, no_sandbox: bool) -> Self {
        ChromiumDriverFactory {
            executable,
            no_sandbox,
            private_grants: Vec::new(),
        }
    }

    fn render_grants(&self, principal: &Principal) -> Vec<nyx_render::RenderGrant> {
        let mut grants = self.private_grants.clone();
        if require_scope(principal, scopes::NET_PRIVATE).is_ok() {
            // Exact-host grants are added per-navigation by the
            // adapter gate from the first navigation target host via
            // the policy grants below; the session service records
            // the grant basis in audit. Host-configured grants (the
            // loopback fixture pattern) ride `private_grants`.
            let _ = &mut grants;
        }
        grants
    }

    fn policy(&self, principal: &Principal) -> nyx_render::RenderPolicy {
        let robots_override = if require_scope(principal, scopes::ROBOTS_OVERRIDE).is_ok() {
            Some(nyx_fetch::RobotsOverride {
                reason: format!("session principal {}", principal.id),
                attestation: "session create with robots:override scope".to_string(),
            })
        } else {
            None
        };
        nyx_render::RenderPolicy {
            grants: self.render_grants(principal),
            robots_override,
            ..nyx_render::RenderPolicy::default()
        }
    }
}

#[async_trait]
impl SessionDriverFactory for ChromiumDriverFactory {
    async fn launch(
        &self,
        principal: &Principal,
        _engine: &str,
    ) -> Result<Box<dyn SessionDriver>, SessionError> {
        let cfg = nyx_render::LaunchConfig {
            executable: self.executable.clone(),
            no_sandbox: self.no_sandbox,
            policy: self.policy(principal),
            ..nyx_render::LaunchConfig::default()
        };
        let runtime =
            nyx_render::ChromiumCdpRuntime::launch_config(cfg, nyx_render::discarding_audit())
                .await?;
        Ok(Box::new(runtime))
    }

    async fn attach(
        &self,
        endpoint: &str,
        principal: &Principal,
    ) -> Result<Box<dyn SessionDriver>, SessionError> {
        let runtime = nyx_render::ChromiumCdpRuntime::attach_cdp_endpoint(
            endpoint,
            self.policy(principal),
            nyx_render::discarding_audit(),
        )
        .await?;
        Ok(Box::new(runtime))
    }
}

// ---------------------------------------------------------------------------
// service
// ---------------------------------------------------------------------------

struct LiveSession {
    driver: Box<dyn SessionDriver>,
    #[allow(dead_code)]
    principal_id: String,
    navigation_epoch: u64,
    #[allow(dead_code)]
    started: Instant,
    last_dump: Option<nyx_iface::ElementDump>,
}

/// Session service configuration (host personalities build this).
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Per-principal concurrent-session cap (owner uncapped).
    pub max_concurrent_sessions: usize,
    /// Operator allow-list for `cdp_endpoint` attaches (exact match).
    pub cdp_allowlist: Vec<String>,
    /// Default idle TTL seconds.
    pub default_idle_ttl_s: i64,
    /// Default hard TTL seconds.
    pub default_hard_ttl_s: i64,
}

impl Default for SessionConfig {
    fn default() -> Self {
        SessionConfig {
            max_concurrent_sessions: DEFAULT_MAX_CONCURRENT_SESSIONS,
            cdp_allowlist: Vec::new(),
            default_idle_ttl_s: DEFAULT_IDLE_TTL_S,
            default_hard_ttl_s: DEFAULT_HARD_TTL_S,
        }
    }
}

/// One journal step crash-replay deliberately did not re-execute
/// (redacted values, evaluate bodies, credential injections).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayGap {
    /// ActionLog seq the gap refers to.
    pub seq: i64,
    /// Action kind.
    pub kind: String,
    /// Why it was not replayed.
    pub reason: String,
}

/// Outcome of [`SessionService::recover_session`].
#[derive(Debug, Clone)]
pub struct ReplayReport {
    /// Recovered session id.
    pub session_id: String,
    /// Action kinds replayed from the journal, in order.
    pub replayed_kinds: Vec<String>,
    /// Steps recorded as gaps (never auto-replayed).
    pub gaps: Vec<ReplayGap>,
    /// Per-action results of the replayed batch.
    pub results: Vec<ActionResult>,
}

/// The session platform service (Gate B enforcement point).
pub struct SessionService<S: nyx_store::AuthStore + ?Sized> {
    store: Arc<S>,
    /// Retained for surface symmetry (audit sink wraps the same
    /// service); reads go through the store + audit sink.
    #[allow(dead_code)]
    auth: Arc<PrincipalService<S>>,
    audit: Arc<dyn AuditSink>,
    factory: Arc<dyn SessionDriverFactory>,
    config: SessionConfig,
    live: Arc<tokio::sync::Mutex<HashMap<String, LiveSession>>>,
    /// Denied consequential-class attempts (Batch-2 classes + audit
    /// fail-closed refusals): counted, never silent (Gate B).
    denied_counter: AtomicU64,
    /// Narrow vault lease surface (Batch 2): one-time origin-bound
    /// credential leases only — no passphrase/KDF types cross this
    /// edge. `None` = credential actions deny `configuration_required`.
    credential_provider: Option<Arc<dyn nyx_vault::CredentialProvider>>,
    /// Profile mount/state surface (Batch 2). `None` = profile mounts
    /// deny fail-closed (Batch 1 posture).
    profile_provider: Option<Arc<dyn nyx_vault::ProfileProvider>>,
}

/// Type-erased session service handle carried by surfaces (nyx-mcp /
/// nyx-server hold `Option<Arc<dyn ErasedSessionService>>` so hosts
/// without a browser stay honest 503s, never fake successes).
#[async_trait]
pub trait ErasedSessionService: Send + Sync {
    /// Create a session for `principal`.
    async fn create(
        &self,
        principal: &Principal,
        req: &nyx_iface::CreateSessionRequest,
    ) -> Result<nyx_iface::SessionInfo, SessionError>;
    /// Execute an action batch.
    async fn act(
        &self,
        principal: &Principal,
        req: &nyx_iface::SessionActRequest,
    ) -> Result<Vec<nyx_iface::ActionResult>, SessionError>;
    /// Close a session.
    async fn close(
        &self,
        principal: &Principal,
        session_id: &str,
        req: &nyx_iface::CloseSessionRequest,
    ) -> Result<nyx_iface::SessionSummary, SessionError>;
}

impl<S> SessionService<S>
where
    S: SessionStore + nyx_store::AuthStore + Send + Sync + 'static,
{
    /// Build over store + principal service + audit sink + factory.
    pub fn new(
        store: Arc<S>,
        auth: Arc<PrincipalService<S>>,
        audit: Arc<dyn AuditSink>,
        factory: Arc<dyn SessionDriverFactory>,
        config: SessionConfig,
    ) -> Self {
        SessionService {
            store,
            auth,
            audit,
            factory,
            config,
            live: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            denied_counter: AtomicU64::new(0),
            credential_provider: None,
            profile_provider: None,
        }
    }

    /// Attach the Batch 2 vault surfaces (credential leases +
    /// profiles). Hosts build one unlocked `nyx_vault::VaultService`
    /// (owner unlock at startup) and pass it as both providers;
    /// hosts without it keep honest fail-closed denials.
    pub fn with_vault_providers(
        mut self,
        credentials: Arc<dyn nyx_vault::CredentialProvider>,
        profiles: Arc<dyn nyx_vault::ProfileProvider>,
    ) -> Self {
        self.credential_provider = Some(credentials);
        self.profile_provider = Some(profiles);
        self
    }

    /// Count of fail-closed denials in this process (metrics surface).
    pub fn denied_count(&self) -> u64 {
        self.denied_counter.load(Ordering::Relaxed)
    }

    /// Number of live in-process sessions (diagnostics/tests).
    pub async fn live_count(&self) -> usize {
        self.live.lock().await.len()
    }

    fn info_of(rec: &nyx_store::SessionRecord) -> SessionInfo {
        SessionInfo {
            id: rec.id.clone(),
            browser_kind: format!("{}-cdp", rec.engine),
            created_at: rfc3339(rec.created_at),
            state: Some(SessionState::from_stored(&rec.state)),
            principal_id: Some(rec.principal_id.clone()),
            profile_id: rec.profile_id.clone(),
            engine: Some(rec.engine.clone()),
            expires_at: Some(rfc3339(rec.last_active_at + rec.idle_ttl_s.max(0))),
            source_trust: nyx_iface::SOURCE_TRUST.to_string(),
        }
    }

    /// Resolve the caller's live principal row (per-action re-read:
    /// revocation mid-session is effective immediately, Gate B).
    async fn live_principal(&self, actor: &Principal) -> Result<Principal, SessionError> {
        let rec = self
            .auth_store()
            .get_principal(&actor.id)
            .await
            .map_err(SessionError::from)?;
        match rec {
            Some(r) if !r.revoked => Ok(nyx_auth::principal_from_record(&r)),
            _ => Err(SessionError::Auth(AuthError::Revoked)),
        }
    }

    fn auth_store(&self) -> &Arc<S> {
        &self.store
    }

    /// Per-session grant check: the session grant row must exist, be
    /// unrevoked/unexpired, AND the (re-read) principal must still
    /// hold the scope (or be owner). Returns the grant basis string
    /// for audit detail.
    async fn grant_allows(
        &self,
        session_id: &str,
        principal: &Principal,
        scope: &str,
        now: i64,
    ) -> Result<Option<String>, SessionError> {
        if principal.kind == nyx_iface::PrincipalKind::Owner {
            return Ok(Some("owner".to_string()));
        }
        if require_scope(principal, scope).is_err() {
            return Ok(None);
        }
        let grants = self
            .store
            .list_session_grants(session_id, now)
            .await
            .map_err(SessionError::from)?;
        for g in &grants {
            if g.scope == scope && g.principal_id == principal.id {
                return Ok(Some(format!("session_grant:{scope}")));
            }
        }
        Ok(None)
    }

    /// Append an audit row (consequential-aware): `fail_closed = true`
    /// turns an append failure into `AuditUnavailable` (caller refuses).
    #[allow(clippy::too_many_arguments)]
    async fn audit_row(
        &self,
        principal_id: &str,
        action: &str,
        target: &str,
        decision: &str,
        detail: serde_json::Value,
        now: i64,
        fail_closed: bool,
    ) -> Result<(), SessionError> {
        let detail_json = detail.to_string();
        match self
            .audit
            .append(principal_id, action, target, decision, &detail_json, now)
            .await
        {
            Ok(_) => Ok(()),
            Err(e) => {
                if fail_closed {
                    self.denied_counter.fetch_add(1, Ordering::Relaxed);
                    Err(SessionError::AuditUnavailable(e.to_string()))
                } else {
                    // Ordinary classes: failure is counted + logged
                    // inside PrincipalService::audit (R4 visibility).
                    Ok(())
                }
            }
        }
    }

    /// Profile-mount denial at create: counted + fail-closed audited.
    /// If the deny-row append itself fails, `AuditUnavailable`
    /// supersedes (the mount is denied either way — E2 semantics).
    async fn deny_profile_mount(
        &self,
        principal_id: &str,
        profile_ref: &str,
        reason: &str,
        now: i64,
        err: SessionError,
    ) -> SessionError {
        self.denied_counter.fetch_add(1, Ordering::Relaxed);
        match self
            .audit_row(
                principal_id,
                "session.profile.mount",
                profile_ref,
                "deny",
                serde_json::json!({ "profile": profile_ref, "reason": reason }),
                now,
                true,
            )
            .await
        {
            Ok(()) => err,
            Err(e) => e,
        }
    }

    /// Restore authorisation for profile state (C2, Batch 3 entry
    /// condition): the attenuated session `profile:mount` grant
    /// must be live (unrevoked/unexpired, principal still holding
    /// the scope, constraint naming this profile) AND the profile
    /// ACL must still allow the principal — the same checks as the
    /// mount path and the per-action re-check in `execute_one`.
    /// Denial is counted + fail-closed audited
    /// (`session.profile.mount` deny) and the caller must not load
    /// or import any profile state.
    async fn verify_profile_restore(
        &self,
        principal: &Principal,
        session_id: &str,
        profile_id: &str,
        now: i64,
    ) -> Result<(), SessionError> {
        let Some(provider) = self.profile_provider.clone() else {
            return Err(SessionError::ScopeMissing(
                scopes::PROFILE_MOUNT.to_string(),
            ));
        };
        let mut granted = self
            .grant_allows(session_id, principal, scopes::PROFILE_MOUNT, now)
            .await?
            .is_some();
        if granted && principal.kind != nyx_iface::PrincipalKind::Owner {
            // The attenuated grant's constraint binds it to one
            // profile; a grant attenuated for another profile does
            // not authorise this restore.
            let grants = self
                .store
                .list_session_grants(session_id, now)
                .await
                .map_err(SessionError::from)?;
            for g in &grants {
                if g.scope == scopes::PROFILE_MOUNT && g.principal_id == principal.id {
                    let constraint: serde_json::Value =
                        serde_json::from_str(&g.constraint_json).unwrap_or(serde_json::Value::Null);
                    if let Some(pid) = constraint.get("profile_id").and_then(|v| v.as_str()) {
                        if pid != profile_id {
                            granted = false;
                        }
                    }
                }
            }
        }
        if !granted {
            return Err(self
                .deny_profile_mount(
                    &principal.id,
                    profile_id,
                    "restore_grant_missing_or_revoked",
                    now,
                    SessionError::ScopeMissing(scopes::PROFILE_MOUNT.to_string()),
                )
                .await);
        }
        let acl_ok = provider
            .profile_allows_mount(profile_id, principal)
            .await
            .map_err(SessionError::from)?;
        if !acl_ok {
            return Err(self
                .deny_profile_mount(
                    &principal.id,
                    profile_id,
                    "restore_acl_denied",
                    now,
                    SessionError::ScopeMissing(scopes::PROFILE_MOUNT.to_string()),
                )
                .await);
        }
        Ok(())
    }

    /// Import a sealed profile snapshot into a fresh driver (Batch 2
    /// mount + crash recovery): cookies via CDP, then per-origin
    /// localStorage behind a gated navigation to each origin. The
    /// import navigations are mount overhead and are not charged to
    /// `budget.pages` (documented v0 semantics).
    ///
    /// C2: authorisation is re-verified *inside* this helper —
    /// before any sealed state is loaded, let alone imported — so
    /// both restore paths (session create/mount and crash
    /// recovery) pass through the identical live grant + ACL
    /// checks and neither can be reached by a future caller that
    /// forgets them. Recovery additionally re-reads the live
    /// principal row before calling here.
    async fn import_profile_into(
        &self,
        driver: &mut Box<dyn SessionDriver>,
        meta: &nyx_vault::ProfileMeta,
        principal: &Principal,
        session_id: &str,
        now: i64,
    ) -> Result<(), SessionError> {
        self.verify_profile_restore(principal, session_id, &meta.id, now)
            .await?;
        let Some(provider) = self.profile_provider.clone() else {
            return Err(SessionError::ScopeMissing(
                scopes::PROFILE_MOUNT.to_string(),
            ));
        };
        let Some(bytes) = provider.load_profile_state(&meta.id).await? else {
            return Ok(());
        };
        let state: nyx_iface::StorageState = serde_json::from_slice(&bytes).map_err(|_| {
            SessionError::InvalidRequest(
                "sealed profile state is not a valid storage-state snapshot".to_string(),
            )
        })?;
        if !state.cookies.is_empty() {
            driver.import_cookies(&state.cookies).await?;
        }
        // Group localStorage by origin, first-seen order preserved.
        let mut origins: Vec<String> = Vec::new();
        for entry in &state.local_storage {
            if !origins.contains(&entry.origin) {
                origins.push(entry.origin.clone());
            }
        }
        for origin in &origins {
            let entries: Vec<nyx_iface::LocalStorageEntry> = state
                .local_storage
                .iter()
                .filter(|e| &e.origin == origin)
                .cloned()
                .collect();
            driver.navigate(&format!("{origin}/")).await?;
            driver.import_local_storage(origin, &entries).await?;
        }
        Ok(())
    }

    /// Export + seal the live session's storage state into its
    /// profile (close-save and checkpoint). Fail-closed audit
    /// (`session.profile.save`) precedes the export; a locked vault
    /// or adapter failure aborts the save typed and the caller keeps
    /// the session.
    async fn save_profile_state(
        &self,
        actor: &Principal,
        session_id: &str,
        profile_id: &str,
        basis: &str,
        now: i64,
    ) -> Result<i64, SessionError> {
        let Some(provider) = self.profile_provider.clone() else {
            return Err(SessionError::ConfigurationRequired(
                "profile provider is not configured on this host".to_string(),
            ));
        };
        self.audit_row(
            &actor.id,
            "session.profile.save",
            session_id,
            "allow",
            serde_json::json!({
                "session_id": session_id,
                "profile_id": profile_id,
                "basis": basis,
            }),
            now,
            true,
        )
        .await?;
        let state = {
            let mut live = self.live.lock().await;
            let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
            entry.driver.export_storage_state().await?
        };
        let bytes = serde_json::to_vec(&state).map_err(|e| {
            SessionError::InvalidRequest(format!("storage-state encode failed: {e}"))
        })?;
        Ok(provider.save_profile_state(profile_id, &bytes, now).await?)
    }

    /// Create a session: caps, TTL ceilings, grant attenuation, driver
    /// launch/attach, audit. Consequential classes (cdp attach) fail
    /// closed on audit-append failure *before* the driver is built.
    pub async fn create_session(
        &self,
        principal: &Principal,
        req: &CreateSessionRequest,
    ) -> Result<SessionInfo, SessionError> {
        require_scope(principal, scopes::SESSION).map_err(SessionError::from)?;
        let now = now_unix();

        // Engine disposition: unknown engines refuse honestly (503).
        let engine = req.engine.as_deref().unwrap_or("chromium");
        if !SUPPORTED_ENGINES.contains(&engine) {
            return Err(SessionError::ConfigurationRequired(format!(
                "unknown session engine '{engine}' (supported: {})",
                SUPPORTED_ENGINES.join(", ")
            )));
        }
        // Profile mounts resolve below (Batch 2 consequential class:
        // scope + ACL + fail-closed audit before any driver builds).

        // TTL ceilings: owner uncapped; others clamped to defaults.
        let is_owner = principal.kind == nyx_iface::PrincipalKind::Owner;
        let idle_ttl = req
            .idle_ttl_s
            .map(|v| v as i64)
            .unwrap_or(self.config.default_idle_ttl_s)
            .clamp(
                1,
                if is_owner {
                    i64::MAX / 4
                } else {
                    self.config.default_idle_ttl_s.max(1)
                },
            );
        let hard_ttl = req
            .hard_ttl_s
            .map(|v| v as i64)
            .unwrap_or(self.config.default_hard_ttl_s)
            .clamp(
                idle_ttl.max(1),
                if is_owner {
                    i64::MAX / 4
                } else {
                    self.config.default_hard_ttl_s.max(1)
                },
            );

        // Per-session budget caps.
        let budget: SessionBudget = req.budget.unwrap_or(SessionBudget {
            pages: req.budget_pages,
            minutes: None,
        });

        // Concurrent-session cap (owner uncapped).
        if !is_owner {
            let live_rows = self
                .store
                .list_live_sessions(&principal.id)
                .await
                .map_err(SessionError::from)?;
            if live_rows.len() >= self.config.max_concurrent_sessions {
                self.denied_counter.fetch_add(1, Ordering::Relaxed);
                return Err(SessionError::CapExceeded(format!(
                    "concurrent session cap reached ({})",
                    self.config.max_concurrent_sessions
                )));
            }
        }

        let session_id = format!("ses_{}", random_hex(10));
        let is_attach = req.cdp_endpoint.is_some();

        // --- profile mount consequential class (Batch 2, Gate B) ---
        // Grant-gated (`profile:mount`), ACL-checked, fail-closed
        // audit *before* the driver is built. Credentialed profiles
        // NEVER mount over external CDP endpoints (hard deny).
        // Denial reasons stay inside the audit detail (the caller's
        // own trail); the returned error is the same ScopeMissing for
        // unknown/ACL/scope failures — no existence oracle.
        let mut profile_meta: Option<nyx_vault::ProfileMeta> = None;
        if let Some(profile_ref) = &req.profile {
            let Some(provider) = self.profile_provider.clone() else {
                self.denied_counter.fetch_add(1, Ordering::Relaxed);
                return Err(SessionError::ScopeMissing(
                    scopes::PROFILE_MOUNT.to_string(),
                ));
            };
            if require_scope(principal, scopes::PROFILE_MOUNT).is_err() {
                let err = self
                    .deny_profile_mount(
                        &principal.id,
                        profile_ref,
                        "missing_scope",
                        now,
                        SessionError::ScopeMissing(scopes::PROFILE_MOUNT.to_string()),
                    )
                    .await;
                return Err(err);
            }
            let meta = match provider.profile_meta(profile_ref).await {
                Ok(Some(m)) => m,
                Ok(None) => {
                    let err = self
                        .deny_profile_mount(
                            &principal.id,
                            profile_ref,
                            "profile_not_found",
                            now,
                            SessionError::ScopeMissing(scopes::PROFILE_MOUNT.to_string()),
                        )
                        .await;
                    return Err(err);
                }
                Err(e) => {
                    let err = self
                        .deny_profile_mount(
                            &principal.id,
                            profile_ref,
                            "profile_lookup_failed",
                            now,
                            SessionError::Vault(e),
                        )
                        .await;
                    return Err(err);
                }
            };
            match provider.profile_allows_mount(&meta.id, principal).await {
                Ok(true) => {}
                Ok(false) => {
                    let err = self
                        .deny_profile_mount(
                            &principal.id,
                            profile_ref,
                            "acl_denied",
                            now,
                            SessionError::ScopeMissing(scopes::PROFILE_MOUNT.to_string()),
                        )
                        .await;
                    return Err(err);
                }
                Err(e) => {
                    let err = self
                        .deny_profile_mount(
                            &principal.id,
                            profile_ref,
                            "acl_lookup_failed",
                            now,
                            SessionError::Vault(e),
                        )
                        .await;
                    return Err(err);
                }
            }
            if req.cdp_endpoint.is_some() && meta.credentialed {
                let err = self
                    .deny_profile_mount(
                        &principal.id,
                        profile_ref,
                        "credentialed_profile_cdp_denied",
                        now,
                        SessionError::ScopeMissing(scopes::SESSION_CDP.to_string()),
                    )
                    .await;
                return Err(err);
            }
            // Fail-closed allow audit BEFORE the driver is built.
            self.audit_row(
                &principal.id,
                "session.profile.mount",
                &session_id,
                "allow",
                serde_json::json!({
                    "session_id": session_id,
                    "profile_id": meta.id,
                    "credentialed": meta.credentialed,
                    "grant": format!("scope:{}", scopes::PROFILE_MOUNT),
                }),
                now,
                true,
            )
            .await?;
            profile_meta = Some(meta);
        }

        // --- cdp attach consequential class (FR-21, Gate B) ---
        if let Some(endpoint) = &req.cdp_endpoint {
            // scope first (owner passes implicitly by design)
            require_scope(principal, scopes::SESSION_CDP).map_err(SessionError::from)?;
            // allow-list exact match (operator config)
            if !self.config.cdp_allowlist.iter().any(|a| a == endpoint) {
                self.denied_counter.fetch_add(1, Ordering::Relaxed);
                return Err(SessionError::ScopeMissing(scopes::SESSION_CDP.to_string()));
            }
            let parsed = url::Url::parse(endpoint).map_err(|_| {
                SessionError::InvalidRequest(format!("unparseable cdp_endpoint: {endpoint}"))
            })?;
            let host = parsed.host_str().unwrap_or_default();
            let is_loopback = host.eq_ignore_ascii_case("localhost")
                || host
                    .parse::<std::net::IpAddr>()
                    .map(|ip| ip.is_loopback())
                    .unwrap_or(false);
            if is_loopback {
                if principal.kind != nyx_iface::PrincipalKind::Owner {
                    self.denied_counter.fetch_add(1, Ordering::Relaxed);
                    return Err(SessionError::ScopeMissing(scopes::SESSION_CDP.to_string()));
                }
            } else if parsed.scheme() != "wss" {
                return Err(SessionError::InvalidRequest(
                    "cdp_endpoint off-loopback requires authenticated wss://".to_string(),
                ));
            }
            // fail-closed audit BEFORE building the driver
            self.audit_row(
                &principal.id,
                "session.attach_cdp",
                &session_id,
                "allow",
                serde_json::json!({
                    "session_id": session_id,
                    "endpoint_host": host,
                    "loopback": is_loopback,
                    "grant": format!("scope:{}", scopes::SESSION_CDP),
                }),
                now,
                true,
            )
            .await?;
        }

        // Persist the session row + attenuated grants, then build driver.
        let rec = nyx_store::SessionRecord {
            id: session_id.clone(),
            principal_id: principal.id.clone(),
            state: "active".to_string(),
            engine: engine.to_string(),
            profile_id: profile_meta.as_ref().map(|m| m.id.clone()),
            budget: nyx_store::SessionBudgetRecord {
                pages: budget.pages,
                minutes: budget.minutes,
            },
            idle_ttl_s: idle_ttl,
            hard_ttl_s: hard_ttl,
            created_at: now,
            last_active_at: now,
            closed_at: None,
            pages_used: 0,
            actions_run: 0,
            current_url: None,
        };
        self.store
            .create_session(&rec)
            .await
            .map_err(SessionError::from)?;

        // Attenuation: session grants = requested ∩ held scopes.
        let wanted = [
            scopes::SESSION_EVALUATE,
            scopes::SESSION_CDP,
            scopes::NET_PRIVATE,
            scopes::ROBOTS_OVERRIDE,
            scopes::CREDENTIAL_USE,
            scopes::PROFILE_MOUNT,
        ];
        for scope in wanted {
            if require_scope(principal, scope).is_ok() {
                let constraint_json = if scope == scopes::PROFILE_MOUNT {
                    match &profile_meta {
                        Some(m) => serde_json::json!({ "profile_id": m.id }).to_string(),
                        None => "{}".to_string(),
                    }
                } else {
                    "{}".to_string()
                };
                let grant = nyx_store::SessionGrantRecord {
                    session_id: session_id.clone(),
                    principal_id: principal.id.clone(),
                    scope: scope.to_string(),
                    constraint_json,
                    issued_at: now,
                    expires_at: 0,
                    revoked_at: None,
                };
                if let Err(e) = self.store.issue_session_grant(&grant).await {
                    return Err(SessionError::from(e));
                }
                // grant issuance is consequential (fail-closed audit)
                self.audit_row(
                    &principal.id,
                    "session.grant.issue",
                    &session_id,
                    "allow",
                    serde_json::json!({
                        "session_id": session_id,
                        "scope": scope,
                        "basis": "attenuation: requested ∩ held",
                    }),
                    now,
                    true,
                )
                .await?;
            }
        }

        let mut driver = if let Some(endpoint) = &req.cdp_endpoint {
            self.factory.attach(endpoint, principal).await?
        } else {
            self.factory.launch(principal, engine).await?
        };
        // Profile import (Batch 2): sealed snapshot → fresh driver.
        // Failure closes the driver and fails the session row — a
        // half-mounted profile is never left actionable.
        if let Some(meta) = &profile_meta {
            if let Err(e) = self
                .import_profile_into(&mut driver, meta, principal, &session_id, now)
                .await
            {
                let _ = driver.close_driver().await;
                let _ = self
                    .store
                    .set_session_state(&session_id, "failed", now)
                    .await;
                let _ = self
                    .store
                    .revoke_session_grant(&session_id, None, now)
                    .await;
                return Err(e);
            }
        }
        self.live.lock().await.insert(
            session_id.clone(),
            LiveSession {
                driver,
                principal_id: principal.id.clone(),
                navigation_epoch: 0,
                started: Instant::now(),
                last_dump: None,
            },
        );

        self.audit_row(
            &principal.id,
            "session.create",
            &session_id,
            "allow",
            serde_json::json!({
                "session_id": session_id,
                "engine": engine,
                "attached": is_attach,
                "profile_id": profile_meta.as_ref().map(|m| m.id.clone()),
                "pages_cap": budget.pages,
                "minutes_cap": budget.minutes,
                "idle_ttl_s": idle_ttl,
                "hard_ttl_s": hard_ttl,
            }),
            now,
            false,
        )
        .await?;
        Ok(Self::info_of(&rec))
    }

    /// Load a session row scoped to `principal` (None → not-found).
    async fn load_owned(
        &self,
        principal: &Principal,
        session_id: &str,
    ) -> Result<nyx_store::SessionRecord, SessionError> {
        self.store
            .get_session_scoped(session_id, Some(&principal.id))
            .await
            .map_err(SessionError::from)?
            .ok_or(SessionError::NotFound)
    }

    /// Execute an ordered action batch with full Gate B enforcement.
    /// Every action — allowed or denied — lands in the ActionLog and
    /// the audit log. Consequential classes fail closed on audit
    /// failure *before* execution.
    pub async fn act(
        &self,
        principal: &Principal,
        req: &SessionActRequest,
    ) -> Result<Vec<ActionResult>, SessionError> {
        let session_id = req
            .session_id
            .clone()
            .ok_or_else(|| SessionError::InvalidRequest("session_id is required".into()))?;
        require_scope(principal, scopes::SESSION).map_err(SessionError::from)?;
        if req.actions.is_empty() {
            return Err(SessionError::InvalidRequest(
                "actions must not be empty".into(),
            ));
        }
        let rec = self.load_owned(principal, &session_id).await?;
        let now = now_unix();
        // terminal states
        match SessionState::from_stored(&rec.state) {
            SessionState::Closed | SessionState::Failed | SessionState::Closing => {
                return Err(SessionError::Closed);
            }
            _ => {}
        }
        // hard TTL → expire (close + audit), never act past it
        if now >= rec.created_at + rec.hard_ttl_s {
            self.expire_session(&rec, "hard_ttl").await;
            return Err(SessionError::Expired("hard TTL exceeded".into()));
        }
        // session minute cap
        if let Some(minutes_cap) = rec.budget.minutes {
            let elapsed_min = ((now - rec.created_at).max(0) / 60) as u64;
            if elapsed_min >= u64::from(minutes_cap) {
                self.expire_session(&rec, "minute_cap").await;
                return Err(SessionError::Expired(
                    "per-session minute cap exceeded".into(),
                ));
            }
        }
        // live driver must exist in this process (no cross-process attach)
        {
            let live = self.live.lock().await;
            if !live.contains_key(&session_id) {
                return Err(SessionError::NotFound);
            }
        }
        // idle TTL → paused → auto-resume on this touch (audited)
        if SessionState::from_stored(&rec.state) == SessionState::Paused
            || now >= rec.last_active_at + rec.idle_ttl_s
        {
            let _ = self
                .store
                .set_session_state(&session_id, "active", now)
                .await;
            self.audit_row(
                &principal.id,
                "session.resume",
                &session_id,
                "allow",
                serde_json::json!({"session_id": session_id, "basis": "idle_ttl_touch"}),
                now,
                false,
            )
            .await?;
        }

        let continue_on_failure = req.on_failure.as_deref() == Some("continue");
        let mut results = Vec::with_capacity(req.actions.len());
        let mut pages_delta: i64 = 0;
        for action in &req.actions {
            // E1: the page budget is checked against the stored count
            // plus what this batch has already consumed, so a batch
            // cannot overshoot the cap between store touches.
            let pages_used_before = rec.pages_used + pages_delta;
            let result = self
                .execute_one(principal, &session_id, &rec, action, now, pages_used_before)
                .await;
            match result {
                Ok(r) => {
                    if action.is_page_consuming() && r.status == "ok" {
                        pages_delta += 1;
                    }
                    let failed = r.status != "ok";
                    results.push(r);
                    if failed && !continue_on_failure {
                        break;
                    }
                }
                Err(e) => {
                    // create-level refusals (audit fail-closed etc.)
                    return Err(e);
                }
            }
        }
        let last_url = results
            .iter()
            .rev()
            .find_map(|r| r.final_url.clone())
            .or_else(|| rec.current_url.clone());
        self.store
            .touch_session(
                &session_id,
                now,
                pages_delta,
                results.len() as i64,
                last_url.as_deref(),
            )
            .await
            .map_err(SessionError::from)?;
        Ok(results)
    }

    async fn expire_session(&self, rec: &nyx_store::SessionRecord, basis: &str) {
        let now = now_unix();
        let _ = self.store.set_session_state(&rec.id, "closed", now).await;
        let _ = self.store.revoke_session_grant(&rec.id, None, now).await;
        {
            let mut map = self.live.lock().await;
            if let Some(mut entry) = map.remove(&rec.id) {
                let _ = entry.driver.close_driver().await;
            }
        }
        self.audit_row(
            &rec.principal_id,
            "session.expire",
            &rec.id,
            "allow",
            serde_json::json!({"session_id": rec.id, "basis": basis}),
            now,
            false,
        )
        .await
        .ok();
    }

    /// Close a session (idempotent): driver close, grants revoked,
    /// state closed, audit. Unknown/other-principal ids read not-found.
    pub async fn close_session(
        &self,
        principal: &Principal,
        session_id: &str,
        req: &CloseSessionRequest,
    ) -> Result<SessionSummary, SessionError> {
        require_scope(principal, scopes::SESSION).map_err(SessionError::from)?;
        let rec = self
            .store
            .get_session_scoped(session_id, Some(&principal.id))
            .await
            .map_err(SessionError::from)?;
        let Some(rec) = rec else {
            return Err(SessionError::NotFound);
        };
        let now = now_unix();
        let was_closed = rec.state == "closed";
        // Profile save on close (Batch 2): export + seal BEFORE the
        // driver closes; failure aborts the close typed (session
        // stays live for retry/discard). Idempotent closes never
        // re-save (the driver is gone).
        let mut saved_profile = false;
        if !was_closed && req.save_profile {
            if let Some(profile_id) = rec.profile_id.clone() {
                self.save_profile_state(principal, session_id, &profile_id, "close", now)
                    .await?;
                saved_profile = true;
            }
        }
        if !was_closed {
            if let Some(mut live) = self.live.lock().await.remove(session_id) {
                let _ = live.driver.close_driver().await;
            }
            let _ = self.store.revoke_session_grant(session_id, None, now).await;
            let _ = self
                .store
                .set_session_state(session_id, "closed", now)
                .await;
            self.audit_row(
                &principal.id,
                "session.close",
                session_id,
                "allow",
                serde_json::json!({"session_id": session_id}),
                now,
                false,
            )
            .await?;
        }
        Ok(SessionSummary {
            id: session_id.to_string(),
            actions_run: rec.actions_run.max(0) as u32,
            save_profile: saved_profile,
        })
    }

    /// Revoke one session grant (owner/admin or the session owner),
    /// audited fail-closed (grant revoke is a consequential class).
    pub async fn revoke_grant(
        &self,
        actor: &Principal,
        session_id: &str,
        scope: &str,
        now: i64,
    ) -> Result<(), SessionError> {
        let rec = self.load_owned(actor, session_id).await?;
        let _ = rec;
        // audit first (fail-closed), then revoke
        self.audit_row(
            &actor.id,
            "session.grant.revoke",
            session_id,
            "allow",
            serde_json::json!({"session_id": session_id, "scope": scope}),
            now,
            true,
        )
        .await?;
        self.store
            .revoke_session_grant(session_id, Some(scope), now)
            .await
            .map_err(SessionError::from)?;
        Ok(())
    }

    /// Supervisor hook: mark a session `crashed` and drop its live
    /// driver (host personalities call this when the browser process
    /// dies). The durable row + ActionLog persist for
    /// [`Self::recover_session`].
    pub async fn crash_session(
        &self,
        actor: &Principal,
        session_id: &str,
    ) -> Result<(), SessionError> {
        let rec = self.load_owned(actor, session_id).await?;
        if matches!(SessionState::from_stored(&rec.state), SessionState::Closed) {
            return Err(SessionError::Closed);
        }
        let now = now_unix();
        if let Some(mut entry) = self.live.lock().await.remove(session_id) {
            let _ = entry.driver.close_driver().await;
        }
        let _ = self
            .store
            .set_session_state(session_id, "crashed", now)
            .await;
        self.audit_row(
            &actor.id,
            "session.crash",
            session_id,
            "allow",
            serde_json::json!({ "session_id": session_id }),
            now,
            false,
        )
        .await?;
        Ok(())
    }

    /// Crash recovery (architecture §3.4, Batch 2 v0 semantics):
    /// respawn the driver, re-import the mounted profile snapshot,
    /// then replay the journal's **declared-safe** actions in order
    /// through the normal `act` path (grants/budgets re-checked per
    /// action; old element refs are invalid — agents re-`list`).
    ///
    /// Never auto-replayed, recorded as gaps in the report:
    /// `fill`/`type` (values redacted in the journal), `evaluate`
    /// (side-effecting), and `fill_credential` (credential
    /// injections are never re-injected without a fresh lease
    /// flow). Replay is best-effort against a live site — no
    /// exactly-once claim for side effects.
    pub async fn recover_session(
        &self,
        actor: &Principal,
        session_id: &str,
    ) -> Result<ReplayReport, SessionError> {
        let rec = self.load_owned(actor, session_id).await?;
        if SessionState::from_stored(&rec.state) != SessionState::Crashed {
            return Err(SessionError::InvalidRequest(format!(
                "session in state '{}' cannot be recovered (expected 'crashed')",
                rec.state
            )));
        }
        {
            let live = self.live.lock().await;
            if live.contains_key(session_id) {
                return Err(SessionError::InvalidRequest(
                    "session driver is live; nothing to recover".to_string(),
                ));
            }
        }
        let now = now_unix();
        // C2: recovery re-validates the live principal FIRST — a
        // principal revoked while the session was down denies
        // recovery outright (audited deny), before any driver is
        // launched or any profile state is touched.
        let live_principal = match self.live_principal(actor).await {
            Ok(p) => p,
            Err(e) => {
                let _ = self
                    .audit_row(
                        &actor.id,
                        "session.recover",
                        session_id,
                        "deny",
                        serde_json::json!({
                            "session_id": session_id,
                            "reason": "live_principal_revoked_or_unknown",
                        }),
                        now,
                        true,
                    )
                    .await;
                return Err(e);
            }
        };
        // C2: when a profile is mounted, its ACL grant and the
        // attenuated session grant are re-checked BEFORE the
        // sealed state is loaded or imported (and again inside
        // `import_profile_into`). A grant revoked during downtime
        // therefore recovers nothing: no cookies, no localStorage.
        if let Some(profile_id) = &rec.profile_id {
            self.verify_profile_restore(&live_principal, session_id, profile_id, now)
                .await?;
        }
        let mut driver = self.factory.launch(&live_principal, &rec.engine).await?;
        if let Some(profile_id) = &rec.profile_id {
            let Some(provider) = self.profile_provider.clone() else {
                let _ = driver.close_driver().await;
                return Err(SessionError::ConfigurationRequired(
                    "profile provider is not configured on this host".to_string(),
                ));
            };
            let meta = match provider.profile_meta(profile_id).await {
                Ok(Some(m)) => m,
                Ok(None) => {
                    let _ = driver.close_driver().await;
                    return Err(SessionError::InvalidRequest(
                        "mounted profile no longer exists".to_string(),
                    ));
                }
                Err(e) => {
                    let _ = driver.close_driver().await;
                    return Err(SessionError::from(e));
                }
            };
            if let Err(e) = self
                .import_profile_into(&mut driver, &meta, &live_principal, session_id, now)
                .await
            {
                let _ = driver.close_driver().await;
                return Err(e);
            }
        }
        self.live.lock().await.insert(
            session_id.to_string(),
            LiveSession {
                driver,
                principal_id: rec.principal_id.clone(),
                navigation_epoch: 0,
                started: Instant::now(),
                last_dump: None,
            },
        );
        let _ = self
            .store
            .set_session_state(session_id, "active", now)
            .await;

        // Journal replay plan: safe kinds round-trip from the
        // redacted payload; everything value-bearing is a gap.
        let rows = self.store.list_action_log(session_id).await?;
        let mut actions: Vec<SessionAction> = Vec::new();
        let mut replayed_kinds: Vec<String> = Vec::new();
        let mut gaps: Vec<ReplayGap> = Vec::new();
        for row in &rows {
            let gap = |reason: &str, gaps: &mut Vec<ReplayGap>| {
                gaps.push(ReplayGap {
                    seq: row.seq,
                    kind: row.action.clone(),
                    reason: reason.to_string(),
                });
            };
            match row.action.as_str() {
                "navigate" | "click" | "select" | "hover" | "scroll" | "press_key"
                | "wait_for" | "extract" | "screenshot" | "assert" | "list" => {
                    match serde_json::from_str::<SessionAction>(&row.payload_json) {
                        Ok(a) => {
                            replayed_kinds.push(row.action.clone());
                            actions.push(a);
                        }
                        Err(_) => {
                            gap("payload did not deserialize as a session action", &mut gaps)
                        }
                    }
                }
                "checkpoint" => {}
                "fill" => gap(
                    "fill value is redacted in the journal; not auto-replayed",
                    &mut gaps,
                ),
                "type" => gap(
                    "typed text is redacted in the journal; not auto-replayed",
                    &mut gaps,
                ),
                "evaluate" => gap(
                    "evaluate is never auto-replayed (side-effecting)",
                    &mut gaps,
                ),
                "fill_credential" => gap(
                    "credential injection is never auto-replayed; fresh lease requires re-authorisation",
                    &mut gaps,
                ),
                _ => gap("unknown action kind recorded as gap", &mut gaps),
            }
        }
        // Recovery is consequential: fail-closed audit before replay.
        self.audit_row(
            &actor.id,
            "session.recover",
            session_id,
            "allow",
            serde_json::json!({
                "session_id": session_id,
                "replayed": replayed_kinds.len(),
                "gaps": gaps.len(),
            }),
            now,
            true,
        )
        .await?;
        let results = if actions.is_empty() {
            Vec::new()
        } else {
            self.act(
                actor,
                &SessionActRequest {
                    session_id: Some(session_id.to_string()),
                    actions,
                    on_failure: Some("continue".to_string()),
                },
            )
            .await?
        };
        Ok(ReplayReport {
            session_id: session_id.to_string(),
            replayed_kinds,
            gaps,
            results,
        })
    }

    /// Run a parsed script: create → act steps (in order) → close.
    /// One-shot embedded host semantics (CLI `session run`).
    pub async fn run_script(
        &self,
        principal: &Principal,
        script: &script::SessionScript,
    ) -> Result<(nyx_iface::SessionInfo, Vec<ActionResult>), SessionError> {
        let info = self.create_session(principal, &script.create).await?;
        let req = SessionActRequest {
            session_id: Some(info.id.clone()),
            actions: script.steps.clone(),
            on_failure: Some(script.on_failure.clone()),
        };
        let results = match self.act(principal, &req).await {
            Ok(r) => r,
            Err(e) => {
                let _ = self
                    .close_session(
                        principal,
                        &info.id,
                        &nyx_iface::CloseSessionRequest::default(),
                    )
                    .await;
                return Err(e);
            }
        };
        let _ = self
            .close_session(
                principal,
                &info.id,
                &nyx_iface::CloseSessionRequest {
                    save_profile: script.create.save_profile_on_close,
                },
            )
            .await;
        Ok((info, results))
    }

    /// Recording → script export value (Item 6 composes the YAML).
    pub async fn action_log(
        &self,
        principal: &Principal,
        session_id: &str,
    ) -> Result<Vec<nyx_store::ActionLogRecord>, SessionError> {
        let _rec = self.load_owned(principal, session_id).await?;
        self.store
            .list_action_log(session_id)
            .await
            .map_err(SessionError::from)
    }

    /// Redacted canonical payload for one action (ActionLog/Audit join).
    fn redacted_payload(action: &SessionAction) -> serde_json::Value {
        let mut v = serde_json::to_value(action).unwrap_or(serde_json::Value::Null);
        redact_value(&mut v, action);
        v
    }

    /// Execute one action with Gate B checks. Ok(result) for executed
    /// (success or typed failure); Err only for create-level refusals
    /// (audit fail-closed on consequential classes).
    async fn execute_one(
        &self,
        actor: &Principal,
        session_id: &str,
        rec: &nyx_store::SessionRecord,
        action: &SessionAction,
        now: i64,
        pages_used_before: i64,
    ) -> Result<ActionResult, SessionError> {
        let kind = action.kind();
        // E2 (Batch 2 entry condition): consequential-class actions
        // (evaluate / credential / profile) fail closed on their
        // *denial* audit rows too — see `deny`.
        let consequential = action.is_consequential_evaluate() || action.is_credential_class();
        let started = Instant::now();
        let payload = Self::redacted_payload(action);
        let args_hash = sha256_hex(&payload.to_string());
        let origin = rec
            .current_url
            .as_deref()
            .map(origin_of)
            .unwrap_or_default();

        // ---- per-action grant re-check (live principal + session grants) ----
        let live = match self.live_principal(actor).await {
            Ok(p) => p,
            Err(_) => {
                // revoked/unknown principal mid-session: deny immediately
                return self
                    .deny(
                        actor,
                        session_id,
                        kind,
                        &payload,
                        &args_hash,
                        "authz_scope_missing",
                        "principal revoked or unknown (per-action re-check)",
                        origin,
                        now,
                        rec,
                        started,
                        consequential,
                    )
                    .await;
            }
        };

        // E1 (Batch 2 entry condition): enforce `budget.pages` BEFORE
        // dispatch. A page-consuming action at/over the cap is denied
        // typed + audited and never reaches the driver; non-consuming
        // actions are unaffected. `pages_used_before` includes this
        // batch's already-consumed pages (see `act`).
        if action.is_page_consuming() {
            if let Some(pages_cap) = rec.budget.pages {
                if pages_used_before >= i64::from(pages_cap) {
                    self.denied_counter.fetch_add(1, Ordering::Relaxed);
                    return self
                        .deny(
                            actor,
                            session_id,
                            kind,
                            &payload,
                            &args_hash,
                            "budget_exceeded",
                            "per-session page budget exhausted (pages cap reached; page-consuming action denied before dispatch)",
                            origin,
                            now,
                            rec,
                            started,
                            consequential,
                        )
                        .await;
                }
            }
        }

        // Profile-bound sessions re-check `profile:mount` per action
        // (Batch 1 machinery: live principal + live session grant +
        // ACL re-read), so mid-session revocation is effective on the
        // very next action.
        if let Some(profile_id) = rec.profile_id.clone() {
            let granted = self
                .grant_allows(session_id, &live, scopes::PROFILE_MOUNT, now)
                .await?
                .is_some();
            let acl_ok = match &self.profile_provider {
                Some(provider) => provider
                    .profile_allows_mount(&profile_id, &live)
                    .await
                    .map_err(SessionError::from)?,
                None => false,
            };
            if !granted || !acl_ok {
                self.denied_counter.fetch_add(1, Ordering::Relaxed);
                return self
                    .deny(
                        actor,
                        session_id,
                        kind,
                        &payload,
                        &args_hash,
                        "authz_scope_missing",
                        "profile:mount grant required or revoked (per-action re-check)",
                        origin,
                        now,
                        rec,
                        started,
                        true,
                    )
                    .await;
            }
        }

        // consequential class: evaluate
        if action.is_consequential_evaluate() {
            return self
                .execute_evaluate(
                    actor, &live, session_id, rec, action, &payload, &args_hash, origin, now,
                    started,
                )
                .await;
        }
        // Credential class (Batch 2): grant + origin-bound one-time
        // lease + fail-closed audit; value materialises only into
        // the trusted-input fill (never a page-visible holding).
        if action.is_credential_class() {
            return self
                .execute_credential(
                    actor, &live, session_id, rec, action, &payload, &args_hash, origin, now,
                    started,
                )
                .await;
        }

        // ordinary classes: base session scope re-checked above; net/robots
        // re-evaluated per navigation inside the adapter gate + here for
        // the audit basis on navigate.
        let scopes_used: Vec<String> = vec![scopes::SESSION.to_string()];
        let basis = "scope:session".to_string();

        // Checkpoint on a profile-bound session seals a fresh profile
        // snapshot first (crash-replay boundary, architecture §3.4);
        // the checkpoint action itself then runs as a marker.
        if matches!(action, SessionAction::Checkpoint { .. }) {
            if let Some(profile_id) = rec.profile_id.clone() {
                self.save_profile_state(actor, session_id, &profile_id, "checkpoint", now)
                    .await?;
            }
        }

        // run it
        let outcome = self.run_action(actor, session_id, action).await;
        let mut result = match outcome {
            Ok(mut r) => {
                r.elapsed_ms = Some(started.elapsed().as_millis() as u64);
                r
            }
            Err(e) => {
                let mut r = ActionResult::failed(kind, e.detail());
                r.elapsed_ms = Some(started.elapsed().as_millis() as u64);
                // failure hints: attach a fresh dump for agent re-planning
                if matches!(
                    e,
                    SessionError::Render(nyx_render::RenderError::ElementNotFound(_))
                        | SessionError::Render(nyx_render::RenderError::StaleRef(_))
                ) {
                    if let Ok(dump) = self.dump_for(session_id).await {
                        r.dump = Some(dump);
                    }
                }
                r
            }
        };
        result.source_trust = nyx_iface::SOURCE_TRUST.to_string();

        // audit (ordinary: visible-not-closed) + ActionLog (best effort
        // counted via store error → action result still returned; the
        // audit row is the Gate B traveller test)
        let decision = if result.status == "ok" {
            "allow"
        } else {
            "deny"
        };
        self.audit_row(
            &actor.id,
            &format!("session.act.{kind}"),
            session_id,
            decision,
            serde_json::json!({
                "session_id": session_id,
                "action": kind,
                "origin": origin,
                "grant": basis,
                "args_hash": args_hash,
                "result": result.status,
                "source_trust": "untrusted_web_content",
            }),
            now,
            false,
        )
        .await?;
        self.append_log_best_effort(
            session_id,
            kind,
            &payload,
            &args_hash,
            &result,
            &scopes_used,
            &actor.id,
            now,
            rec,
        )
        .await;
        Ok(result)
    }

    async fn dump_for(&self, session_id: &str) -> Result<nyx_iface::ElementDump, SessionError> {
        let mut live = self.live.lock().await;
        let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
        let dump = entry.driver.dom_dump().await.map_err(SessionError::from)?;
        entry.last_dump = Some(dump.clone());
        Ok(dump)
    }

    /// The `evaluate` consequential class: grant re-check → fail-closed
    /// audit → execute. Page content never enters this decision.
    #[allow(clippy::too_many_arguments)]
    async fn execute_evaluate(
        &self,
        actor: &Principal,
        live_principal: &Principal,
        session_id: &str,
        rec: &nyx_store::SessionRecord,
        action: &SessionAction,
        payload: &serde_json::Value,
        args_hash: &str,
        origin: String,
        now: i64,
        started: Instant,
    ) -> Result<ActionResult, SessionError> {
        let kind = action.kind();
        let script = match action {
            SessionAction::Evaluate { script } => script.clone(),
            _ => unreachable!(),
        };
        // grant re-check: live principal holds session:evaluate AND the
        // attenuated session grant is live (revocation effective now)
        let basis = self
            .grant_allows(session_id, live_principal, scopes::SESSION_EVALUATE, now)
            .await?;
        let Some(basis) = basis else {
            // denied + audited (Gate B contract test 1/2)
            return self
                .deny(
                    actor,
                    session_id,
                    kind,
                    payload,
                    args_hash,
                    "authz_scope_missing",
                    "session:evaluate grant required (page content never authorises evaluate)",
                    origin,
                    now,
                    rec,
                    started,
                    true,
                )
                .await;
        };
        // fail-closed audit BEFORE execution (contract test 4)
        self.audit_row(
            &actor.id,
            "session.action.evaluate",
            session_id,
            "allow",
            serde_json::json!({
                "session_id": session_id,
                "action": "evaluate",
                "origin": origin,
                "grant": basis,
                "args_hash": args_hash,
                "script_sha256": sha256_hex(&script),
                "source_trust": "untrusted_web_content",
            }),
            now,
            true,
        )
        .await?;
        // execute
        let outcome = {
            let mut live_map = self.live.lock().await;
            let entry = live_map.get_mut(session_id).ok_or(SessionError::NotFound)?;
            entry
                .driver
                .evaluate(&script, EVALUATE_TIMEOUT)
                .await
                .map_err(SessionError::from)
        };
        let mut result = match outcome {
            Ok(value) => {
                let mut r = ActionResult::ok(kind);
                r.value = Some(value);
                r
            }
            Err(e) => ActionResult::failed(kind, e.detail()),
        };
        result.elapsed_ms = Some(started.elapsed().as_millis() as u64);
        result.source_trust = nyx_iface::SOURCE_TRUST.to_string();
        self.append_log_best_effort(
            session_id,
            kind,
            payload,
            args_hash,
            &result,
            &[scopes::SESSION_EVALUATE.to_string()],
            &actor.id,
            now,
            rec,
        )
        .await;
        Ok(result)
    }

    /// The `credential:use` consequential class (Batch 2): live
    /// grant re-check → vault lease (origin-bound, one-time) →
    /// fail-closed audit → trusted-input fill. The secret value
    /// exists only in host memory between lease and fill; it never
    /// enters the ActionLog, audit detail (alias/key/origin/lease
    /// id + sealed fingerprint only), results, or error strings,
    /// and element dumps never carry input values.
    #[allow(clippy::too_many_arguments)]
    async fn execute_credential(
        &self,
        actor: &Principal,
        live_principal: &Principal,
        session_id: &str,
        rec: &nyx_store::SessionRecord,
        action: &SessionAction,
        payload: &serde_json::Value,
        args_hash: &str,
        origin: String,
        now: i64,
        started: Instant,
    ) -> Result<ActionResult, SessionError> {
        let kind = action.kind();
        let (target, alias, key_name) = credential_parts(action);
        // Grant re-check: live principal holds credential:use AND the
        // attenuated session grant is live (revocation effective now).
        let basis = self
            .grant_allows(session_id, live_principal, scopes::CREDENTIAL_USE, now)
            .await?;
        let Some(basis) = basis else {
            self.denied_counter.fetch_add(1, Ordering::Relaxed);
            return self
                .deny(
                    actor,
                    session_id,
                    kind,
                    payload,
                    args_hash,
                    "authz_scope_missing",
                    "credential:use grant required",
                    origin,
                    now,
                    rec,
                    started,
                    true,
                )
                .await;
        };
        // Current committed origin from the live driver (the stored
        // row lags the batch); fall back to the row's URL origin.
        let current_origin = {
            let mut live_map = self.live.lock().await;
            match live_map.get_mut(session_id) {
                Some(entry) => entry
                    .driver
                    .current_url()
                    .await
                    .map(|u| origin_of(&u))
                    .filter(|o| !o.is_empty())
                    .unwrap_or_else(|| origin.clone()),
                None => origin.clone(),
            }
        };
        let Some(provider) = self.credential_provider.clone() else {
            self.denied_counter.fetch_add(1, Ordering::Relaxed);
            return self
                .deny(
                    actor,
                    session_id,
                    kind,
                    payload,
                    args_hash,
                    "configuration_required",
                    "credential vault is not configured on this host",
                    current_origin,
                    now,
                    rec,
                    started,
                    true,
                )
                .await;
        };
        let lease = match provider
            .lease_credential(&alias, &key_name, &current_origin, now)
            .await
        {
            Ok(l) => l,
            Err(e) => {
                self.denied_counter.fetch_add(1, Ordering::Relaxed);
                let (code, message) = match &e {
                    nyx_vault::VaultError::Locked | nyx_vault::VaultError::NotInitialised => (
                        "configuration_required",
                        "credential vault is locked; owner unlock required \
                         (agent principals never hold the passphrase)",
                    ),
                    nyx_vault::VaultError::OriginMismatch => (
                        "credential_origin_mismatch",
                        "credential origin binding does not match the current page origin",
                    ),
                    nyx_vault::VaultError::NotFound => {
                        ("credential_not_found", "credential reference not found")
                    }
                    _ => (
                        "credential_unavailable",
                        "sealed credential could not be leased",
                    ),
                };
                return self
                    .deny(
                        actor,
                        session_id,
                        kind,
                        payload,
                        args_hash,
                        code,
                        message,
                        current_origin,
                        now,
                        rec,
                        started,
                        true,
                    )
                    .await;
            }
        };
        if lease.expires_at <= now {
            self.denied_counter.fetch_add(1, Ordering::Relaxed);
            return self
                .deny(
                    actor,
                    session_id,
                    kind,
                    payload,
                    args_hash,
                    "credential_unavailable",
                    "credential lease expired before use",
                    current_origin,
                    now,
                    rec,
                    started,
                    true,
                )
                .await;
        }
        // Fail-closed audit BEFORE the fill: references + sealed
        // fingerprint only — never the value.
        self.audit_row(
            &actor.id,
            "session.action.credential_fill",
            session_id,
            "allow",
            serde_json::json!({
                "session_id": session_id,
                "action": kind,
                "alias": alias,
                "key": key_name,
                "origin": lease.origin,
                "lease_id": lease.lease_id,
                "fingerprint": lease.fingerprint,
                "grant": basis,
                "args_hash": args_hash,
                "source_trust": "untrusted_web_content",
            }),
            now,
            true,
        )
        .await?;
        // Trusted-input fill only: the value goes straight into the
        // driver's input dispatch; no page JS variable ever holds it.
        let outcome = {
            let mut live_map = self.live.lock().await;
            let entry = live_map.get_mut(session_id).ok_or(SessionError::NotFound)?;
            entry
                .driver
                .fill(&target, lease.value.as_str())
                .await
                .map_err(SessionError::from)
        };
        let mut result = match outcome {
            Ok(()) => ActionResult::ok(kind),
            Err(e) => ActionResult::failed(kind, e.detail()),
        };
        result.elapsed_ms = Some(started.elapsed().as_millis() as u64);
        result.source_trust = nyx_iface::SOURCE_TRUST.to_string();
        self.append_log_best_effort(
            session_id,
            kind,
            payload,
            args_hash,
            &result,
            &[scopes::CREDENTIAL_USE.to_string()],
            &actor.id,
            now,
            rec,
        )
        .await;
        Ok(result)
    }

    /// Denied-action path: audit + ActionLog row, typed result.
    ///
    /// E2 (Batch 2 entry condition, security Gate B §1b): for
    /// **consequential-class** denials (`evaluate`, credential,
    /// profile-mount mediated classes) the denial audit row is
    /// fail-closed like the allow row — if the append fails, the
    /// caller sees typed `AuditUnavailable` (and the denial counter
    /// increments) while the action remains denied: enforcement never
    /// depends on the row, and a consequential denial can never
    /// execute-and-lose-its-trail. Ordinary-class denials keep the
    /// R4 visible-not-closed posture (failure counted/logged inside
    /// `PrincipalService::audit`). No deadlock/recursion risk was
    /// found: the audit sink is a store append only and never calls
    /// back into this service, and `deny` is never invoked while the
    /// live-session lock is held.
    #[allow(clippy::too_many_arguments)]
    async fn deny(
        &self,
        actor: &Principal,
        session_id: &str,
        kind: &str,
        payload: &serde_json::Value,
        args_hash: &str,
        code: &str,
        message: &str,
        origin: String,
        now: i64,
        rec: &nyx_store::SessionRecord,
        started: Instant,
        consequential: bool,
    ) -> Result<ActionResult, SessionError> {
        let status = match code {
            "configuration_required" => 503,
            "budget_exceeded" => 429,
            _ => 403,
        };
        let mut detail = ErrorDetail::new(code, message, status);
        detail.op = Some("session.act".to_string());
        let mut result = ActionResult::failed(kind, detail);
        result.elapsed_ms = Some(started.elapsed().as_millis() as u64);
        result.source_trust = nyx_iface::SOURCE_TRUST.to_string();
        self.audit_row(
            &actor.id,
            &format!("session.act.{kind}"),
            session_id,
            "deny",
            serde_json::json!({
                "session_id": session_id,
                "action": kind,
                "origin": origin,
                "grant": "none",
                "args_hash": args_hash,
                "result": code,
                "source_trust": "untrusted_web_content",
            }),
            now,
            consequential,
        )
        .await?;
        self.append_log_best_effort(
            session_id,
            kind,
            payload,
            args_hash,
            &result,
            &[],
            &actor.id,
            now,
            rec,
        )
        .await;
        Ok(result)
    }

    #[allow(clippy::too_many_arguments)]
    async fn append_log_best_effort(
        &self,
        session_id: &str,
        kind: &str,
        payload: &serde_json::Value,
        args_hash: &str,
        result: &ActionResult,
        scopes_used: &[String],
        actor_id: &str,
        now: i64,
        _rec: &nyx_store::SessionRecord,
    ) {
        let result_json = serde_json::json!({
            "status": result.status,
            "final_url": result.final_url,
            "snapshot_id": result.snapshot_id,
            "screenshot_id": result.screenshot_id,
            "refs": result.refs,
        })
        .to_string();
        // ActionLog appends are durable-trail writes: failure is logged
        // (R4 visibility via the audit counter path), never silent, but
        // an ordinary action's result is already audited above.
        if let Err(e) = self
            .store
            .append_action_log(
                session_id,
                kind,
                &payload.to_string(),
                args_hash,
                &result_json,
                scopes_used,
                actor_id,
                now,
            )
            .await
        {
            eprintln!(
                "error: nyx-session: action_log append failed session={session_id} action={kind}: {e}"
            );
        }
    }

    /// Dispatch one ordinary action to the driver (extraction and
    /// snapshot attribution composed here).
    async fn run_action(
        &self,
        actor: &Principal,
        session_id: &str,
        action: &SessionAction,
    ) -> Result<ActionResult, SessionError> {
        let kind = action.kind();
        match action {
            SessionAction::Navigate { url, .. } => {
                let final_url = {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry
                        .driver
                        .navigate(url)
                        .await
                        .map_err(SessionError::from)?
                };
                let mut r = ActionResult::ok(kind);
                r.final_url = Some(final_url);
                // navigation invalidates dumps/refs (epoch bump)
                {
                    let mut live = self.live.lock().await;
                    if let Some(entry) = live.get_mut(session_id) {
                        entry.navigation_epoch += 1;
                        entry.last_dump = None;
                    }
                }
                Ok(r)
            }
            SessionAction::Click {
                target,
                selector,
                mode,
            } => {
                let target = legacy_target(target, selector).ok_or_else(|| {
                    SessionError::InvalidRequest("click requires a target".into())
                })?;
                let mode = *mode;
                {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry
                        .driver
                        .click(&target, mode)
                        .await
                        .map_err(SessionError::from)?;
                }
                Ok(ActionResult::ok(kind))
            }
            SessionAction::Fill {
                target,
                selector,
                value,
                text,
            } => {
                let target = legacy_target(target, selector)
                    .ok_or_else(|| SessionError::InvalidRequest("fill requires a target".into()))?;
                let resolved = match (value, text) {
                    (Some(FillValue::Text { text }), _) => text.clone(),
                    (Some(FillValue::Env { var }), _) => {
                        require_scope(actor, scopes::ENV_USE).map_err(SessionError::from)?;
                        std::env::var(var).map_err(|_| {
                            SessionError::InvalidRequest(format!(
                                "environment variable {var} is not set in the host process"
                            ))
                        })?
                    }
                    (Some(FillValue::Credential { .. }), _) => {
                        return Err(SessionError::NotYetAvailable(
                            "credential fill lands in Batch 2 (denied fail-closed)".into(),
                        ))
                    }
                    (None, Some(t)) => t.clone(),
                    (None, None) => {
                        return Err(SessionError::InvalidRequest(
                            "fill requires value or text".into(),
                        ))
                    }
                };
                {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry
                        .driver
                        .fill(&target, &resolved)
                        .await
                        .map_err(SessionError::from)?;
                }
                Ok(ActionResult::ok(kind))
            }
            SessionAction::Type {
                target,
                text,
                interval_ms: _,
            } => {
                {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry
                        .driver
                        .fill(target, text)
                        .await
                        .map_err(SessionError::from)?;
                }
                Ok(ActionResult::ok(kind))
            }
            SessionAction::Select { target, choice } => {
                {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry
                        .driver
                        .select(target, choice)
                        .await
                        .map_err(SessionError::from)?;
                }
                Ok(ActionResult::ok(kind))
            }
            SessionAction::Hover { target } => {
                {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry
                        .driver
                        .hover(target)
                        .await
                        .map_err(SessionError::from)?;
                }
                Ok(ActionResult::ok(kind))
            }
            SessionAction::Scroll { to, .. } => {
                {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry.driver.scroll(to).await.map_err(SessionError::from)?;
                }
                Ok(ActionResult::ok(kind))
            }
            SessionAction::PressKey { key, modifiers } => {
                {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry
                        .driver
                        .press_key(key, modifiers)
                        .await
                        .map_err(SessionError::from)?;
                }
                Ok(ActionResult::ok(kind))
            }
            SessionAction::WaitFor {
                selector,
                spec,
                timeout_ms,
            } => {
                let spec = match spec {
                    Some(s) => s.clone(),
                    None => nyx_iface::WaitSpec::Selector {
                        target: Target::Css {
                            selector: selector.clone().unwrap_or_default(),
                        },
                    },
                };
                let timeout =
                    std::time::Duration::from_millis(u64::from(timeout_ms.unwrap_or(5_000)));
                {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry
                        .driver
                        .wait_for(&spec, timeout)
                        .await
                        .map_err(SessionError::from)?;
                }
                Ok(ActionResult::ok(kind))
            }
            SessionAction::Extract {
                schema,
                strategy,
                into_dataset: _,
            } => {
                let html = {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry
                        .driver
                        .page_content()
                        .await
                        .map_err(SessionError::from)?
                };
                let snapshot_id = self
                    .store
                    .put_snapshot_attributed(
                        html.as_bytes(),
                        Some("text/html"),
                        session_id,
                        &actor.id,
                        now_unix(),
                    )
                    .await
                    .map_err(SessionError::from)?;
                let mut r = ActionResult::ok(kind);
                r.snapshot_id = Some(snapshot_id.clone());
                if let Some(schema) = schema {
                    let outcome = nyx_extract::extract_record(
                        &html,
                        None,
                        schema,
                        if strategy.is_empty() {
                            "auto"
                        } else {
                            strategy
                        },
                    );
                    let records: Vec<serde_json::Value> = outcome
                        .records
                        .iter()
                        .map(|rec| {
                            serde_json::json!({
                                "data": rec.data,
                                "provenance": {
                                    "strategy": rec.provenance.strategy,
                                    "selector": rec.provenance.selector,
                                    "confidence": rec.provenance.confidence,
                                    "recipe_hash": rec.provenance.recipe_hash,
                                },
                                "validation": rec.validation,
                            })
                        })
                        .collect();
                    r.value = Some(serde_json::json!({
                        "records": records,
                        "validation": outcome.validation,
                        "snapshot_id": snapshot_id,
                        "source_trust": "untrusted_web_content",
                    }));
                } else {
                    let extraction =
                        nyx_extract::extract(&html, None, &nyx_extract::ExtractOptions::default());
                    r.value = Some(serde_json::json!({
                        "markdown": extraction.markdown,
                        "links": extraction.links,
                        "snapshot_id": snapshot_id,
                        "source_trust": "untrusted_web_content",
                    }));
                }
                Ok(r)
            }
            SessionAction::Screenshot { full, format, .. } => {
                let bytes = {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry
                        .driver
                        .screenshot(*full, format)
                        .await
                        .map_err(SessionError::from)?
                };
                let ct =
                    if format.eq_ignore_ascii_case("jpeg") || format.eq_ignore_ascii_case("jpg") {
                        "image/jpeg"
                    } else {
                        "image/png"
                    };
                let snapshot_id = self
                    .store
                    .put_snapshot_attributed(&bytes, Some(ct), session_id, &actor.id, now_unix())
                    .await
                    .map_err(SessionError::from)?;
                let mut r = ActionResult::ok(kind);
                r.screenshot_id = Some(snapshot_id.clone());
                r.snapshot_id = Some(snapshot_id);
                Ok(r)
            }
            SessionAction::Assert { condition } => {
                let ok = self.check_assert(session_id, condition).await?;
                if ok {
                    Ok(ActionResult::ok(kind))
                } else {
                    Err(SessionError::InvalidRequest(
                        "assertion failed (see fresh dump)".to_string(),
                    ))
                }
            }
            SessionAction::List { .. } => {
                let dump = self.dump_for(session_id).await?;
                let mut r = ActionResult::ok(kind);
                r.refs = dump.elements.iter().map(|e| e.ref_id.clone()).collect();
                r.dump = Some(dump);
                Ok(r)
            }
            SessionAction::Checkpoint { .. } => Ok(ActionResult::ok(kind)),
            SessionAction::Evaluate { .. } | SessionAction::FillCredential { .. } => Err(
                SessionError::InvalidRequest("internal variant routing".into()),
            ),
        }
    }

    async fn check_assert(
        &self,
        session_id: &str,
        condition: &nyx_iface::AssertCondition,
    ) -> Result<bool, SessionError> {
        match condition {
            nyx_iface::AssertCondition::SelectorVisible { target } => {
                let spec = nyx_iface::WaitSpec::Selector {
                    target: target.clone(),
                };
                let timeout = std::time::Duration::from_millis(150);
                let mut live = self.live.lock().await;
                let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                Ok(entry.driver.wait_for(&spec, timeout).await.is_ok())
            }
            nyx_iface::AssertCondition::TextPresent { text } => {
                let html = {
                    let mut live = self.live.lock().await;
                    let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                    entry
                        .driver
                        .page_content()
                        .await
                        .map_err(SessionError::from)?
                };
                Ok(html.contains(text.as_str()))
            }
            nyx_iface::AssertCondition::UrlContains { contains } => {
                let mut live = self.live.lock().await;
                let entry = live.get_mut(session_id).ok_or(SessionError::NotFound)?;
                let url = entry.driver.current_url().await.unwrap_or_default();
                Ok(url.contains(contains.as_str()))
            }
        }
    }
}

#[async_trait]
impl<S> ErasedSessionService for SessionService<S>
where
    S: SessionStore + nyx_store::AuthStore + Send + Sync + 'static,
{
    async fn create(
        &self,
        principal: &Principal,
        req: &nyx_iface::CreateSessionRequest,
    ) -> Result<nyx_iface::SessionInfo, SessionError> {
        self.create_session(principal, req).await
    }
    async fn act(
        &self,
        principal: &Principal,
        req: &nyx_iface::SessionActRequest,
    ) -> Result<Vec<nyx_iface::ActionResult>, SessionError> {
        self.act(principal, req).await
    }
    async fn close(
        &self,
        principal: &Principal,
        session_id: &str,
        req: &nyx_iface::CloseSessionRequest,
    ) -> Result<nyx_iface::SessionSummary, SessionError> {
        self.close_session(principal, session_id, req).await
    }
}

/// Extract `(target, alias, key)` from a credential-class action
/// (`fill_credential`, or `fill` with a credential value). References
/// only — a value never exists at this layer.
fn credential_parts(action: &SessionAction) -> (Target, String, String) {
    match action {
        SessionAction::FillCredential { target, alias, key } => {
            (target.clone(), alias.clone(), key.clone())
        }
        SessionAction::Fill {
            target,
            selector,
            value: Some(FillValue::Credential { alias, key }),
            ..
        } => (
            legacy_target(target, selector).unwrap_or(Target::Css {
                selector: String::new(),
            }),
            alias.clone(),
            key.clone(),
        ),
        _ => (
            Target::Css {
                selector: String::new(),
            },
            String::new(),
            String::new(),
        ),
    }
}

fn legacy_target(target: &Option<Target>, selector: &Option<String>) -> Option<Target> {
    target
        .clone()
        .or_else(|| selector.clone().map(|s| Target::Css { selector: s }))
}

/// Redact an action payload for the ActionLog/audit: fill text and
/// evaluate scripts never appear (values → `<redacted>`, scripts →
/// hash). Credential aliases stay (they name, never reveal, secrets).
fn redact_value(v: &mut serde_json::Value, action: &SessionAction) {
    match action {
        SessionAction::Fill { .. } => {
            if let Some(obj) = v.as_object_mut() {
                if obj.contains_key("text") {
                    obj.insert(
                        "text".to_string(),
                        serde_json::Value::String("<redacted>".into()),
                    );
                }
                if let Some(value) = obj.get_mut("value") {
                    redact_fill_value(value);
                }
            }
        }
        SessionAction::Evaluate { script } => {
            if let Some(obj) = v.as_object_mut() {
                obj.insert(
                    "script".to_string(),
                    serde_json::json!({ "sha256": sha256_hex(script) }),
                );
            }
        }
        SessionAction::Type { .. } => {
            if let Some(obj) = v.as_object_mut() {
                if obj.contains_key("text") {
                    obj.insert(
                        "text".to_string(),
                        serde_json::Value::String("<redacted>".into()),
                    );
                }
            }
        }
        SessionAction::FillCredential { .. } => {
            // Batch 2: the payload is reference-only by construction
            // (target/alias/key). Defence in depth: strip any stray
            // value-bearing keys so a future shape change cannot
            // smuggle a secret into the log.
            if let Some(obj) = v.as_object_mut() {
                obj.remove("value");
                obj.remove("text");
            }
        }
        _ => {}
    }
}

fn redact_fill_value(v: &mut serde_json::Value) {
    if let Some(obj) = v.as_object_mut() {
        match obj.get("kind").and_then(|k| k.as_str()) {
            Some("text") => {
                obj.insert(
                    "text".to_string(),
                    serde_json::Value::String("<redacted>".into()),
                );
            }
            Some("env") => {
                obj.insert(
                    "var".to_string(),
                    serde_json::Value::String("<redacted>".into()),
                );
            }
            Some("credential") => {
                // Reference-only by construction (alias/key stay);
                // strip stray value keys defensively (Batch 2).
                obj.remove("value");
                obj.remove("text");
            }
            _ => {}
        }
    }
}
