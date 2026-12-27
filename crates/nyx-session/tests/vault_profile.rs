//! Phase 3 Batch 2 hermetic tests (Item 3/4): credential leases
//! (grant/origin/locked denials), sentinel non-leakage sweep across
//! ActionLog/audit/recording export/dump/store rows, profile
//! mount/save/isolation incl. the CDP hard deny, crash-replay with
//! recorded gaps, and the QA sentinel-fill export test. The
//! pinned-Chromium legs live in `session_contract.rs`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use nyx_auth::PrincipalService;
use nyx_iface::{
    Budget, CookieRecord, CreatePrincipalRequest, CreateSessionRequest, FillValue,
    LocalStorageEntry, Principal, PrincipalKind, SessionActRequest, SessionAction, Target,
};
use nyx_session::script::export_recording_to_script;
use nyx_session::{
    PrincipalAuditSink, SessionConfig, SessionDriver, SessionDriverFactory, SessionError,
    SessionService,
};
use nyx_store::{AnyStore, AuthStore, SessionStore, SqliteStore, StateStore, VaultStore};
use nyx_vault::{CredentialProvider, KdfParams, VaultService};

const T0: i64 = 1_788_000_000;
const SENTINEL: &str = "SENTINEL-SECRET-99";
const FILL_SENTINEL: &str = "SENTINEL-FILL-77";
// C1 (Batch 3): at the adopted KDF floor (64 MiB / t=3 / p=2) —
// below-floor headers are rejected on read and unwritable.
const FAST: KdfParams = KdfParams {
    m_cost_kib: 65_536,
    t_cost: 3,
    p_lanes: 2,
};
const SHOP: &str = "https://shop.example.test";

// ---------------------------------------------------------------------------
// fake driver with observable storage + fills
// ---------------------------------------------------------------------------

#[derive(Default)]
struct FakeInner {
    content: String,
    evaluated: AtomicU64,
    navigated: AtomicU64,
    fills: std::sync::Mutex<Vec<String>>,
    cookies: std::sync::Mutex<Vec<CookieRecord>>,
    local_storage: std::sync::Mutex<Vec<LocalStorageEntry>>,
    current_url: std::sync::Mutex<String>,
    dead: AtomicBool,
}

struct FakeDriver(Arc<FakeInner>);

fn dead_err() -> nyx_render::RenderError {
    nyx_render::RenderError::BrowserGone("fake driver killed".to_string())
}

