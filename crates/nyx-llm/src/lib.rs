//! `nyx-llm` — BYO-endpoint LLM provider abstraction (Phase 3
//! Batch 4, architecture §5.1).
//!
//! One trait ([`LlmProvider`]); HTTP lives in this crate only, over
//! the workspace `reqwest` stack (rustls). Callers (the `answer`
//! service in `nyx-jobs`, the `llm:` extraction rung in
//! `nyx-extract`) depend on the trait, never on HTTP, endpoints, or
//! keys.
//!
//! Configuration is operator-only: `nyx.toml [llm]` plus
//! `NYX_LLM_*` env overrides (env wins). Keys never come from
//! request bodies, MCP parameters, or REST parameters — the surface
//! request types carry no key field and deny unknown fields.
//! There are no default endpoints: unconfigured means
//! `configuration_required` on every surface, honestly advertised.
//!
//! Endpoint safety is enforced at config load: `https` everywhere,
//! plain `http` only on loopback (local Ollama). The configured
//! endpoint is operator trust (the operator's own BYO gateway);
//! redirects to a different host are denied, and DNS resolution
//! uses the normal resolver for that operator-configured endpoint.
//! Provider error bodies are never echoed to callers: errors carry
//! a status and a kind only, because some gateways put secrets in
//! error bodies.
//!
//! Usage honesty (FR-17): provider-reported usage is authoritative
//! for budgets. [`estimate_tokens`] is a planning-only pre-flight
//! estimate, labelled as such by callers; a response without
//! reported usage is recorded as unreported, never silently
//! estimated-as-actual.

use std::sync::Arc;
use std::time::Duration;

pub mod config;

pub use config::{LlmConfig, LlmConfigDescription};

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-llm";

/// Hard cap on one provider response body (bytes). Larger bodies
/// are `malformed_response`, never partially parsed.
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// Provider ids understood by the config loader. An unknown id is
/// a typed error at config load (`unknown_provider`), never a
/// surprise at first request.
pub const PROVIDER_OPENAI_COMPAT: &str = "openai-compat";
/// Alias accepted for the OpenAI-compatible wire format.
pub const PROVIDER_OPENAI_ALIAS: &str = "openai";
/// Ollama native (`/api/chat`).
pub const PROVIDER_OLLAMA: &str = "ollama";

/// Planning-only token estimate: `ceil(chars / 4)`. Estimates are
/// for pre-flight reservation only (FR-17); provider-reported
/// usage replaces them on settle, and unreported usage is never
/// recorded as if it were reported.
pub fn estimate_tokens(text: &str) -> u64 {
    let chars = text.chars().count() as u64;
    chars.div_ceil(4)
}

/// One chat message in a completion request.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatMessage {
    /// Role (`system`, `user`, or `assistant`).
    pub role: String,
    /// Message content.
    pub content: String,
}

impl ChatMessage {
    /// A `user`-role message.
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
        }
    }

    /// An `assistant`-role message.
    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
        }
    }
}

/// A completion request (architecture §5.1 shape).
#[derive(Debug, Clone, PartialEq)]
pub struct CompletionRequest {
    /// System prompt (may be empty).
    pub system: String,
    /// Chat messages after the system prompt.
    pub messages: Vec<ChatMessage>,
    /// Maximum completion tokens requested.
    pub max_tokens: u32,
    /// Sampling temperature, pinned per call site.
    pub temperature: f32,
}

impl Default for CompletionRequest {
    fn default() -> Self {
        Self {
            system: String::new(),
            messages: Vec::new(),
            max_tokens: 1024,
            temperature: 0.0,
        }
    }
}

/// Token usage for one completion. `reported` is true only when
/// the provider itself reported numbers; estimates never set it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// Provider-reported prompt tokens, when reported.
    pub prompt_tokens: Option<u64>,
    /// Provider-reported completion tokens, when reported.
    pub completion_tokens: Option<u64>,
    /// Provider-reported total tokens, when reported.
    pub total_tokens: Option<u64>,
    /// True iff any figure above came from the provider.
    pub reported: bool,
}

impl Usage {
    /// Observed total: reported `total_tokens`, else
    /// prompt+completion when both were reported, else `None`
    /// (unreported — callers must not invent a figure).
    pub fn total_observed(&self) -> Option<u64> {
        if let Some(total) = self.total_tokens {
            return Some(total);
        }
        match (self.prompt_tokens, self.completion_tokens) {
            (Some(prompt), Some(completion)) => Some(prompt.saturating_add(completion)),
            _ => None,
        }
    }
}

