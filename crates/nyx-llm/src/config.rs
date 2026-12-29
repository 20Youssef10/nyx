//! LLM configuration resolution (architecture §5.1).
//!
//! Sources, lowest to highest precedence: `nyx.toml [llm]` file
//! values, then `NYX_LLM_*` environment overrides. Keys come only
//! from these operator sources — never from request bodies, MCP
//! parameters, or REST parameters (the surface request types have
//! no key field at all).
//!
//! Env names: `NYX_LLM_PROVIDER`, `NYX_LLM_BASE_URL`,
//! `NYX_LLM_MODEL`, `NYX_LLM_API_KEY`, `NYX_LLM_TIMEOUT_SECS`,
//! `NYX_LLM_CONNECT_TIMEOUT_SECS`.
//!
//! File keys under `[llm]`: `provider`, `base_url`, `model`,
//! `api_key`, `timeout_secs`, `connect_timeout_secs` (flat
//! `llm.<key> = …` lines outside a section are also accepted, for
//! parity with the flat `nyx.toml` convention elsewhere in Nyx).
//! Preferring the env for the key is recommended: resolved configs
//! are never printed by `doctor`, and descriptions carry the
//! endpoint host only.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

use super::{LlmError, PROVIDER_OLLAMA, PROVIDER_OPENAI_ALIAS, PROVIDER_OPENAI_COMPAT};

/// Default total request timeout (seconds).
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;
/// Default connect timeout (seconds).
pub const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 10;
/// Ceiling for the total timeout (seconds).
pub const MAX_TIMEOUT_SECS: u64 = 600;
/// Ceiling for the connect timeout (seconds).
pub const MAX_CONNECT_TIMEOUT_SECS: u64 = 60;

/// Resolved LLM configuration (operator config only).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LlmConfig {
    /// Provider id (`openai-compat` | `openai` | `ollama`).
    pub provider: Option<String>,
    /// Base URL of the BYO endpoint (no default endpoint exists).
    pub base_url: Option<String>,
    /// Model name sent with every request (per-request overrides
    /// are refused in v1; config is the trust boundary).
    pub model: Option<String>,
    /// API key, from env or the config file only. Never logged,
    /// never described, never returned by [`LlmConfig::describe`].
    pub api_key: Option<String>,
    /// Total request timeout override (seconds).
    pub timeout_secs: Option<u64>,
    /// Connect timeout override (seconds).
    pub connect_timeout_secs: Option<u64>,
}

impl LlmConfig {
    /// True when provider, base URL, and model are all present.
    /// Anything less is unconfigured (`configuration_required`).
    pub fn is_configured(&self) -> bool {
        self.provider.is_some() && self.base_url.is_some() && self.model.is_some()
    }

    /// Total timeout (bounded, ceiling-checked in [`Self::validate`]).
    pub fn total_timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS))
    }

    /// Connect timeout (bounded, ceiling-checked in
    /// [`Self::validate`]).
    pub fn connect_timeout(&self) -> Duration {
        Duration::from_secs(
            self.connect_timeout_secs
                .unwrap_or(DEFAULT_CONNECT_TIMEOUT_SECS),
        )
    }

    /// Validate endpoint safety and ceilings. Called at config
    /// load so a bad endpoint fails early and typed, never at
    /// first-request surprise:
    ///
    /// - unknown provider id → [`LlmError::UnknownProvider`]
    /// - `https` required off-loopback; `http` only on loopback
    ///   (local Ollama)
    /// - timeouts must be positive and within ceilings
    pub fn validate(&self) -> Result<(), LlmError> {
        match self.provider.as_deref() {
            Some(PROVIDER_OPENAI_COMPAT) | Some(PROVIDER_OPENAI_ALIAS) | Some(PROVIDER_OLLAMA) => {}
            Some(other) => return Err(LlmError::UnknownProvider(other.to_string())),
            None => {}
        }
        if let Some(secs) = self.timeout_secs {
            if secs == 0 || secs > MAX_TIMEOUT_SECS {
                return Err(LlmError::InvalidConfig(format!(
                    "timeout_secs {secs} outside 1..={MAX_TIMEOUT_SECS}"
                )));
            }
        }
        if let Some(secs) = self.connect_timeout_secs {
            if secs == 0 || secs > MAX_CONNECT_TIMEOUT_SECS {
                return Err(LlmError::InvalidConfig(format!(
                    "connect_timeout_secs {secs} outside 1..={MAX_CONNECT_TIMEOUT_SECS}"
                )));
            }
        }
        if let Some(base) = &self.base_url {
            validate_endpoint(base)?;
        }
        Ok(())
    }

    /// Key-free description for `doctor`/status surfaces: provider,
    /// endpoint **host** (never credentials, never the key), and
    /// model. Echoing the host is the documented audit boundary
    /// (architecture §5.1); the key never appears.
    pub fn describe(&self) -> LlmConfigDescription {
        let host = self.base_url.as_deref().map(|base| {
            reqwest::Url::parse(base)
                .ok()
                .and_then(|u| {
                    let scheme = u.scheme().to_string();
                    u.host_str().map(|host| format!("{scheme}://{host}"))
                })
                .unwrap_or_else(|| "<invalid endpoint>".to_string())
        });
        LlmConfigDescription {
            configured: self.is_configured(),
            provider: self.provider.clone(),
            endpoint_host: host,
            model: self.model.clone(),
            key_present: self.api_key.as_ref().is_some_and(|k| !k.is_empty()),
        }
    }
}