#[async_trait]
impl SessionDriver for FakeDriver {
    async fn navigate(&mut self, url: &str) -> Result<String, nyx_render::RenderError> {
        if self.0.dead.load(Ordering::SeqCst) {
            return Err(dead_err());
        }
        self.0.navigated.fetch_add(1, Ordering::SeqCst);
        *self.0.current_url.lock().unwrap() = url.to_string();
        Ok(url.to_string())
    }
    async fn current_url(&self) -> Option<String> {
        let url = self.0.current_url.lock().unwrap().clone();
        if url.is_empty() {
            None
        } else {
            Some(url)
        }
    }
    async fn page_content(&mut self) -> Result<String, nyx_render::RenderError> {
        if self.0.dead.load(Ordering::SeqCst) {
            return Err(dead_err());
        }
        Ok(self.0.content.clone())
    }
    async fn dom_dump(&mut self) -> Result<nyx_iface::ElementDump, nyx_render::RenderError> {
        Ok(nyx_iface::ElementDump {
            dump_version: 1,
            navigation_epoch: 1,
            url: self.0.current_url.lock().unwrap().clone(),
            elements: vec![nyx_iface::ElementRef {
                ref_id: "n1".to_string(),
                tag: "input".to_string(),
                role: Some("textbox".to_string()),
                name: Some("pass".to_string()),
                text: None,
                input_type: Some("password".to_string()),
                enabled: true,
                visible: true,
                fingerprint: "deadbeef".to_string(),
            }],
            dump_truncated: false,
        })
    }
    async fn click(
        &mut self,
        _t: &Target,
        _m: nyx_iface::ClickMode,
    ) -> Result<(), nyx_render::RenderError> {
        if self.0.dead.load(Ordering::SeqCst) {
            return Err(dead_err());
        }
        Ok(())
    }
    async fn fill(&mut self, _t: &Target, v: &str) -> Result<(), nyx_render::RenderError> {
        if self.0.dead.load(Ordering::SeqCst) {
            return Err(dead_err());
        }
        self.0.fills.lock().unwrap().push(v.to_string());
        Ok(())
    }
    async fn select(
        &mut self,
        _t: &Target,
        _c: &nyx_iface::SelectChoice,
    ) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn hover(&mut self, _t: &Target) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn scroll(&mut self, _s: &nyx_iface::ScrollSpec) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn press_key(&mut self, _k: &str, _m: &[String]) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn wait_for(
        &mut self,
        _s: &nyx_iface::WaitSpec,
        _t: std::time::Duration,
    ) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn screenshot(
        &mut self,
        _f: bool,
        _fmt: &str,
    ) -> Result<Vec<u8>, nyx_render::RenderError> {
        Ok(vec![0x89, 0x50, 0x4e, 0x47])
    }
    async fn evaluate(
        &mut self,
        _s: &str,
        _t: std::time::Duration,
    ) -> Result<serde_json::Value, nyx_render::RenderError> {
        self.0.evaluated.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!("evaluated"))
    }
    async fn close_driver(&mut self) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    async fn export_storage_state(
        &mut self,
    ) -> Result<nyx_iface::StorageState, nyx_render::RenderError> {
        Ok(nyx_iface::StorageState {
            version: 1,
            cookies: self.0.cookies.lock().unwrap().clone(),
            local_storage: self.0.local_storage.lock().unwrap().clone(),
        })
    }
    async fn import_cookies(
        &mut self,
        cookies: &[CookieRecord],
    ) -> Result<(), nyx_render::RenderError> {
        self.0
            .cookies
            .lock()
            .unwrap()
            .extend(cookies.iter().cloned());
        Ok(())
    }
    async fn import_local_storage(
        &mut self,
        origin: &str,
        entries: &[LocalStorageEntry],
    ) -> Result<(), nyx_render::RenderError> {
        // The service must navigate to the origin first (its gated
        // path); the fake enforces the same contract as the adapter.
        let current = self.0.current_url.lock().unwrap().clone();
        if !current.starts_with(origin) {
            return Err(nyx_render::RenderError::ElementNotFound(format!(
                "localStorage import requires page at {origin}"
            )));
        }
        self.0
            .local_storage
            .lock()
            .unwrap()
            .extend(entries.iter().cloned());
        Ok(())
    }
}

struct FakeFactory {
    drivers: Arc<std::sync::Mutex<Vec<Arc<FakeInner>>>>,
    content: String,
}

#[async_trait]
impl SessionDriverFactory for FakeFactory {
    async fn launch(
        &self,
        _p: &Principal,
        _e: &str,
    ) -> Result<Box<dyn SessionDriver>, SessionError> {
        let inner = Arc::new(FakeInner {
            content: self.content.clone(),
            ..Default::default()
        });
        self.drivers.lock().unwrap().push(Arc::clone(&inner));
        Ok(Box::new(FakeDriver(inner)))
    }
    async fn attach(
        &self,
        _endpoint: &str,
        _p: &Principal,
    ) -> Result<Box<dyn SessionDriver>, SessionError> {
        self.launch(_p, "chromium").await
    }
}

// ---------------------------------------------------------------------------
// harness
// ---------------------------------------------------------------------------

struct Harness {
    service: Arc<SessionService<AnyStore>>,
    store: Arc<AnyStore>,
    auth: Arc<PrincipalService<AnyStore>>,
    vault: Arc<VaultService<AnyStore>>,
    drivers: Arc<std::sync::Mutex<Vec<Arc<FakeInner>>>>,
    db_dir: std::path::PathBuf,
}

