//! `nyx-vault` contract tests (Phase 3 Batch 2, Item 2): seal/unseal
//! roundtrip, origin-bound leases, wrong-passphrase/tamper
//! indistinguishability, locked denials, KDF-parameter upgrade on
//! rotate, sealed-bytes-only at rest (dumped rows carry no
//! plaintext), owner-only management, and sealed profile state.

use std::path::PathBuf;
use std::sync::Arc;

use nyx_iface::{Budget, Principal, PrincipalKind};
use nyx_store::{AnyStore, SqliteStore, StateStore, VaultStore};
use nyx_vault::{CredentialProvider, KdfParams, VaultError, VaultService};

const T0: i64 = 1_788_000_000;
const SENTINEL: &str = "SENTINEL-SECRET-99";
// C1 (Batch 3): headers below the adopted floors (64 MiB / t=3 /
// p=2) are rejected on read and cannot be written at all, so the
// test fixtures run at the adopted profile itself.
const FAST: KdfParams = KdfParams {
    m_cost_kib: 65_536,
    t_cost: 3,
    p_lanes: 2,
};

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "nyx-vault-test-{tag}-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn owner() -> Principal {
    Principal {
        id: "owner".to_string(),
        name: "owner".to_string(),
        kind: PrincipalKind::Owner,
        scopes: vec![],
        budget: Budget::default(),
        created_at: T0.to_string(),
        revoked: false,
    }
}

fn agent() -> Principal {
    Principal {
        id: "prn_agent".to_string(),
        name: "agent".to_string(),
        kind: PrincipalKind::Agent,
        scopes: vec!["session".to_string(), "credential:use".to_string()],
        budget: Budget::default(),
        created_at: T0.to_string(),
        revoked: false,
    }
}

async fn harness(tag: &str) -> (Arc<VaultService<AnyStore>>, Arc<AnyStore>, PathBuf) {
    let db = temp_db(tag);
    let store = Arc::new(AnyStore::Sqlite(SqliteStore::connect(&db).await.unwrap()));
    store.init_schema().await.unwrap();
    let service = Arc::new(VaultService::new(Arc::clone(&store)));
    (service, store, db)
}