/// Key-free config description (safe for `doctor` output).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct LlmConfigDescription {
    /// Whether provider+base_url+model are all present.
    pub configured: bool,
    /// Configured provider id, when any.
    pub provider: Option<String>,
    /// Endpoint scheme+host only (never a key, never a path).
    pub endpoint_host: Option<String>,
    /// Configured model, when any.
    pub model: Option<String>,
    /// Whether an API key is configured (value never shown).
    pub key_present: bool,
}

/// Endpoint validation: parseable URL; `https`, or `http` on a
/// loopback host only. The endpoint is operator-configured trust,
/// but a plain-HTTP egress carrying a bearer key or page content
/// to a non-loopback host is refused at load.
fn validate_endpoint(base: &str) -> Result<(), LlmError> {
    let url = reqwest::Url::parse(base)
        .map_err(|_| LlmError::InvalidConfig(format!("base_url '{base}' is not a valid URL")))?;
    match url.scheme() {
        "https" => Ok(()),
        "http" => {
            if is_loopback_host(url.host_str().unwrap_or("")) {
                Ok(())
            } else {
                Err(LlmError::InvalidConfig(
                    "base_url http is allowed only on loopback; use https".to_string(),
                ))
            }
        }
        other => Err(LlmError::InvalidConfig(format!(
            "base_url scheme '{other}' is not https (or loopback http)"
        ))),
    }
}

/// Loopback host check: `localhost` (and `*.localhost`), or an IP
/// literal in the loopback ranges.
fn is_loopback_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") {
        return true;
    }
    host.parse::<IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.trim().is_empty())
}

/// Parse the `[llm]` section (and flat `llm.<key>` lines) of a
/// `nyx.toml`-style document. Deliberately a small line parser,
/// not a TOML dependency: Nyx's config file convention is flat
/// `key = value`, and only the documented keys are read.
pub fn parse_llm_file_section(text: &str) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut in_llm = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_llm = line == "[llm]";
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim().trim_matches('"').trim_matches('\'');
        let flat_key = key.strip_prefix("llm.");
        if in_llm {
            out.insert(key.to_string(), value.to_string());
        } else if let Some(rest) = flat_key {
            out.insert(rest.trim().to_string(), value.to_string());
        }
    }
    out
}

/// Resolve config from an optional file text plus an env getter
/// (env wins). Pure: callers inject both sources for tests.
pub fn resolve(file_text: Option<&str>, env: &dyn Fn(&str) -> Option<String>) -> LlmConfig {
    let file = file_text.map(parse_llm_file_section).unwrap_or_default();
    let pick = |key: &str, env_name: &str| -> Option<String> {
        non_empty(env(env_name)).or_else(|| non_empty(file.get(key).cloned()))
    };
    let parse_secs = |raw: Option<String>| raw.and_then(|v| v.trim().parse::<u64>().ok());
    LlmConfig {
        provider: pick("provider", "NYX_LLM_PROVIDER"),
        base_url: pick("base_url", "NYX_LLM_BASE_URL"),
        model: pick("model", "NYX_LLM_MODEL"),
        api_key: pick("api_key", "NYX_LLM_API_KEY"),
        timeout_secs: parse_secs(pick("timeout_secs", "NYX_LLM_TIMEOUT_SECS")),
        connect_timeout_secs: parse_secs(pick(
            "connect_timeout_secs",
            "NYX_LLM_CONNECT_TIMEOUT_SECS",
        )),
    }
}