async fn harness(unlock_vault: bool) -> Harness {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-vaultprof-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(AnyStore::Sqlite(
        SqliteStore::connect(&dir.join("test.db")).await.unwrap(),
    ));
    store.init_schema().await.unwrap();
    let auth = Arc::new(PrincipalService::new(Arc::clone(&store)));
    let audit = Arc::new(PrincipalAuditSink::new(Arc::clone(&auth)));
    let drivers = Arc::new(std::sync::Mutex::new(Vec::new()));
    let factory = Arc::new(FakeFactory {
        drivers: Arc::clone(&drivers),
        content: "<html><body><h1>Shop login</h1></body></html>".to_string(),
    });
    let vault = Arc::new(VaultService::new(Arc::clone(&store)));
    vault.initialise("test-passphrase", FAST, T0).await.unwrap();
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    vault
        .set_secret(
            &owner,
            "shop-admin",
            "password",
            SENTINEL,
            &[SHOP.to_string()],
            T0,
        )
        .await
        .unwrap();
    if unlock_vault {
        // initialise() ends unlocked; nothing to do.
    } else {
        vault.lock();
    }
    let credentials: Arc<dyn CredentialProvider> = vault.clone();
    let profiles: Arc<dyn nyx_vault::ProfileProvider> = vault.clone();
    let config = SessionConfig {
        cdp_allowlist: vec!["wss://cdp.example.test:9222".to_string()],
        ..SessionConfig::default()
    };
    let service = Arc::new(
        SessionService::new(
            Arc::clone(&store),
            Arc::clone(&auth),
            audit,
            factory,
            config,
        )
        .with_vault_providers(credentials, profiles),
    );
    Harness {
        service,
        store,
        auth,
        vault,
        drivers,
        db_dir: dir,
    }
}