/// One completed LLM response.
#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
    /// Completion text.
    pub text: String,
    /// Model that produced it (provider-reported, else the
    /// configured model).
    pub model: String,
    /// Provider finish reason, when reported (`stop`, `length`, …).
    pub finish_reason: Option<String>,
    /// Token usage (reported flags honesty).
    pub usage: Usage,
}

/// Typed provider failures. Provider response bodies never appear
/// in any variant — status + kind only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmError {
    /// No provider/base_url/model configured: the honest
    /// `configuration_required` (503) surface.
    Unconfigured(String),
    /// Provider id not recognized at config load.
    UnknownProvider(String),
    /// Config failed validation (endpoint safety, timeout ceilings).
    InvalidConfig(String),
    /// The provider rejected the credentials (401/403).
    AuthRejected {
        /// HTTP status from the provider.
        status: u16,
    },
    /// The provider rate-limited the call (429).
    RateLimited {
        /// HTTP status from the provider.
        status: u16,
    },
    /// The provider returned a 5xx (or other unexpected status).
    ProviderError {
        /// HTTP status from the provider.
        status: u16,
    },
    /// Connect/request/total timeout.
    Timeout,
    /// Response body absent, oversized, or wrongly shaped.
    MalformedResponse(String),
    /// Transport failure below HTTP (DNS, connect, TLS). Carries
    /// no provider-controlled text.
    Transport,
}

impl LlmError {
    /// Machine-readable kind for audit/error surfaces.
    pub fn kind(&self) -> &'static str {
        match self {
            LlmError::Unconfigured(_) => "configuration_required",
            LlmError::UnknownProvider(_) => "unknown_provider",
            LlmError::InvalidConfig(_) => "invalid_config",
            LlmError::AuthRejected { .. } => "auth_rejected",
            LlmError::RateLimited { .. } => "rate_limited",
            LlmError::ProviderError { .. } => "provider_error",
            LlmError::Timeout => "timeout",
            LlmError::MalformedResponse(_) => "malformed_response",
            LlmError::Transport => "transport_error",
        }
    }

    /// HTTP status carried by the error, when any.
    pub fn status(&self) -> Option<u16> {
        match self {
            LlmError::AuthRejected { status }
            | LlmError::RateLimited { status }
            | LlmError::ProviderError { status } => Some(*status),
            _ => None,
        }
    }
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmError::Unconfigured(m) => write!(f, "llm not configured: {m}"),
            LlmError::UnknownProvider(p) => write!(f, "unknown llm provider '{p}'"),
            LlmError::InvalidConfig(m) => write!(f, "invalid llm configuration: {m}"),
            LlmError::AuthRejected { status } => {
                write!(f, "llm provider rejected credentials (status {status})")
            }
            LlmError::RateLimited { status } => {
                write!(f, "llm provider rate-limited the call (status {status})")
            }
            LlmError::ProviderError { status } => {
                write!(f, "llm provider error (status {status})")
            }
            LlmError::Timeout => write!(f, "llm provider timed out"),
            LlmError::MalformedResponse(m) => write!(f, "malformed llm provider response: {m}"),
            LlmError::Transport => write!(f, "llm provider transport error"),
        }
    }
}

impl std::error::Error for LlmError {}

/// The provider trait (architecture §5.1). Implementations are
/// used as trait objects (`Arc<dyn LlmProvider>`) injected by the
/// host; callers never see HTTP, endpoints, or keys.
#[async_trait::async_trait]
pub trait LlmProvider: Send + Sync {
    /// Provider id (`openai-compat` | `ollama`).
    fn id(&self) -> &str;
    /// Run one chat completion.
    async fn complete(&self, req: &CompletionRequest) -> Result<Completion, LlmError>;
}

/// Project a completion's usage onto the shared wire summary
/// shape (`nyx_iface::LlmUsageSummary`, FR-17). Callers supply
/// provider/model/estimate context; reported figures pass
/// through untouched and unreported stays `None`.
pub fn usage_summary(
    usage: &Usage,
    provider: &str,
    model: &str,
    estimated_tokens: u64,
) -> nyx_iface::LlmUsageSummary {
    nyx_iface::LlmUsageSummary {
        provider: provider.to_string(),
        model: model.to_string(),
        prompt_tokens: usage.prompt_tokens,
        completion_tokens: usage.completion_tokens,
        total_tokens: usage.total_observed(),
        reported: usage.reported,
        estimated_tokens,
    }
}

