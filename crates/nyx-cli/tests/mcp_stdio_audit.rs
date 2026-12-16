//! Phase 3 Batch 0 R4: stdio startup authentication is audited.
//!
//! `nyx mcp` principal resolution (success and failure) must land
//! `authn.success` / `authn.failure` audit rows (target `mcp.stdio`),
//! matching the HTTP bearer path — the Phase 2 residual was that
//! stdio resolution emitted nothing.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use nyx_auth::PrincipalService;
use nyx_iface::{Budget, CreatePrincipalRequest, PrincipalKind};
use nyx_store::Store;

const T0: i64 = 1_782_000_000;

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "nyx-stdio-audit-{tag}-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup(db: &Path) {
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

#[tokio::test]
async fn stdio_principal_resolution_success_and_failure_are_audited() {
    let db = temp_db("stdio");
    let store = Arc::new(Store::connect(&db).await.unwrap());
    store.init_schema().await.unwrap();
    let auth = PrincipalService::new(Arc::clone(&store));
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    auth.create_principal(
        &CreatePrincipalRequest {
            name: "stdio-agent".into(),
            kind: PrincipalKind::Agent,
            scopes: vec!["job".into()],
            budget: Budget::default(),
        },
        &owner,
        T0,
    )
    .await
    .unwrap();

    // Success: provisioned agent resolves and is audited.
    let principal = nyx_cli::mcp_principal(&db, Some("stdio-agent"), false)
        .await
        .expect("provisioned agent resolves");
    let rows = store.list_audit(50).await.unwrap();
    assert!(
        rows.iter().any(|r| r.action == "authn.success"
            && r.target == "mcp.stdio"
            && r.principal_id == principal.id),
        "stdio startup success audited: {rows:?}"
    );

    // Failure: unknown agent is rejected and audited as unresolved.
    let err = nyx_cli::mcp_principal(&db, Some("ghost-agent"), false).await;
    assert!(err.is_err(), "unknown agent must not resolve");
    let rows = store.list_audit(50).await.unwrap();
    assert!(
        rows.iter().any(|r| r.action == "authn.failure"
            && r.target == "mcp.stdio"
            && r.principal_id == "unresolved"
            && r.detail_json.contains("ghost-agent")),
        "stdio startup failure audited: {rows:?}"
    );

    // Failure: neither --agent nor --as-owner is audited too.
    let err = nyx_cli::mcp_principal(&db, None, false).await;
    assert!(err.is_err(), "missing agent must not resolve");
    let rows = store.list_audit(50).await.unwrap();
    assert!(
        rows.iter()
            .any(|r| r.action == "authn.failure" && r.detail_json.contains("missing_agent")),
        "missing-agent failure audited: {rows:?}"
    );
    cleanup(&db);
}