#[tokio::test]
async fn seal_unseal_roundtrip_and_describe_only() {
    let (svc, store, db) = harness("roundtrip").await;
    svc.initialise("correct horse battery staple", FAST, T0)
        .await
        .unwrap();
    let describe = svc
        .set_secret(
            &owner(),
            "shop-admin",
            "password",
            SENTINEL,
            &["https://shop.example.test".to_string()],
            T0,
        )
        .await
        .unwrap();
    // Describe carries reference + fingerprint only — never the value.
    let describe_json = serde_json::to_string(&describe).unwrap();
    assert!(
        !describe_json.contains(SENTINEL),
        "describe must not leak the secret: {describe_json}"
    );
    assert_eq!(describe.fingerprint.len(), 64);
    // Lease on the bound origin materialises the value in host memory.
    let lease = svc
        .lease_credential("shop-admin", "password", "https://shop.example.test", T0)
        .await
        .unwrap();
    assert_eq!(lease.value.as_str(), SENTINEL);
    assert_eq!(lease.fingerprint, describe.fingerprint);
    assert!(lease.expires_at > T0);
    // Unbound origin and unknown ref deny typed, without the value.
    let wrong = svc
        .lease_credential("shop-admin", "password", "https://evil.example.test", T0)
        .await;
    assert!(
        matches!(wrong, Err(VaultError::OriginMismatch)),
        "{wrong:?}"
    );
    let missing = svc
        .lease_credential("nope", "password", "https://shop.example.test", T0)
        .await;
    assert!(matches!(missing, Err(VaultError::NotFound)), "{missing:?}");
    // Sealed bytes only at rest: the stored row contains no plaintext.
    let row = store
        .get_vault_secret("shop-admin", "password")
        .await
        .unwrap()
        .expect("secret row");
    assert!(
        !row.sealed
            .windows(SENTINEL.len())
            .any(|w| w == SENTINEL.as_bytes()),
        "sealed row must not contain the plaintext sentinel"
    );
    assert_eq!(row.fingerprint, describe.fingerprint);
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

#[tokio::test]
async fn wrong_passphrase_and_tamper_are_indistinguishable() {
    let (svc, store, db) = harness("tamper").await;
    svc.initialise("right-passphrase", FAST, T0).await.unwrap();
    svc.set_secret(
        &owner(),
        "bank",
        "pin",
        SENTINEL,
        &["https://bank.example.test".to_string()],
        T0,
    )
    .await
    .unwrap();
    svc.lock();
    // Wrong passphrase: typed SealedOpenFailed.
    let wrong = svc.unlock("wrong-passphrase").await;
    assert!(
        matches!(wrong, Err(VaultError::SealedOpenFailed)),
        "{wrong:?}"
    );
    // Right passphrase works.
    svc.unlock("right-passphrase").await.unwrap();
    // Tamper with the sealed bytes at rest (flip the last byte).
    let mut row = store
        .get_vault_secret("bank", "pin")
        .await
        .unwrap()
        .expect("row");
    let last = row.sealed.len() - 1;
    row.sealed[last] ^= 0xff;
    store.put_vault_secret(&row).await.unwrap();
    let tampered = svc
        .lease_credential("bank", "pin", "https://bank.example.test", T0)
        .await;
    // Same variant and same message as the wrong-passphrase failure:
    // the caller cannot distinguish tamper from a bad passphrase.
    match (&wrong, &tampered) {
        (Err(a), Err(b)) => {
            assert!(matches!(b, VaultError::SealedOpenFailed), "{tampered:?}");
            assert_eq!(a.to_string(), b.to_string());
            assert_eq!(a.code(), b.code());
            assert!(!b.to_string().contains(SENTINEL));
        }
        _ => panic!("both must fail closed"),
    }
    // Tampered wrapped master key also fails the same way at unlock.
    let (svc2, store2, db2) = harness("tamper-header").await;
    svc2.initialise("right-passphrase", FAST, T0).await.unwrap();
    svc2.lock();
    let mut header = store2.get_vault_header().await.unwrap().expect("header");
    // Flip one hex digit inside the wrapped key region.
    let idx = header.rfind("\"wrapped_master_hex\":\"").unwrap() + 24;
    let orig = header.as_bytes()[idx];
    let flipped = if orig == b'0' { '1' } else { '0' };
    header.replace_range(idx..idx + 1, &flipped.to_string());
    store2.put_vault_header(&header, T0).await.unwrap();
    let tampered_header = svc2.unlock("right-passphrase").await;
    assert!(
        matches!(tampered_header, Err(VaultError::SealedOpenFailed)),
        "{tampered_header:?}"
    );
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
    let _ = std::fs::remove_dir_all(db2.parent().unwrap());
}

#[tokio::test]
async fn locked_vault_denies_typed() {
    let (svc, _store, db) = harness("locked").await;
    // Not initialised: lease denies (locked-class), set denies locked.
    let err = svc
        .lease_credential("a", "k", "https://o.example.test", T0)
        .await;
    assert!(matches!(err, Err(VaultError::Locked)), "{err:?}");
    svc.initialise("pw", FAST, T0).await.unwrap();
    svc.set_secret(
        &owner(),
        "a",
        "k",
        SENTINEL,
        &["https://o.example.test".to_string()],
        T0,
    )
    .await
    .unwrap();
    svc.lock();
    assert!(!svc.is_unlocked());
    let err = svc
        .lease_credential("a", "k", "https://o.example.test", T0)
        .await;
    assert!(matches!(err, Err(VaultError::Locked)), "{err:?}");
    let err = svc
        .set_secret(
            &owner(),
            "a",
            "k2",
            SENTINEL,
            &["https://o.example.test".to_string()],
            T0,
        )
        .await;
    assert!(matches!(err, Err(VaultError::Locked)), "{err:?}");
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

#[tokio::test]
async fn kdf_params_upgrade_on_rotate() {
    let (svc, _store, db) = harness("rotate").await;
    svc.initialise("old-passphrase", FAST, T0).await.unwrap();
    svc.set_secret(
        &owner(),
        "mail",
        "password",
        SENTINEL,
        &["https://mail.example.test".to_string()],
        T0,
    )
    .await
    .unwrap();
    let upgraded = KdfParams {
        m_cost_kib: 131_072,
        t_cost: 4,
        p_lanes: 4,
    };
    svc.rotate_passphrase(&owner(), "new-passphrase", upgraded, T0 + 10)
        .await
        .unwrap();
    // Header now records the upgraded parameters.
    assert_eq!(svc.header_kdf_params().await.unwrap(), Some(upgraded));
    svc.lock();
    // Old passphrase is dead; new passphrase opens the same records.
    assert!(matches!(
        svc.unlock("old-passphrase").await,
        Err(VaultError::SealedOpenFailed)
    ));
    svc.unlock("new-passphrase").await.unwrap();
    let lease = svc
        .lease_credential("mail", "password", "https://mail.example.test", T0)
        .await
        .unwrap();
    assert_eq!(lease.value.as_str(), SENTINEL);
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

#[tokio::test]
async fn agent_principals_cannot_manage_vault() {
    let (svc, _store, db) = harness("agentmgmt").await;
    svc.initialise("pw", FAST, T0).await.unwrap();
    let err = svc
        .set_secret(
            &agent(),
            "a",
            "k",
            SENTINEL,
            &["https://o.example.test".to_string()],
            T0,
        )
        .await;
    assert!(
        matches!(err, Err(VaultError::PermissionDenied(_))),
        "{err:?}"
    );
    let err = svc.delete_secret(&agent(), "a", "k").await;
    assert!(matches!(err, Err(VaultError::PermissionDenied(_))));
    let err = svc.rotate_passphrase(&agent(), "x", FAST, T0).await;
    assert!(matches!(err, Err(VaultError::PermissionDenied(_))));
    let err = svc.create_profile(&agent(), "p", false, false, T0).await;
    assert!(matches!(err, Err(VaultError::PermissionDenied(_))));
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

#[tokio::test]
async fn profile_state_sealed_roundtrip() {
    let (svc, store, db) = harness("profile").await;
    svc.initialise("pw", FAST, T0).await.unwrap();
    let profile = svc
        .create_profile(&owner(), "shop-admin", true, false, T0)
        .await
        .unwrap();
    assert!(profile.credentialed);
    assert!(!profile.experimental_indexeddb);
    // Nothing saved yet.
    assert_eq!(svc.load_profile_state(&profile.id).await.unwrap(), None);
    let state = br#"{"cookies":[{"name":"session","value":"SENTINEL-COOKIE-7"}],"local_storage":[{"origin":"https://shop.example.test","key":"cart","value":"3 items"}]}"#;
    let version = svc
        .save_profile_state(&profile.id, state, T0)
        .await
        .unwrap();
    assert_eq!(version, 1);
    // At rest: sealed bytes only (row dump carries no plaintext state).
    let row = store
        .get_profile(&profile.id)
        .await
        .unwrap()
        .expect("profile row");
    let sealed = row.sealed_state.expect("sealed state");
    assert!(
        !sealed.windows(9).any(|w| w == b"SENTINEL-"),
        "sealed profile state must not contain plaintext cookie material"
    );
    // Roundtrip through the lease surface.
    let loaded = svc
        .load_profile_state(&profile.id)
        .await
        .unwrap()
        .expect("state");
    assert_eq!(loaded, state);
    // Mount ACL: owner passes, ungranted agent denied, granted passes.
    assert!(svc.allows_mount(&profile.id, &owner()).await.unwrap());
    assert!(!svc.allows_mount(&profile.id, &agent()).await.unwrap());
    svc.grant_profile(&owner(), &profile.id, &agent().id)
        .await
        .unwrap();
    assert!(svc.allows_mount(&profile.id, &agent()).await.unwrap());
    // A profile sealed state cannot be transplanted to another profile
    // (AAD binds the profile id): copy sealed bytes across rows and
    // the load fails closed with the indistinguishable error.
    let other = svc
        .create_profile(&owner(), "other", false, false, T0)
        .await
        .unwrap();
    let mut other_row = store.get_profile(&other.id).await.unwrap().unwrap();
    other_row.sealed_state = Some(sealed);
    // Write via a fresh profile save slot is not possible (save seals);
    // use the store directly to plant the transplanted blob.
    store
        .put_profile_state(&other.id, &other_row.sealed_state.unwrap(), T0)
        .await
        .unwrap();
    // put_profile_state stores bytes verbatim (sealed input), so the
    // planted blob is exactly the first profile's ciphertext.
    let planted = svc.load_profile_state(&other.id).await;
    assert!(
        matches!(planted, Err(VaultError::SealedOpenFailed)),
        "{planted:?}"
    );
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

/// C1 (Batch 3 entry condition, security B2-01): the vault header
/// lives in attacker-writable storage, so its KDF parameters are
/// validated on every read — below the adopted floor is a
/// downgrade reject, above the ceiling is a DoS reject, an unknown
/// `algo` is a typed reject, and a legitimate header still opens.
/// Below-floor parameters also cannot be written at all
/// (`initialise`/`rotate` refuse them).
#[tokio::test]
async fn kdf_header_floors_reject_downgrade_inflation_and_unknown_algo() {
    let (svc, store, db) = harness("kdf-floors").await;
    svc.initialise("right-passphrase", FAST, T0).await.unwrap();
    svc.lock();
    // Legitimate header (adopted profile) opens.
    svc.unlock("right-passphrase").await.unwrap();
    svc.lock();
    let original = store.get_vault_header().await.unwrap().expect("header");
    let assert_invalid = |res: Result<(), VaultError>, what: &str| {
        assert!(
            matches!(res, Err(VaultError::InvalidHeader(_))),
            "{what}: {res:?}"
        );
    };
    // Downgrade: weaken memory cost far below the floor.
    let downgraded = original.replace(
        &format!("\"m_cost_kib\":{}", FAST.m_cost_kib),
        "\"m_cost_kib\":8192",
    );
    assert_ne!(downgraded, original);
    store.put_vault_header(&downgraded, T0).await.unwrap();
    assert_invalid(
        svc.unlock("right-passphrase").await,
        "below-floor m_cost must be a typed reject",
    );
    assert!(!svc.is_unlocked());
    // Downgrade on the other dimensions too (t=1, p=1).
    let downgraded_t = original
        .replace(&format!("\"t_cost\":{}", FAST.t_cost), "\"t_cost\":1")
        .replace(&format!("\"p_lanes\":{}", FAST.p_lanes), "\"p_lanes\":1");
    store.put_vault_header(&downgraded_t, T0).await.unwrap();
    assert_invalid(
        svc.unlock("right-passphrase").await,
        "below-floor t_cost/p_lanes must be a typed reject",
    );
    // Inflation: multi-GiB memory cost is a DoS shape, rejected
    // before any derivation is attempted.
    let inflated = original.replace(
        &format!("\"m_cost_kib\":{}", FAST.m_cost_kib),
        "\"m_cost_kib\":4194304",
    );
    store.put_vault_header(&inflated, T0).await.unwrap();
    assert_invalid(
        svc.unlock("right-passphrase").await,
        "above-ceiling m_cost must be a typed reject",
    );
    // Unknown algorithm id: pinned, never negotiated.
    let wrong_algo = original.replace("\"algo\":\"argon2id\"", "\"algo\":\"argon2i\"");
    assert_ne!(wrong_algo, original);
    store.put_vault_header(&wrong_algo, T0).await.unwrap();
    assert_invalid(
        svc.unlock("right-passphrase").await,
        "unknown KDF algo must be a typed reject",
    );
    // Restored legitimate header opens again.
    store.put_vault_header(&original, T0).await.unwrap();
    svc.unlock("right-passphrase").await.unwrap();
    assert!(svc.is_unlocked());
    // Rotation cannot write below-floor parameters either, and the
    // header is left exactly as it was.
    let weak = KdfParams {
        m_cost_kib: 8192,
        t_cost: 1,
        p_lanes: 1,
    };
    let rotate = svc
        .rotate_passphrase(&owner(), "new-passphrase", weak, T0)
        .await;
    assert!(
        matches!(rotate, Err(VaultError::InvalidRequest(_))),
        "rotate below the floor must refuse"
    );
    assert_eq!(
        store.get_vault_header().await.unwrap().expect("header"),
        original,
        "refused rotation must not touch the header"
    );
    let _ = std::fs::remove_dir_all(db.parent().unwrap());

    // Initialise with below-floor parameters refuses and writes
    // no header at all.
    let (svc2, store2, db2) = harness("kdf-floors-init").await;
    let init = svc2.initialise("pw", weak, T0).await;
    assert!(
        matches!(init, Err(VaultError::InvalidRequest(_))),
        "{init:?}"
    );
    assert!(store2.get_vault_header().await.unwrap().is_none());
    let _ = std::fs::remove_dir_all(db2.parent().unwrap());
}