/// Resolve from the process environment and the operator config
/// file (`$NYX_CONFIG_FILE`, else `~/.nyx/nyx.toml`, else
/// `.nyx/nyx.toml`). A missing/unreadable file is simply absent —
/// unconfigured is an honest state, not an error.
pub fn resolve_from_env_and_file() -> LlmConfig {
    let path = std::env::var_os("NYX_CONFIG_FILE")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".nyx/nyx.toml"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from(".nyx/nyx.toml"));
    let text = std::fs::read_to_string(&path).ok();
    resolve(text.as_deref(), &|name| std::env::var(name).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_from(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn env_overrides_file_and_file_fills_gaps() {
        let file = "[llm]\nprovider = \"ollama\"\nbase_url = \"http://127.0.0.1:11434\"\nmodel = \"file-model\"\napi_key = \"file-key\"\n";
        let cfg = resolve(
            Some(file),
            &env_from(&[
                ("NYX_LLM_MODEL", "env-model"),
                ("NYX_LLM_API_KEY", "env-key"),
            ]),
        );
        assert_eq!(cfg.provider.as_deref(), Some("ollama"));
        assert_eq!(cfg.model.as_deref(), Some("env-model"));
        assert_eq!(cfg.api_key.as_deref(), Some("env-key"));
        assert!(cfg.is_configured());
        cfg.validate().expect("loopback http ollama validates");
    }

    #[test]
    fn flat_llm_keys_are_accepted() {
        let file = "llm.provider = openai-compat\nllm.base_url = https://gw.example.test\nllm.model = m1\n";
        let cfg = resolve(Some(file), &env_from(&[]));
        assert!(cfg.is_configured());
        cfg.validate().expect("https gateway validates");
    }

    #[test]
    fn http_off_loopback_is_refused_at_load() {
        let cfg = resolve(
            None,
            &env_from(&[
                ("NYX_LLM_PROVIDER", "openai-compat"),
                ("NYX_LLM_BASE_URL", "http://api.example.test/v1"),
                ("NYX_LLM_MODEL", "m"),
            ]),
        );
        let err = cfg.validate().expect_err("plain http off-loopback");
        assert_eq!(err.kind(), "invalid_config", "{err}");
    }

    #[test]
    fn unknown_provider_is_typed_at_load() {
        let cfg = resolve(
            None,
            &env_from(&[
                ("NYX_LLM_PROVIDER", "carrier-pigeon"),
                ("NYX_LLM_BASE_URL", "https://api.example.test"),
                ("NYX_LLM_MODEL", "m"),
            ]),
        );
        let err = cfg.validate().expect_err("unknown provider");
        assert_eq!(err.kind(), "unknown_provider", "{err}");
    }

    #[test]
    fn missing_pieces_are_unconfigured_not_errors() {
        let cfg = resolve(None, &env_from(&[]));
        assert!(!cfg.is_configured());
        let desc = cfg.describe();
        assert!(!desc.configured && !desc.key_present);
    }

    #[test]
    fn describe_never_carries_the_key() {
        let cfg = resolve(
            None,
            &env_from(&[
                ("NYX_LLM_PROVIDER", "openai-compat"),
                ("NYX_LLM_BASE_URL", "https://user:pass@api.example.test/v1"),
                ("NYX_LLM_MODEL", "m"),
                ("NYX_LLM_API_KEY", "sk-super-secret"),
            ]),
        );
        let desc = cfg.describe();
        let rendered = serde_json::to_string(&desc).expect("serialize description");
        assert!(!rendered.contains("sk-super-secret"), "{rendered}");
        assert!(!rendered.contains("pass"), "{rendered}");
        assert!(desc.key_present);
        assert_eq!(
            desc.endpoint_host.as_deref(),
            Some("https://api.example.test")
        );
    }

    #[test]
    fn timeout_ceilings_are_enforced() {
        let mut cfg = resolve(
            None,
            &env_from(&[
                ("NYX_LLM_PROVIDER", "ollama"),
                ("NYX_LLM_BASE_URL", "http://localhost:11434"),
                ("NYX_LLM_MODEL", "m"),
                ("NYX_LLM_TIMEOUT_SECS", "99999"),
            ]),
        );
        assert_eq!(
            cfg.validate().expect_err("ceiling").kind(),
            "invalid_config"
        );
        cfg.timeout_secs = Some(60);
        cfg.connect_timeout_secs = Some(0);
        assert_eq!(cfg.validate().expect_err("zero").kind(), "invalid_config");
    }
}