async fn make_agent(auth: &PrincipalService<AnyStore>, name: &str, scopes: &[&str]) -> Principal {
    let owner = auth.bootstrap_owner(T0).await.unwrap();
    let created = auth
        .create_principal(
            &CreatePrincipalRequest {
                name: name.into(),
                kind: PrincipalKind::Agent,
                scopes: scopes.iter().map(|s| s.to_string()).collect(),
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    auth.authenticate(&created.api_key, T0).await.unwrap()
}

fn act_req(session_id: &str, actions: Vec<SessionAction>) -> SessionActRequest {
    SessionActRequest {
        session_id: Some(session_id.to_string()),
        actions,
        on_failure: Some("continue".to_string()),
    }
}

fn nav(url: &str) -> SessionAction {
    SessionAction::Navigate {
        url: url.to_string(),
        timeout_ms: None,
    }
}

fn fill_cred() -> SessionAction {
    SessionAction::FillCredential {
        target: Target::Css {
            selector: "#pass".to_string(),
        },
        alias: "shop-admin".to_string(),
        key: "password".to_string(),
    }
}

/// Sweep: the sentinel must appear in NO durable/output surface.
async fn assert_sentinel_absent(h: &Harness, agent: &Principal, session_id: &str, sentinel: &str) {
    let log = h.service.action_log(agent, session_id).await.unwrap();
    let log_text: String = log
        .iter()
        .map(|r| {
            format!(
                "{}|{}|{}|{}",
                r.payload_json, r.args_hash, r.result_json, r.action
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !log_text.contains(sentinel),
        "sentinel leaked into ActionLog: {log_text}"
    );
    let audit = h.store.list_audit(500).await.unwrap();
    let audit_text: String = audit
        .iter()
        .map(|r| format!("{}|{}|{}", r.action, r.target, r.detail_json))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !audit_text.contains(sentinel),
        "sentinel leaked into audit rows"
    );
    let export = export_recording_to_script(&log);
    assert!(
        !export.yaml.contains(sentinel),
        "sentinel leaked into recording export"
    );
    let describe = h
        .vault
        .describe_secret("shop-admin", "password")
        .await
        .unwrap();
    if let Some(d) = describe {
        let text = serde_json::to_string(&d).unwrap();
        assert!(!text.contains(sentinel), "sentinel leaked into describe");
    }
    let row = h
        .store
        .get_vault_secret("shop-admin", "password")
        .await
        .unwrap()
        .expect("secret row");
    assert!(
        !row.sealed
            .windows(sentinel.len())
            .any(|w| w == sentinel.as_bytes()),
        "sentinel leaked into sealed store row"
    );
}

// ---------------------------------------------------------------------------
// credential tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn credential_fill_materialises_only_into_driver_and_sentinel_sweep_clean() {
    let h = harness(true).await;
    let agent = make_agent(&h.auth, "cred-user", &["session", "credential:use"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    let r = h
        .service
        .act(
            &agent,
            &act_req(&info.id, vec![nav("https://shop.example.test/login")]),
        )
        .await
        .unwrap();
    assert_eq!(r[0].status, "ok", "{r:?}");
    let r = h
        .service
        .act(&agent, &act_req(&info.id, vec![fill_cred()]))
        .await
        .unwrap();
    assert_eq!(r[0].status, "ok", "{r:?}");
    // The value materialised exactly once: into the trusted fill.
    let fills = h.drivers.lock().unwrap()[0].fills.lock().unwrap().clone();
    assert_eq!(fills, vec![SENTINEL.to_string()]);
    // Dump after fill carries no value (password fields are masked
    // by the browser; dumps never include input values).
    let r = h
        .service
        .act(
            &agent,
            &act_req(
                &info.id,
                vec![SessionAction::List {
                    interactive_only: true,
                }],
            ),
        )
        .await
        .unwrap();
    let dump_json = serde_json::to_string(&r[0].dump).unwrap();
    assert!(
        !dump_json.contains(SENTINEL),
        "sentinel leaked into element dump: {dump_json}"
    );
    assert_sentinel_absent(&h, &agent, &info.id, SENTINEL).await;
    // Origin mismatch: typed denial, error string clean, no new fill.
    let r = h
        .service
        .act(
            &agent,
            &act_req(
                &info.id,
                vec![nav("https://evil.example.test/login"), fill_cred()],
            ),
        )
        .await
        .unwrap();
    assert_eq!(r[0].status, "ok", "{r:?}");
    assert_eq!(r[1].status, "credential_origin_mismatch", "{r:?}");
    let message = r[1]
        .error
        .as_ref()
        .map(|e| e.message.clone())
        .unwrap_or_default();
    assert!(
        !message.contains(SENTINEL),
        "sentinel leaked into error string: {message}"
    );
    let fills = h.drivers.lock().unwrap()[0].fills.lock().unwrap().clone();
    assert_eq!(fills.len(), 1, "mismatched fill must not materialise");
    assert_sentinel_absent(&h, &agent, &info.id, SENTINEL).await;
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

#[tokio::test]
async fn credential_fill_without_grant_denied_and_audited_not_reaching_driver() {
    let h = harness(true).await;
    let agent = make_agent(&h.auth, "cred-nogrant", &["session"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    let r = h
        .service
        .act(
            &agent,
            &act_req(
                &info.id,
                vec![nav("https://shop.example.test/login"), fill_cred()],
            ),
        )
        .await
        .unwrap();
    assert_eq!(r[1].status, "authz_scope_missing", "{r:?}");
    assert!(
        h.drivers.lock().unwrap()[0]
            .fills
            .lock()
            .unwrap()
            .is_empty(),
        "denied credential fill must never reach the driver"
    );
    let audit = h.store.list_audit(500).await.unwrap();
    assert!(
        audit
            .iter()
            .any(|a| a.action == "session.act.fill_credential" && a.decision == "deny"),
        "credential denial must be audited"
    );
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

#[tokio::test]
async fn credential_fill_locked_vault_denies_configuration_required() {
    let h = harness(false).await;
    let agent = make_agent(&h.auth, "cred-locked", &["session", "credential:use"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    let r = h
        .service
        .act(
            &agent,
            &act_req(
                &info.id,
                vec![nav("https://shop.example.test/login"), fill_cred()],
            ),
        )
        .await
        .unwrap();
    assert_eq!(r[1].status, "configuration_required", "{r:?}");
    assert!(h.drivers.lock().unwrap()[0]
        .fills
        .lock()
        .unwrap()
        .is_empty());
    let audit = h.store.list_audit(500).await.unwrap();
    assert!(audit
        .iter()
        .any(|a| a.action == "session.act.fill_credential" && a.decision == "deny"));
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

// ---------------------------------------------------------------------------
// profile tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn profile_mount_roundtrip_isolation_and_cdp_hard_deny() {
    let h = harness(true).await;
    let owner = h.auth.bootstrap_owner(T0).await.unwrap();
    let profile = h
        .vault
        .create_profile(&owner, "shop", false, false, T0)
        .await
        .unwrap();
    let agent_a = make_agent(
        &h.auth,
        "profile-a",
        &["session", "profile:mount", "credential:use"],
    )
    .await;
    let agent_b = make_agent(&h.auth, "profile-b", &["session", "profile:mount"]).await;
    h.vault
        .grant_profile(&owner, &profile.id, &agent_a.id)
        .await
        .unwrap();

    // Session 1 (A, mounted): seed driver storage, close with save.
    let info1 = h
        .service
        .create_session(
            &agent_a,
            &CreateSessionRequest {
                profile: Some("shop".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(info1.profile_id.as_deref(), Some(profile.id.as_str()));
    {
        let inner = h.drivers.lock().unwrap()[0].clone();
        inner.cookies.lock().unwrap().push(CookieRecord {
            name: "session".to_string(),
            value: "tok-123".to_string(),
            domain: "shop.example.test".to_string(),
            path: "/".to_string(),
            expires: None,
            http_only: true,
            secure: true,
            same_site: None,
        });
        inner.local_storage.lock().unwrap().push(LocalStorageEntry {
            origin: SHOP.to_string(),
            key: "cart".to_string(),
            value: "3 items".to_string(),
        });
    }
    let summary = h
        .service
        .close_session(
            &agent_a,
            &info1.id,
            &nyx_iface::CloseSessionRequest { save_profile: true },
        )
        .await
        .unwrap();
    assert!(summary.save_profile, "close with save must seal state");

    // Session 2 (A, mounted again): state restored into the fresh driver.
    let _info2 = h
        .service
        .create_session(
            &agent_a,
            &CreateSessionRequest {
                profile: Some("shop".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    {
        let inner = h.drivers.lock().unwrap()[1].clone();
        let cookies = inner.cookies.lock().unwrap().clone();
        assert_eq!(cookies.len(), 1);
        assert_eq!(cookies[0].value, "tok-123");
        let ls = inner.local_storage.lock().unwrap().clone();
        assert_eq!(ls.len(), 1);
        assert_eq!(ls[0].key, "cart");
        assert_eq!(ls[0].value, "3 items");
    }
    // Process-per-profile: each mounted session got its own driver.
    assert_eq!(h.drivers.lock().unwrap().len(), 2);

    // Cross-principal mount is denied (ACL) and launches nothing.
    let denied = h
        .service
        .create_session(
            &agent_b,
            &CreateSessionRequest {
                profile: Some("shop".to_string()),
                ..Default::default()
            },
        )
        .await;
    assert!(
        matches!(denied, Err(SessionError::ScopeMissing(_))),
        "{denied:?}"
    );
    assert_eq!(
        h.drivers.lock().unwrap().len(),
        2,
        "denied mount must not launch a driver"
    );

    // Credentialed profile over CDP: hard deny, audited, no launch.
    let cred_profile = h
        .vault
        .create_profile(&owner, "cred-shop", true, false, T0)
        .await
        .unwrap();
    h.vault
        .grant_profile(&owner, &cred_profile.id, &agent_a.id)
        .await
        .unwrap();
    let denied = h
        .service
        .create_session(
            &agent_a,
            &CreateSessionRequest {
                profile: Some("cred-shop".to_string()),
                cdp_endpoint: Some("wss://cdp.example.test:9222".to_string()),
                ..Default::default()
            },
        )
        .await;
    assert!(
        matches!(denied, Err(SessionError::ScopeMissing(_))),
        "{denied:?}"
    );
    assert_eq!(h.drivers.lock().unwrap().len(), 2);
    let audit = h.store.list_audit(500).await.unwrap();
    assert!(
        audit.iter().any(|a| a.action == "session.profile.mount"
            && a.decision == "deny"
            && a.detail_json.contains("credentialed_profile_cdp_denied")),
        "CDP+credentialed denial must be audited with its reason"
    );
    // Mount allows leave fail-closed audit rows too.
    assert!(audit
        .iter()
        .any(|a| a.action == "session.profile.mount" && a.decision == "allow"));
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

// ---------------------------------------------------------------------------
// crash-replay + sentinel export (Item 4 / Item 5 fold-in)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn crash_replay_skips_credential_and_evaluate_with_gaps() {
    let h = harness(true).await;
    let agent = make_agent(
        &h.auth,
        "crasher",
        &["session", "credential:use", "session:evaluate"],
    )
    .await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    let r = h
        .service
        .act(
            &agent,
            &act_req(
                &info.id,
                vec![
                    nav("https://shop.example.test/login"),
                    SessionAction::Checkpoint {},
                    fill_cred(),
                    SessionAction::Evaluate {
                        script: "1+1".to_string(),
                    },
                    SessionAction::Click {
                        target: Some(Target::Css {
                            selector: "#go".to_string(),
                        }),
                        selector: None,
                        mode: nyx_iface::ClickMode::Dom,
                    },
                    SessionAction::Assert {
                        condition: nyx_iface::AssertCondition::UrlContains {
                            contains: "shop.example.test".to_string(),
                        },
                    },
                ],
            ),
        )
        .await
        .unwrap();
    for (i, res) in r.iter().enumerate() {
        assert_eq!(res.status, "ok", "leg {i}: {res:?}");
    }
    assert_eq!(
        h.drivers.lock().unwrap()[0].fills.lock().unwrap().clone(),
        vec![SENTINEL.to_string()]
    );
    // Kill the driver mid-session (harness kill + supervisor hook).
    h.drivers.lock().unwrap()[0]
        .dead
        .store(true, Ordering::SeqCst);
    h.service.crash_session(&agent, &info.id).await.unwrap();

    let report = h.service.recover_session(&agent, &info.id).await.unwrap();
    // Declared-safe actions replayed in order through the act path.
    assert!(
        report.replayed_kinds.contains(&"navigate".to_string()),
        "{:?}",
        report.replayed_kinds
    );
    assert!(report.replayed_kinds.contains(&"click".to_string()));
    assert!(report.replayed_kinds.contains(&"assert".to_string()));
    // Credential injection + evaluate are gaps, never auto-replayed.
    let gap_kinds: Vec<&str> = report.gaps.iter().map(|g| g.kind.as_str()).collect();
    assert!(gap_kinds.contains(&"fill_credential"), "{gap_kinds:?}");
    assert!(gap_kinds.contains(&"evaluate"), "{gap_kinds:?}");
    // The recovered driver received NO credential fill.
    assert_eq!(h.drivers.lock().unwrap().len(), 2);
    assert!(
        h.drivers.lock().unwrap()[1]
            .fills
            .lock()
            .unwrap()
            .is_empty(),
        "crash-replay must never re-inject credentials"
    );
    // Replay results are ok for the safe kinds.
    for res in &report.results {
        assert_eq!(res.status, "ok", "{res:?}");
    }
    // The journal still holds exactly one credential fill (the
    // original) and no sentinel anywhere durable.
    let log = h.service.action_log(&agent, &info.id).await.unwrap();
    assert_eq!(
        log.iter().filter(|r| r.action == "fill_credential").count(),
        1
    );
    assert_sentinel_absent(&h, &agent, &info.id, SENTINEL).await;
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

#[tokio::test]
async fn sentinel_fill_recording_export_has_gap_and_no_value() {
    // QA Batch-1 delta smallest fix: fill a field with a recognisable
    // sentinel through the recording path, export the script, assert
    // the sentinel is absent and the fill is a recorded gap.
    let h = harness(true).await;
    let agent = make_agent(&h.auth, "filler", &["session"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    let r = h
        .service
        .act(
            &agent,
            &act_req(
                &info.id,
                vec![
                    nav("https://shop.example.test/form"),
                    SessionAction::Fill {
                        target: Some(Target::Css {
                            selector: "#name".to_string(),
                        }),
                        selector: None,
                        value: Some(FillValue::Text {
                            text: FILL_SENTINEL.to_string(),
                        }),
                        text: None,
                    },
                ],
            ),
        )
        .await
        .unwrap();
    assert_eq!(r[1].status, "ok", "{r:?}");
    // The fill really happened (value reached the driver)…
    assert_eq!(
        h.drivers.lock().unwrap()[0].fills.lock().unwrap().clone(),
        vec![FILL_SENTINEL.to_string()]
    );
    // …but the durable recording + export carry no trace of it.
    let log = h.service.action_log(&agent, &info.id).await.unwrap();
    let export = export_recording_to_script(&log);
    assert!(
        !export.yaml.contains(FILL_SENTINEL),
        "sentinel leaked into exported script:\n{}",
        export.yaml
    );
    assert!(
        export.gaps.iter().any(|g| g.action == "fill"),
        "fill must be a recorded gap: {:?}",
        export.gaps
    );
    let payloads: String = log.iter().map(|r| r.payload_json.clone()).collect();
    assert!(!payloads.contains(FILL_SENTINEL));
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

/// C2 (Batch 3 entry condition, security B2 profile-recovery gap):
/// a `profile:mount` session grant revoked while the session is
/// down must deny `recover_session` BEFORE any profile state is
/// imported — no recovery driver receives cookies or
/// localStorage, and the denial is audited. Positive control:
/// re-issuing the attenuated grant lets the same recovery succeed
/// and the import really happen (so the counters below would have
/// caught a leak).
#[tokio::test]
async fn recovery_denied_when_profile_grant_revoked_during_downtime() {
    let h = harness(true).await;
    let owner = h.auth.bootstrap_owner(T0).await.unwrap();
    let profile = h
        .vault
        .create_profile(&owner, "shop", false, false, T0)
        .await
        .unwrap();
    let agent = make_agent(
        &h.auth,
        "recover-a",
        &["session", "profile:mount", "credential:use"],
    )
    .await;
    h.vault
        .grant_profile(&owner, &profile.id, &agent.id)
        .await
        .unwrap();
    // Session 1: seed storage state and save it sealed on close.
    let info1 = h
        .service
        .create_session(
            &agent,
            &CreateSessionRequest {
                profile: Some("shop".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    {
        let inner = h.drivers.lock().unwrap()[0].clone();
        inner.cookies.lock().unwrap().push(CookieRecord {
            name: "session".to_string(),
            value: "tok-123".to_string(),
            domain: "shop.example.test".to_string(),
            path: "/".to_string(),
            expires: None,
            http_only: true,
            secure: true,
            same_site: None,
        });
        inner.local_storage.lock().unwrap().push(LocalStorageEntry {
            origin: SHOP.to_string(),
            key: "cart".to_string(),
            value: "3 items".to_string(),
        });
    }
    h.service
        .close_session(
            &agent,
            &info1.id,
            &nyx_iface::CloseSessionRequest { save_profile: true },
        )
        .await
        .unwrap();
    // Session 2 (mounted; import works) then crash it.
    let info2 = h
        .service
        .create_session(
            &agent,
            &CreateSessionRequest {
                profile: Some("shop".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    {
        let inner = h.drivers.lock().unwrap()[1].clone();
        assert_eq!(
            inner.cookies.lock().unwrap().len(),
            1,
            "mount import control"
        );
    }
    h.drivers.lock().unwrap()[1]
        .dead
        .store(true, Ordering::SeqCst);
    h.service.crash_session(&agent, &info2.id).await.unwrap();
    // The attenuated grant is revoked while the session is down.
    h.store
        .revoke_session_grant(&info2.id, Some("profile:mount"), T0 + 100)
        .await
        .unwrap();
    let drivers_before = h.drivers.lock().unwrap().len();
    let recovered = h.service.recover_session(&agent, &info2.id).await;
    assert!(
        matches!(recovered, Err(SessionError::ScopeMissing(_))),
        "revoked-during-downtime recovery must deny typed: {recovered:?}"
    );
    // No recovery driver was launched for the denied restore, so
    // no driver received a storage-state import (the positive
    // controls below show these counters do observe imports).
    assert_eq!(
        h.drivers.lock().unwrap().len(),
        drivers_before,
        "denied recovery must not launch an import driver"
    );
    // The denial is audited with its reason.
    let audit = h.store.list_audit(500).await.unwrap();
    assert!(
        audit.iter().any(|a| a.action == "session.profile.mount"
            && a.decision == "deny"
            && a.detail_json.contains("restore_grant_missing_or_revoked")),
        "recovery denial must be audited: {:?}",
        audit
            .iter()
            .filter(|a| a.action.contains("profile"))
            .collect::<Vec<_>>()
    );
    // Positive control: re-issue the attenuated grant (same
    // constraint shape creation writes) and recovery now succeeds
    // — the new driver demonstrably receives the import.
    h.store
        .issue_session_grant(&nyx_store::SessionGrantRecord {
            session_id: info2.id.clone(),
            principal_id: agent.id.clone(),
            scope: "profile:mount".to_string(),
            constraint_json: serde_json::json!({ "profile_id": profile.id }).to_string(),
            issued_at: T0 + 200,
            expires_at: 0,
            revoked_at: None,
        })
        .await
        .unwrap();
    h.service.recover_session(&agent, &info2.id).await.unwrap();
    let recovered_inner = h.drivers.lock().unwrap().last().unwrap().clone();
    let cookies = recovered_inner.cookies.lock().unwrap().clone();
    assert_eq!(cookies.len(), 1, "legitimate recovery imports cookies");
    assert_eq!(cookies[0].value, "tok-123");
    assert_eq!(
        recovered_inner.local_storage.lock().unwrap().len(),
        1,
        "legitimate recovery imports localStorage"
    );
    let _ = std::fs::remove_dir_all(&h.db_dir);
}