/// Build the HTTP client shared by both providers: bounded
/// connect/total timeouts, and a redirect policy that refuses to
/// follow a redirect to a different host (the configured endpoint
/// is the trust boundary; a silent cross-host bounce would not be)
/// and stops after a small hop budget.
fn http_client(
    connect_timeout: Duration,
    total_timeout: Duration,
) -> Result<reqwest::Client, LlmError> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > 3 {
            return attempt.stop();
        }
        let from_host = attempt
            .previous()
            .last()
            .and_then(|u| u.host_str().map(str::to_string));
        let to_host = attempt.url().host_str().map(str::to_string);
        if from_host.is_some() && to_host.is_some() && from_host != to_host {
            return attempt.error("cross-host llm redirect denied");
        }
        attempt.follow()
    });
    reqwest::Client::builder()
        .connect_timeout(connect_timeout)
        .timeout(total_timeout)
        .redirect(policy)
        .build()
        .map_err(|_| LlmError::Transport)
}

/// Map a reqwest failure onto the typed taxonomy (status-shaped
/// errors are mapped by status before this is consulted).
fn map_reqwest_err(e: &reqwest::Error) -> LlmError {
    if e.is_timeout() {
        LlmError::Timeout
    } else {
        LlmError::Transport
    }
}

/// Map a non-success HTTP status onto the taxonomy. The response
/// body is deliberately not read into the error.
fn status_error(status: reqwest::StatusCode) -> LlmError {
    let code = status.as_u16();
    match code {
        401 | 403 => LlmError::AuthRejected { status: code },
        429 => LlmError::RateLimited { status: code },
        _ => LlmError::ProviderError { status: code },
    }
}

/// Read a success body with the size cap applied before parsing.
async fn read_capped(resp: reqwest::Response) -> Result<serde_json::Value, LlmError> {
    let bytes = resp.bytes().await.map_err(|e| map_reqwest_err(&e))?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err(LlmError::MalformedResponse(
            "provider response exceeds size cap".to_string(),
        ));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| LlmError::MalformedResponse("provider response is not JSON".to_string()))
}

/// OpenAI-compatible Chat Completions provider
/// (`POST <base>/v1/chat/completions`, bearer key when configured).
/// Covers OpenAI and most BYO gateways speaking the same wire
/// format.
pub struct OpenAiCompatProvider {
    id: String,
    base_url: String,
    model: String,
    api_key: Option<String>,
    client: reqwest::Client,
}

impl OpenAiCompatProvider {
    /// Build from a validated config (see [`LlmConfig::validate`]).
    pub fn from_config(cfg: &LlmConfig) -> Result<Self, LlmError> {
        let client = http_client(cfg.connect_timeout(), cfg.total_timeout())?;
        Ok(Self {
            id: PROVIDER_OPENAI_COMPAT.to_string(),
            base_url: cfg.base_url.clone().unwrap_or_default(),
            model: cfg.model.clone().unwrap_or_default(),
            api_key: cfg.api_key.clone(),
            client,
        })
    }

    fn endpoint(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        if base.ends_with("/v1") {
            format!("{base}/chat/completions")
        } else {
            format!("{base}/v1/chat/completions")
        }
    }
}

#[async_trait::async_trait]
impl LlmProvider for OpenAiCompatProvider {
    fn id(&self) -> &str {
        &self.id
    }

    async fn complete(&self, req: &CompletionRequest) -> Result<Completion, LlmError> {
        let mut messages: Vec<serde_json::Value> = Vec::new();
        if !req.system.is_empty() {
            messages.push(serde_json::json!({"role": "system", "content": req.system}));
        }
        for message in &req.messages {
            messages.push(serde_json::json!({
                "role": message.role,
                "content": message.content,
            }));
        }
        let body = serde_json::json!({
            "model": self.model,
            "messages": messages,
            "max_tokens": req.max_tokens,
            "temperature": req.temperature,
        });
        // Manual JSON body: the workspace reqwest stack does not
        // enable reqwest's `json` feature.
        let body_text = serde_json::to_string(&body).unwrap_or_else(|_| "{}".to_string());
        let mut builder = self
            .client
            .post(self.endpoint())
            .header("content-type", "application/json")
            .body(body_text);
        if let Some(key) = &self.api_key {
            builder = builder.bearer_auth(key);
        }
        let resp = builder.send().await.map_err(|e| map_reqwest_err(&e))?;
        if !resp.status().is_success() {
            return Err(status_error(resp.status()));
        }
        let value = read_capped(resp).await?;
        let choice = value
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|choices| choices.first())
            .ok_or_else(|| LlmError::MalformedResponse("missing choices[0]".to_string()))?;
        let text = choice
            .pointer("/message/content")
            .and_then(|c| c.as_str())
            .ok_or_else(|| {
                LlmError::MalformedResponse("missing choices[0].message.content".to_string())
            })?
            .to_string();
        let model = value
            .get("model")
            .and_then(|m| m.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| self.model.clone());
        let finish_reason = choice
            .get("finish_reason")
            .and_then(|f| f.as_str())
            .map(str::to_string);
        let usage = parse_openai_usage(value.get("usage"));
        Ok(Completion {
            text,
            model,
            finish_reason,
            usage,
        })
    }
}

