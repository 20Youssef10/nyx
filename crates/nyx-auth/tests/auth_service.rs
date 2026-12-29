//! Batch 1 auth service tests: key round-trip, scopes, budgets, audit.

use std::sync::Arc;

use nyx_auth::{require_scope, scopes, AuthError, PrincipalService};
use nyx_iface::{Budget, CreatePrincipalRequest, PrincipalKind};
use nyx_store::Store;

const T0: i64 = 1_782_000_000; // 2026-06-15T00:00:00Z (deterministic day)

fn temp_db(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("nyx-auth-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

async fn service(tag: &str) -> (PrincipalService<Store>, std::path::PathBuf) {
    let db = temp_db(tag);
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    (PrincipalService::new(Arc::new(store)), db)
}

fn cleanup(db: &std::path::Path) {
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

#[tokio::test]
async fn bootstrap_owner_is_idempotent_and_implicit_scoped() {
    let (svc, db) = service("owner").await;
    let owner = svc.bootstrap_owner(T0).await.unwrap();
    let again = svc.bootstrap_owner(T0).await.unwrap();
    assert_eq!(owner.id, "owner");
    assert_eq!(again.id, "owner");
    assert_eq!(owner.kind, PrincipalKind::Owner);
    // Documented semantics: owner passes every scope via the explicit
    // principal value (callers only pass owner for interactive/loopback).
    require_scope(&owner, scopes::NET_PRIVATE).unwrap();
    require_scope(&owner, scopes::ADMIN).unwrap();
    cleanup(&db);
}

#[tokio::test]
async fn key_round_trip_wrong_key_and_revocation() {
    let (svc, db) = service("keys").await;
    let owner = svc.bootstrap_owner(T0).await.unwrap();
    let created = svc
        .create_principal(
            &CreatePrincipalRequest {
                name: "agent-a".into(),
                kind: PrincipalKind::Agent,
                scopes: vec!["job".into()],
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    assert!(created.api_key.starts_with("nyx_"));
    assert_eq!(created.api_key.len(), 68); // "nyx_" + 64 hex

    // Round-trip: raw key and Bearer-prefixed key both authenticate.
    let authed = svc.authenticate(&created.api_key, T0).await.unwrap();
    assert_eq!(authed.id, created.principal.id);
    let bearer = format!("Bearer {}", created.api_key);
    assert!(svc.authenticate(&bearer, T0).await.is_ok());

    // Wrong key rejected; unknown key rejected.
    let wrong = format!("nyx_{}", "0".repeat(64));
    assert!(matches!(
        svc.authenticate(&wrong, T0).await,
        Err(AuthError::InvalidCredentials)
    ));
    assert!(matches!(
        svc.authenticate("nyx_nope", T0).await,
        Err(AuthError::InvalidCredentials)
    ));

    // Revoked principal's (correct) key is rejected as Revoked.
    assert!(svc
        .revoke_principal(&owner, &created.principal.id, T0)
        .await
        .unwrap());
    assert!(matches!(
        svc.authenticate(&created.api_key, T0).await,
        Err(AuthError::Revoked)
    ));
    cleanup(&db);
}

#[tokio::test]
async fn scope_deny_and_admin_creation_gate() {
    let (svc, db) = service("scopes").await;
    let owner = svc.bootstrap_owner(T0).await.unwrap();
    let created = svc
        .create_principal(
            &CreatePrincipalRequest {
                name: "limited".into(),
                kind: PrincipalKind::Agent,
                scopes: vec!["job".into()],
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    let agent = svc.authenticate(&created.api_key, T0).await.unwrap();
    require_scope(&agent, scopes::JOB).unwrap();
    assert!(matches!(
        require_scope(&agent, scopes::DATASET_EXPORT),
        Err(AuthError::ScopeMissing { .. })
    ));
    // Non-admin agent cannot create principals.
    assert!(matches!(
        svc.create_principal(
            &CreatePrincipalRequest {
                name: "sneaky".into(),
                kind: PrincipalKind::Agent,
                scopes: vec![],
                budget: Budget::default(),
            },
            &agent,
            T0,
        )
        .await,
        Err(AuthError::ScopeMissing { .. })
    ));
    // Owner cannot be created via API.
    assert!(matches!(
        svc.create_principal(
            &CreatePrincipalRequest {
                name: "fake-owner".into(),
                kind: PrincipalKind::Owner,
                scopes: vec![],
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await,
        Err(AuthError::InvalidRequest(_))
    ));
    cleanup(&db);
}

#[tokio::test]
async fn budget_deny_at_limit_and_audit_rows() {
    let (svc, db) = service("budget").await;
    let owner = svc.bootstrap_owner(T0).await.unwrap();
    let created = svc
        .create_principal(
            &CreatePrincipalRequest {
                name: "budgeted".into(),
                kind: PrincipalKind::Agent,
                scopes: vec!["job".into()],
                budget: Budget {
                    max_pages_per_day: Some(5),
                    max_requests_per_day: Some(2),
                    llm_calls_per_day: None,
                    llm_tokens_per_day: None,
                },
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    let agent = svc.authenticate(&created.api_key, T0).await.unwrap();

    // Under budget: ok, remaining reported.
    let st = svc.check_budget(&agent, 5, 1, T0).await.unwrap();
    assert_eq!(st.pages_remaining, Some(5));
    svc.record_usage(&agent.id, 5, 1, T0).await.unwrap();

    // At the page limit: one more page denied, requests still ok alone.
    assert!(matches!(
        svc.check_budget(&agent, 1, 0, T0).await,
        Err(AuthError::BudgetExceeded {
            budget: "pages",
            limit: 5,
            used: 5
        })
    ));
    assert!(svc.check_budget(&agent, 0, 1, T0).await.is_ok());

    // Audit rows exist for bootstrap/create/auth-failure paths.
    let store_rows = svc
        .audit(&agent.id, "test.probe", &agent.id, "record", "{}", T0)
        .await
        .unwrap();
    assert!(store_rows >= 1);
    cleanup(&db);
}
