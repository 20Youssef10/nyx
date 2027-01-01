//! `llm:<provider>` extraction egress helper (Batch 4 Item 4):
//! the same discipline as `answer` — `llm:egress` scope audited
//! fail-closed before any network call, atomic pre-flight
//! reservation, settle-to-reported / unreported-floor /
//! failure-release, `llm_usage` ledger row (`llm-extract`), and
//! an `llm_used` audit stamp. The rung itself lives in
//! `nyx-extract` over the injected provider trait object.

use nyx_auth::{require_scope, scopes, AuthError};
use nyx_iface::{LlmUsageSummary, Principal};
use nyx_llm::estimate_tokens;
use nyx_store::{now_unix, LlmUsageRecordRow};

use crate::answer::AnswerError;
use crate::JobService;

/// Pinned max completion tokens per `llm:` extraction attempt.
pub const LLM_EXTRACT_MAX_TOKENS: u32 = 1024;

/// Result of one billed `llm:` extraction.
#[derive(Debug)]
pub struct LlmExtractResult {
    /// Ladder outcome from `nyx-extract` (records carry
    /// `llm:<provider>` + model provenance).
    pub outcome: nyx_extract::ExtractRecordOutcome,
    /// Token accounting summary for the call(s).
    pub usage: LlmUsageSummary,
}

impl<S> JobService<S>
where
    S: nyx_store::StateStore + nyx_store::AuthStore + Clone + Send + Sync + 'static,
{
    /// Run the `llm:` rung for one page under `principal`'s
    /// `llm:egress` scope + LLM budgets. Provider errors surface
    /// as typed [`AnswerError::Provider`] (kind only); schema
    /// failures after the repair round return as the outcome's
    /// `strategy_failed` validation with usage settled.
    pub async fn extract_record_llm(
        &self,
        principal: &Principal,
        html: &str,
        schema: &serde_json::Value,
        now: i64,
    ) -> Result<LlmExtractResult, AnswerError> {
        if let Err(scope_err) = require_scope(principal, scopes::LLM_EGRESS) {
            self.auth
                .audit(
                    &principal.id,
                    "llm.extract",
                    "llm:egress",
                    "deny",
                    &serde_json::json!({"reason": "scope_missing", "scope": "llm:egress"})
                        .to_string(),
                    now,
                )
                .await?;
            return Err(AnswerError::Auth(scope_err));
        }
        let Some(provider) = self.llm_provider() else {
            return Err(AnswerError::Unconfigured(
                "llm extraction needs a configured LLM provider; set llm.provider/base_url/model in nyx.toml or NYX_LLM_* env"
                    .to_string(),
            ));
        };
        // Pre-flight estimate (planning only): page text + schema
        // + one completion allowance.
        let estimated_tokens = estimate_tokens(html)
            + estimate_tokens(&schema.to_string())
            + u64::from(LLM_EXTRACT_MAX_TOKENS);
        if let Err(budget_err) = self
            .auth
            .try_reserve_llm_budget(principal, estimated_tokens as i64, now)
            .await
        {
            let detail = match &budget_err {
                AuthError::BudgetExceeded {
                    budget,
                    limit,
                    used,
                } => serde_json::json!({
                    "reason": "budget_exceeded", "budget": budget,
                    "limit": limit, "used": used,
                })
                .to_string(),
                _ => serde_json::json!({"reason": "budget_exceeded"}).to_string(),
            };
            self.auth
                .audit(
                    &principal.id,
                    "llm.extract",
                    "llm:egress",
                    "deny",
                    &detail,
                    now,
                )
                .await?;
            return Err(AnswerError::Auth(budget_err));
        }
        let done = nyx_extract::extract_record_llm(html, schema, provider.as_ref()).await;
        if let Some(provider_err) = &done.provider_error {
            // P4R-3.9 (Phase 4 Batch 0): when call 1 completed
            // (the repair round is what failed), its usage is
            // settled/recorded exactly — reported totals settle
            // against the reservation, unreported usage keeps
            // the reservation as the floor — and the errored
            // repair call contributes nothing. Only a call-1
            // provider failure (no completed call, `usage: None`)
            // releases the reservation.
            let mut settled_call1 = false;
            if let Some(call1) = &done.usage {
                let reported_total = call1.total_observed().map(|v| v as i64);
                self.auth
                    .settle_llm_budget(&principal.id, estimated_tokens as i64, reported_total, now)
                    .await?;
                self.auth
                    .record_llm_usage(&LlmUsageRecordRow {
                        id: 0,
                        principal_id: principal.id.clone(),
                        op: "llm-extract".to_string(),
                        provider: provider.id().to_string(),
                        model: done.model.clone(),
                        prompt_tokens: call1.prompt_tokens.map(|v| v as i64),
                        completion_tokens: call1.completion_tokens.map(|v| v as i64),
                        total_tokens: reported_total,
                        reported: call1.reported,
                        estimated_tokens: estimated_tokens as i64,
                        created_at: now,
                    })
                    .await?;
                settled_call1 = true;
            } else {
                self.auth
                    .release_llm_budget(&principal.id, estimated_tokens as i64, now)
                    .await?;
            }
            let detail = serde_json::json!({
                "reason": "provider_error", "kind": provider_err.kind(),
                "llm_used": false,
                "settled_call1_usage": settled_call1,
                "calls": done.calls,
            })
            .to_string();
            self.auth
                .audit(&principal.id, "llm.extract", "llm:", "deny", &detail, now)
                .await?;
            return Err(AnswerError::Provider(provider_err.clone()));
        }
        let usage = done.usage.unwrap_or_default();
        let reported_total = usage.total_observed().map(|v| v as i64);
        self.auth
            .settle_llm_budget(&principal.id, estimated_tokens as i64, reported_total, now)
            .await?;
        self.auth
            .record_llm_usage(&LlmUsageRecordRow {
                id: 0,
                principal_id: principal.id.clone(),
                op: "llm-extract".to_string(),
                provider: provider.id().to_string(),
                model: done.model.clone(),
                prompt_tokens: usage.prompt_tokens.map(|v| v as i64),
                completion_tokens: usage.completion_tokens.map(|v| v as i64),
                total_tokens: reported_total,
                reported: usage.reported,
                estimated_tokens: estimated_tokens as i64,
                created_at: now,
            })
            .await?;
        let summary = nyx_llm::usage_summary(&usage, provider.id(), &done.model, estimated_tokens);
        self.auth
            .audit(
                &principal.id,
                "llm.extract",
                "llm:",
                "allow",
                &serde_json::json!({
                    "llm_used": true,
                    "provider": summary.provider,
                    "model": summary.model,
                    "reported": summary.reported,
                    "calls": done.calls,
                })
                .to_string(),
                now,
            )
            .await?;
        Ok(LlmExtractResult {
            outcome: done.outcome,
            usage: summary,
        })
    }

    /// Resolve operator LLM config (`nyx.toml [llm]` +
    /// `NYX_LLM_*` env) into the injected provider, if configured.
    /// Unknown providers / unsafe endpoints are typed errors the
    /// host surfaces at startup; unconfigured is `Ok(false)`.
    pub fn configure_llm_from_operator_config(&mut self) -> Result<bool, nyx_llm::LlmError> {
        let cfg = nyx_llm::config::resolve_from_env_and_file();
        match nyx_llm::provider_from_config(&cfg)? {
            Some(provider) => {
                self.set_llm_provider(Some(provider));
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

/// Convenience clock for surfaces (unix seconds).
pub fn llm_now() -> i64 {
    now_unix()
}