fn parse_openai_usage(raw: Option<&serde_json::Value>) -> Usage {
    let Some(usage) = raw.filter(|u| u.is_object()) else {
        return Usage::default();
    };
    let prompt = usage.get("prompt_tokens").and_then(|v| v.as_u64());
    let completion = usage.get("completion_tokens").and_then(|v| v.as_u64());
    let total = usage.get("total_tokens").and_then(|v| v.as_u64());
    Usage {
        prompt_tokens: prompt,
        completion_tokens: completion,
        total_tokens: total,
        reported: prompt.is_some() || completion.is_some() || total.is_some(),
    }
}

/// Ollama native provider (`POST <base>/api/chat`, non-streaming).
pub struct OllamaProvider {
    id: String,
    base_url: String,
    model: String,
    client: reqwest::Client,
}

impl OllamaProvider {
    /// Build from a validated config.
    pub fn from_config(cfg: &LlmConfig) -> Result<Self, LlmError> {
        let client = http_client(cfg.connect_timeout(), cfg.total_timeout())?;
        Ok(Self {
            id: PROVIDER_OLLAMA.to_string(),
            base_url: cfg.base_url.clone().unwrap_or_default(),
            model: cfg.model.clone().unwrap_or_default(),
            client,
        })
    }

    fn endpoint(&self) -> String {
        format!("{}/api/chat", self.base_url.trim_end_matches('/'))
    }
}

#[async_trait::async_trait]
impl LlmProvider for OllamaProvider {
    fn id(&self) -> &str {
        &self.id
    }

    async fn complete(&self, req: &CompletionRequest) -> Result<Completion, LlmError> {
        let mut messages: Vec<serde_json::Value> = Vec::new();
        if !req.system.is_empty() {
            messages.push(serde_json::json!({"role": "system", "content": req.system}));
        }
        for message in &req.messages {
            messages.push(serde_json::json!({
                "role": message.role,
                "content": message.content,
            }));
        }
        let body = serde_json::json!({
            "model": self.model,
            "stream": false,
            "messages": messages,
            "options": {
                "temperature": req.temperature,
                "num_predict": req.max_tokens,
            },
        });
        let body_text = serde_json::to_string(&body).unwrap_or_else(|_| "{}".to_string());
        let resp = self
            .client
            .post(self.endpoint())
            .header("content-type", "application/json")
            .body(body_text)
            .send()
            .await
            .map_err(|e| map_reqwest_err(&e))?;
        if !resp.status().is_success() {
            return Err(status_error(resp.status()));
        }
        let value = read_capped(resp).await?;
        let text = value
            .pointer("/message/content")
            .and_then(|c| c.as_str())
            .ok_or_else(|| LlmError::MalformedResponse("missing message.content".to_string()))?
            .to_string();
        let model = value
            .get("model")
            .and_then(|m| m.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| self.model.clone());
        let finish_reason = value
            .get("done_reason")
            .and_then(|f| f.as_str())
            .map(str::to_string);
        let prompt = value.get("prompt_eval_count").and_then(|v| v.as_u64());
        let completion = value.get("eval_count").and_then(|v| v.as_u64());
        let usage = Usage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: match (prompt, completion) {
                (Some(p), Some(c)) => Some(p.saturating_add(c)),
                _ => None,
            },
            reported: prompt.is_some() || completion.is_some(),
        };
        Ok(Completion {
            text,
            model,
            finish_reason,
            usage,
        })
    }
}

/// Construct the trait-object provider for a validated config.
/// Unconfigured configs yield `configuration_required`; unknown
/// provider ids yield `unknown_provider` (both at load time).
pub fn provider_from_config(cfg: &LlmConfig) -> Result<Option<Arc<dyn LlmProvider>>, LlmError> {
    if !cfg.is_configured() {
        return Ok(None);
    }
    cfg.validate()?;
    let provider: Arc<dyn LlmProvider> = match cfg.provider.as_deref() {
        Some(PROVIDER_OPENAI_COMPAT) | Some(PROVIDER_OPENAI_ALIAS) => {
            Arc::new(OpenAiCompatProvider::from_config(cfg)?)
        }
        Some(PROVIDER_OLLAMA) => Arc::new(OllamaProvider::from_config(cfg)?),
        Some(other) => return Err(LlmError::UnknownProvider(other.to_string())),
        None => return Ok(None),
    };
    Ok(Some(provider))
}
