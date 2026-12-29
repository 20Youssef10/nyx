//! Phase 3 Batch 0 R4: DB audit-append failures must be visible.
//!
//! A failing audit sink is injected by wrapping a real store and
//! rejecting `append_audit`.Every failure path through
//! `PrincipalService` must count and log the loss — never swallow
//! it silently, on either the propagating (`audit`) or the
//! best-effort (`audit_best_effort`) surface.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use nyx_auth::PrincipalService;
use nyx_store::{
    AuditRecord, AuthStore, LlmUsageRecordRow, PrincipalRecord, Store, StoreError, UsageRecord,
};

const T0: i64 = 1_782_000_000;

/// AuthStore delegating to a real SQLite store, except audit appends
/// fail while `fail_audit` is set (the injected distressed DB).
struct FailingAuditStore {
    inner: Store,
    fail_audit: AtomicBool,
}

#[async_trait::async_trait]
impl AuthStore for FailingAuditStore {
    async fn create_principal(&self, rec: &PrincipalRecord) -> Result<(), StoreError> {
        self.inner.create_principal(rec).await
    }
    async fn get_principal(&self, id: &str) -> Result<Option<PrincipalRecord>, StoreError> {
        self.inner.get_principal(id).await
    }
    async fn get_principal_by_name(
        &self,
        name: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError> {
        self.inner.get_principal_by_name(name).await
    }
    async fn list_principals(&self) -> Result<Vec<PrincipalRecord>, StoreError> {
        self.inner.list_principals().await
    }
    async fn find_principal_by_key_lookup(
        &self,
        lookup_hash: &str,
    ) -> Result<Option<PrincipalRecord>, StoreError> {
        self.inner.find_principal_by_key_lookup(lookup_hash).await
    }
    async fn revoke_principal(&self, id: &str, now: i64) -> Result<bool, StoreError> {
        self.inner.revoke_principal(id, now).await
    }
    async fn append_audit(
        &self,
        principal_id: &str,
        action: &str,
        target: &str,
        decision: &str,
        detail_json: &str,
        now: i64,
    ) -> Result<i64, StoreError> {
        if self.fail_audit.load(Ordering::Relaxed) {
            return Err(StoreError::Busy);
        }
        self.inner
            .append_audit(principal_id, action, target, decision, detail_json, now)
            .await
    }
    async fn list_audit(&self, limit: usize) -> Result<Vec<AuditRecord>, StoreError> {
        self.inner.list_audit(limit).await
    }
    async fn increment_usage(
        &self,
        principal_id: &str,
        day: &str,
        pages: i64,
        requests: i64,
    ) -> Result<(), StoreError> {
        self.inner
            .increment_usage(principal_id, day, pages, requests)
            .await
    }
    async fn get_usage(&self, principal_id: &str, day: &str) -> Result<UsageRecord, StoreError> {
        self.inner.get_usage(principal_id, day).await
    }
    async fn try_reserve_usage(
        &self,
        principal_id: &str,
        day: &str,
        pages: i64,
        requests: i64,
        max_pages: Option<i64>,
        max_requests: Option<i64>,
    ) -> Result<bool, StoreError> {
        self.inner
            .try_reserve_usage(principal_id, day, pages, requests, max_pages, max_requests)
            .await
    }
    async fn try_reserve_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls: i64,
        tokens: i64,
        max_calls: Option<i64>,
        max_tokens: Option<i64>,
    ) -> Result<bool, StoreError> {
        self.inner
            .try_reserve_llm_usage(principal_id, day, calls, tokens, max_calls, max_tokens)
            .await
    }
    async fn adjust_llm_usage(
        &self,
        principal_id: &str,
        day: &str,
        calls_delta: i64,
        tokens_delta: i64,
    ) -> Result<(), StoreError> {
        self.inner
            .adjust_llm_usage(principal_id, day, calls_delta, tokens_delta)
            .await
    }
    async fn record_llm_usage(&self, rec: &LlmUsageRecordRow) -> Result<i64, StoreError> {
        self.inner.record_llm_usage(rec).await
    }
    async fn list_llm_usage(
        &self,
        principal_id: &str,
        limit: usize,
    ) -> Result<Vec<LlmUsageRecordRow>, StoreError> {
        self.inner.list_llm_usage(principal_id, limit).await
    }
}

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "nyx-audit-vis-{tag}-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

#[tokio::test]
async fn audit_append_failures_are_counted_never_silent() {
    let db = temp_db("fail");
    let inner = Store::connect(&db).await.unwrap();
    inner.init_schema().await.unwrap();
    let wrapper = Arc::new(FailingAuditStore {
        inner,
        fail_audit: AtomicBool::new(true),
    });
    let svc = PrincipalService::new(Arc::clone(&wrapper) as Arc<dyn AuthStore>);

    // Propagating path: error surfaces AND the counter moves.
    let err = svc
        .audit("prn_x", "authn.success", "mcp.stdio", "allow", "{}", T0)
        .await;
    assert!(err.is_err(), "append failure must propagate from audit()");
    assert_eq!(svc.audit_failure_count(), 1, "failure counted on audit()");

    // Best-effort path: caller proceeds, but the loss is counted.
    svc.audit_best_effort("prn_x", "authz.scope_deny", "tool", "deny", "{}", T0)
        .await;
    assert_eq!(
        svc.audit_failure_count(),
        2,
        "failure counted on audit_best_effort()"
    );

    // Healthy sink again: successes record and do not move the counter.
    wrapper.fail_audit.store(false, Ordering::Relaxed);
    let id = svc
        .audit("prn_x", "authn.success", "mcp.stdio", "allow", "{}", T0)
        .await
        .expect("healthy audit append succeeds");
    assert!(id > 0);
    assert_eq!(svc.audit_failure_count(), 2, "no phantom failures");
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}
