//! Batch 5 live-view + HITL hermetic tests (Phase 3 Item 2):
//! ticket lifecycle (single-use, expiry, binding, revocation,
//! hash-only storage behaviour, audited issue), input-owner lease
//! (takeover blocks agent act, human input reaches the driver with
//! `human/<id>` actor marking + redaction, idle expiry), the
//! agent-batch/human-input race serialisation, credentialed-profile
//! ticket denial, and the ack-flow-controlled view stream — all
//! against a fake driver, no browser. The real-Chromium screencast
//! leg is the ignored contract test in nyx-render (s3-spike cell).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use nyx_auth::PrincipalService;
use nyx_iface::{
    Budget, CloseSessionRequest, CreatePrincipalRequest, CreateSessionRequest, Principal,
    PrincipalKind, SessionActRequest, SessionAction, Target,
};
use nyx_session::{
    AuditSink, PrincipalAuditSink, SessionConfig, SessionDriver, SessionDriverFactory,
    SessionError, SessionService,
};
use nyx_store::{AnyStore, AuthStore, SqliteStore, StateStore};
use nyx_vault::{CredentialProvider, LeasedSecret, ProfileMeta, ProfileProvider, VaultError};

const T0: i64 = 1_788_000_000;

// ---------------------------------------------------------------------------
// fake driver with screencast + blocking navigate (race leg)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct FakeInner {
    navigated: AtomicU64,
    clicks: AtomicU64,
    keys: std::sync::Mutex<Vec<String>>,
    screencast_supported: AtomicBool,
    seq: std::sync::Mutex<u64>,
    outstanding: std::sync::Mutex<Option<u64>>,
    /// When set, navigate blocks until released (race leg).
    nav_release: Option<Arc<AtomicBool>>,
    nav_notify: Option<Arc<tokio::sync::Notify>>,
    starts: AtomicU64,
    stops: AtomicU64,
}

struct FakeDriver {
    inner: Arc<FakeInner>,
}

#[async_trait]
impl SessionDriver for FakeDriver {
    async fn navigate(&mut self, url: &str) -> Result<String, nyx_render::RenderError> {
        self.inner.navigated.fetch_add(1, Ordering::SeqCst);
        if let (Some(release), Some(notify)) = (&self.inner.nav_release, &self.inner.nav_notify) {
            while !release.load(Ordering::SeqCst) {
                let _ =
                    tokio::time::timeout(std::time::Duration::from_millis(10), notify.notified())
                        .await;
            }
        }
        Ok(url.to_string())
    }
    async fn current_url(&self) -> Option<String> {
        None
    }
    async fn page_content(&mut self) -> Result<String, nyx_render::RenderError> {
        Ok("<html><body>live view fixture</body></html>".to_string())
    }
    async fn dom_dump(&mut self) -> Result<nyx_iface::ElementDump, nyx_render::RenderError> {
        Ok(nyx_iface::ElementDump {
            dump_version: 1,
            navigation_epoch: 1,
            url: String::new(),
            elements: vec![],
            dump_truncated: false,
        })
    }
    async fn click(
        &mut self,
        _t: &Target,
        _m: nyx_iface::ClickMode,
    ) -> Result<(), nyx_render::RenderError> {
        self.inner.clicks.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn fill(&mut self, _t: &Target, _v: &str) -> Result<(), nyx_render::RenderError> {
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
    async fn press_key(&mut self, key: &str, _m: &[String]) -> Result<(), nyx_render::RenderError> {
        self.inner.keys.lock().unwrap().push(key.to_string());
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
        Ok(serde_json::json!("evaluated"))
    }
    async fn close_driver(&mut self) -> Result<(), nyx_render::RenderError> {
        Ok(())
    }
    fn screencast_supported(&self) -> bool {
        self.inner.screencast_supported.load(Ordering::SeqCst)
    }
    async fn start_screencast(
        &mut self,
        _cfg: &nyx_render::ScreencastConfig,
    ) -> Result<(), nyx_render::RenderError> {
        if !self.screencast_supported() {
            return Err(nyx_render::RenderError::UnsupportedCapability("screencast"));
        }
        self.inner.starts.fetch_add(1, Ordering::SeqCst);
        *self.inner.outstanding.lock().unwrap() = None;
        Ok(())
    }
    async fn next_screencast_frame(
        &mut self,
    ) -> Result<Option<nyx_render::ScreencastFrame>, nyx_render::RenderError> {
        if !self.screencast_supported() {
            return Err(nyx_render::RenderError::UnsupportedCapability("screencast"));
        }
        // Bounded flow mirrors the adapter: no new frame while one
        // is outstanding unacked.
        let mut outstanding = self.inner.outstanding.lock().unwrap();
        if outstanding.is_some() {
            return Ok(None);
        }
        let id = {
            let mut seq = self.inner.seq.lock().unwrap();
            *seq += 1;
            *seq
        };
        *outstanding = Some(id);
        Ok(Some(nyx_render::ScreencastFrame {
            frame_id: id,
            jpeg: vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10],
            width: 1280,
            height: 800,
        }))
    }
    async fn ack_screencast_frame(&mut self, frame_id: u64) -> Result<(), nyx_render::RenderError> {
        let mut outstanding = self.inner.outstanding.lock().unwrap();
        if *outstanding == Some(frame_id) {
            *outstanding = None;
        }
        Ok(())
    }
    async fn stop_screencast(&mut self) -> Result<(), nyx_render::RenderError> {
        self.inner.stops.fetch_add(1, Ordering::SeqCst);
        *self.inner.outstanding.lock().unwrap() = None;
        Ok(())
    }
}

struct FakeFactory {
    drivers: Arc<std::sync::Mutex<Vec<Arc<FakeInner>>>>,
    supported: bool,
    block_navigate: bool,
}

#[async_trait]
impl SessionDriverFactory for FakeFactory {
    async fn launch(
        &self,
        _p: &Principal,
        _e: &str,
    ) -> Result<Box<dyn SessionDriver>, SessionError> {
        let inner = Arc::new(FakeInner {
            screencast_supported: AtomicBool::new(self.supported),
            nav_release: self
                .block_navigate
                .then(|| Arc::new(AtomicBool::new(false))),
            nav_notify: self
                .block_navigate
                .then(|| Arc::new(tokio::sync::Notify::new())),
            ..FakeInner::default()
        });
        self.drivers.lock().unwrap().push(Arc::clone(&inner));
        // Store the release/notify handles on the factory drivers vec
        // via the inner itself (tests reach them through drivers[0]).
        Ok(Box::new(FakeDriver { inner }))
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
// credentialed-profile fakes (Batch 5 ticket denial leg)
// ---------------------------------------------------------------------------

struct FakeProfileProvider {
    credentialed: bool,
}

#[async_trait]
impl ProfileProvider for FakeProfileProvider {
    async fn profile_meta(&self, id_or_name: &str) -> Result<Option<ProfileMeta>, VaultError> {
        if id_or_name == "prof_x" {
            Ok(Some(ProfileMeta {
                id: "prof_x".to_string(),
                name: "prof_x".to_string(),
                owner_principal_id: "owner".to_string(),
                credentialed: self.credentialed,
                experimental_indexeddb: false,
                snapshot_version: 0,
                state_fingerprint: None,
            }))
        } else {
            Ok(None)
        }
    }
    async fn profile_allows_mount(
        &self,
        _profile_id: &str,
        _principal: &Principal,
    ) -> Result<bool, VaultError> {
        Ok(true)
    }
    async fn load_profile_state(&self, _profile_id: &str) -> Result<Option<Vec<u8>>, VaultError> {
        Ok(None)
    }
    async fn save_profile_state(
        &self,
        _profile_id: &str,
        _plaintext: &[u8],
        _now: i64,
    ) -> Result<i64, VaultError> {
        Ok(1)
    }
}

struct FakeCredentialProvider;

#[async_trait]
impl CredentialProvider for FakeCredentialProvider {
    async fn lease_credential(
        &self,
        _alias: &str,
        _key_name: &str,
        _origin: &str,
        _now: i64,
    ) -> Result<LeasedSecret, VaultError> {
        Err(VaultError::NotFound)
    }
    fn vault_unlocked(&self) -> bool {
        false
    }
}

// ---------------------------------------------------------------------------
// harness
// ---------------------------------------------------------------------------

/// Audit sink armable to fail its next append (Gate B shape;
/// P4R-3.5 arms it on the ticket-issue path).
struct FlakyAudit {
    real: Arc<PrincipalService<AnyStore>>,
    fail_next: AtomicBool,
}

#[async_trait]
impl AuditSink for FlakyAudit {
    async fn append(
        &self,
        principal_id: &str,
        action: &str,
        target: &str,
        decision: &str,
        detail_json: &str,
        now: i64,
    ) -> Result<i64, nyx_auth::AuthError> {
        if self.fail_next.swap(false, Ordering::SeqCst) {
            return Err(nyx_auth::AuthError::Store(nyx_store::StoreError::Busy));
        }
        self.real
            .audit(principal_id, action, target, decision, detail_json, now)
            .await
    }
}

struct Harness {
    service: Arc<SessionService<AnyStore>>,
    store: Arc<AnyStore>,
    auth: Arc<PrincipalService<AnyStore>>,
    flaky: Arc<FlakyAudit>,
    drivers: Arc<std::sync::Mutex<Vec<Arc<FakeInner>>>>,
    db_dir: std::path::PathBuf,
}

async fn harness(supported: bool, block_navigate: bool) -> Harness {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-liveview-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(AnyStore::Sqlite(
        SqliteStore::connect(&dir.join("test.db")).await.unwrap(),
    ));
    store.init_schema().await.unwrap();
    let auth = Arc::new(PrincipalService::new(Arc::clone(&store)));
    let flaky = Arc::new(FlakyAudit {
        real: Arc::clone(&auth),
        fail_next: AtomicBool::new(false),
    });
    let audit: Arc<dyn AuditSink> = Arc::clone(&flaky) as Arc<dyn AuditSink>;
    let drivers = Arc::new(std::sync::Mutex::new(Vec::new()));
    let factory = Arc::new(FakeFactory {
        drivers: Arc::clone(&drivers),
        supported,
        block_navigate,
    });
    let service = Arc::new(SessionService::new(
        Arc::clone(&store),
        Arc::clone(&auth),
        audit,
        factory,
        SessionConfig::default(),
    ));
    Harness {
        service,
        store,
        auth,
        flaky,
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

async fn audit_rows(store: &AnyStore) -> Vec<nyx_store::AuditRecord> {
    store.list_audit(500).await.unwrap()
}

fn act_req(session_id: &str, actions: Vec<SessionAction>) -> SessionActRequest {
    SessionActRequest {
        session_id: Some(session_id.to_string()),
        actions,
        on_failure: Some("continue".to_string()),
    }
}

fn click_coord() -> SessionAction {
    SessionAction::Click {
        target: Some(Target::Coord { x: 10.0, y: 20.0 }),
        selector: None,
        mode: nyx_iface::ClickMode::Coord,
    }
}

// ---------------------------------------------------------------------------
// ticket lifecycle
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ticket_issue_consume_binds_session_and_principal_single_use() {
    let h = harness(true, false).await;
    let agent = make_agent(&h.auth, "viewer", &["session"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    let issued = h
        .service
        .issue_view_ticket_at(&agent, &info.id, T0)
        .await
        .unwrap();
    assert_eq!(issued.ticket.len(), 64, "32-byte ticket hex-encoded");
    assert!(issued.ticket.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(issued.expires_at, T0 + 60);
    // Wrong-session binding refuses generically and does not burn.
    let wrong = h
        .service
        .consume_view_ticket_at(&issued.ticket, "ses_other", T0)
        .await;
    assert!(
        matches!(wrong, Err(SessionError::ViewTicketInvalid)),
        "{wrong:?}"
    );
    // Correct binding consumes once, bound to the issuing principal.
    let bound = h
        .service
        .consume_view_ticket_at(&issued.ticket, &info.id, T0)
        .await
        .unwrap();
    assert_eq!(bound.id, agent.id);
    // Replay refuses.
    let replay = h
        .service
        .consume_view_ticket_at(&issued.ticket, &info.id, T0)
        .await;
    assert!(
        matches!(replay, Err(SessionError::ViewTicketInvalid)),
        "{replay:?}"
    );
    // The ticket string is not its sha256: presenting the hash as a
    // ticket does not consume (hash-only storage, behaviourally).
    let issued2 = h
        .service
        .issue_view_ticket_at(&agent, &info.id, T0)
        .await
        .unwrap();
    let hash_as_ticket = {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(issued2.ticket.as_bytes());
        digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    assert!(h
        .service
        .consume_view_ticket_at(&hash_as_ticket, &info.id, T0)
        .await
        .is_err());
    // Audit: issue + connect rows exist and never carry ticket material.
    let rows = audit_rows(&h.store).await;
    assert!(rows.iter().any(|r| r.action == "session.view.ticket_issue"));
    assert!(rows.iter().any(|r| r.action == "session.view.connect"));
    for r in &rows {
        assert!(
            !r.detail_json.contains(&issued.ticket),
            "ticket leaked into audit"
        );
        assert!(
            !r.detail_json.contains(&issued2.ticket),
            "ticket leaked into audit"
        );
    }
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

#[tokio::test]
async fn ticket_expiry_boundary_and_session_close_revocation() {
    let h = harness(true, false).await;
    let agent = make_agent(&h.auth, "expiry", &["session"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    let t1 = h
        .service
        .issue_view_ticket_at(&agent, &info.id, T0)
        .await
        .unwrap();
    // Boundary: expires_at == T0+60; consume at exactly expiry refuses.
    let at_expiry = h
        .service
        .consume_view_ticket_at(&t1.ticket, &info.id, T0 + 60)
        .await;
    assert!(matches!(at_expiry, Err(SessionError::ViewTicketInvalid)));
    let t2 = h
        .service
        .issue_view_ticket_at(&agent, &info.id, T0)
        .await
        .unwrap();
    assert!(h
        .service
        .consume_view_ticket_at(&t2.ticket, &info.id, T0 + 59)
        .await
        .is_ok());
    // Revocation on session close.
    let t3 = h
        .service
        .issue_view_ticket_at(&agent, &info.id, T0)
        .await
        .unwrap();
    h.service
        .close_session(
            &agent,
            &info.id,
            &CloseSessionRequest {
                save_profile: false,
            },
        )
        .await
        .unwrap();
    let after_close = h
        .service
        .consume_view_ticket_at(&t3.ticket, &info.id, T0 + 1)
        .await;
    assert!(matches!(after_close, Err(SessionError::ViewTicketInvalid)));
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

#[tokio::test]
async fn ticket_issue_foreign_principal_and_unsupported_driver() {
    let h = harness(true, false).await;
    let agent = make_agent(&h.auth, "owner1", &["session"]).await;
    let foreign = make_agent(&h.auth, "foreign", &["session"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    let err = h
        .service
        .issue_view_ticket_at(&foreign, &info.id, T0)
        .await
        .unwrap_err();
    assert!(
        matches!(err, SessionError::NotFound),
        "{err:?} (no existence leak)"
    );

    // Unsupported driver: refused before minting (configuration_required).
    let h2 = harness(false, false).await;
    let agent2 = make_agent(&h2.auth, "noscreen", &["session"]).await;
    let info2 = h2
        .service
        .create_session(&agent2, &CreateSessionRequest::default())
        .await
        .unwrap();
    let err2 = h2
        .service
        .issue_view_ticket_at(&agent2, &info2.id, T0)
        .await
        .unwrap_err();
    assert!(
        matches!(err2, SessionError::ConfigurationRequired(_)),
        "{err2:?}"
    );
    assert_eq!(err2.code(), "configuration_required");
    let rows = audit_rows(&h2.store).await;
    let deny = rows
        .iter()
        .find(|r| r.action == "session.view.ticket_issue" && r.decision == "deny")
        .expect("denied issue audited");
    assert!(
        deny.detail_json.contains("screencast_unsupported"),
        "{}",
        deny.detail_json
    );
    let _ = std::fs::remove_dir_all(&h.db_dir);
    let _ = std::fs::remove_dir_all(&h2.db_dir);
}

#[tokio::test]
async fn credentialed_profile_ticket_denied_by_default() {
    let h = harness(true, false).await;
    let service = SessionService::new(
        Arc::clone(&h.store),
        Arc::clone(&h.auth),
        Arc::new(PrincipalAuditSink::new(Arc::clone(&h.auth))),
        Arc::new(FakeFactory {
            drivers: Arc::clone(&h.drivers),
            supported: true,
            block_navigate: false,
        }),
        SessionConfig::default(),
    )
    .with_vault_providers(
        Arc::new(FakeCredentialProvider),
        Arc::new(FakeProfileProvider { credentialed: true }),
    );
    let agent = make_agent(&h.auth, "credviewer", &["session", "profile:mount"]).await;
    let info = service
        .create_session(
            &agent,
            &CreateSessionRequest {
                profile: Some("prof_x".to_string()),
                ..CreateSessionRequest::default()
            },
        )
        .await
        .unwrap();
    let err = service
        .issue_view_ticket_at(&agent, &info.id, T0)
        .await
        .unwrap_err();
    assert!(
        matches!(err, SessionError::ConfigurationRequired(_)),
        "{err:?}"
    );
    let rows = audit_rows(&h.store).await;
    let deny = rows
        .iter()
        .find(|r| r.action == "session.view.ticket_issue" && r.decision == "deny")
        .expect("credentialed deny audited");
    assert!(
        deny.detail_json.contains("credentialed_profile"),
        "{}",
        deny.detail_json
    );
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

// ---------------------------------------------------------------------------
// view stream flow control
// ---------------------------------------------------------------------------

#[tokio::test]
async fn view_stream_ack_flow_control_and_holder_binding() {
    let h = harness(true, false).await;
    let agent = make_agent(&h.auth, "streamer", &["session"]).await;
    let other = make_agent(&h.auth, "intruder", &["session"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    let issued = h
        .service
        .issue_view_ticket_at(&agent, &info.id, T0)
        .await
        .unwrap();
    let bound = h
        .service
        .consume_view_ticket_at(&issued.ticket, &info.id, T0)
        .await
        .unwrap();
    // A non-holder cannot poll frames.
    assert!(h.service.next_view_frame(&other, &info.id).await.is_err());
    h.service.start_view(&bound, &info.id).await.unwrap();
    let f1 = h
        .service
        .next_view_frame(&bound, &info.id)
        .await
        .unwrap()
        .expect("first frame");
    assert_eq!(f1.jpeg[0], 0xFF);
    assert_eq!(f1.jpeg[1], 0xD8);
    // Withheld ack: bounded — no further frame, no hang.
    let none = h.service.next_view_frame(&bound, &info.id).await.unwrap();
    assert!(none.is_none());
    h.service
        .ack_view_frame(&bound, &info.id, f1.frame_id)
        .await
        .unwrap();
    let f2 = h
        .service
        .next_view_frame(&bound, &info.id)
        .await
        .unwrap()
        .expect("frame after ack");
    assert!(f2.frame_id > f1.frame_id);
    h.service
        .ack_view_frame(&bound, &info.id, f2.frame_id)
        .await
        .unwrap();
    h.service.stop_view(&bound, &info.id).await.unwrap();
    // Stopped: no longer holder.
    assert!(h.service.next_view_frame(&bound, &info.id).await.is_err());
    let rows = audit_rows(&h.store).await;
    assert!(rows.iter().any(|r| r.action == "session.view.disconnect"));
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

// ---------------------------------------------------------------------------
// input-owner lease
// ---------------------------------------------------------------------------

#[tokio::test]
async fn takeover_blocks_agent_act_human_input_reaches_driver_with_actor_marking() {
    let t0 = nyx_store::now_unix();
    let h = harness(true, false).await;
    let agent = make_agent(&h.auth, "hitholder", &["session"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    // Human input without the lease refuses typed, driver untouched.
    let nolease = h
        .service
        .human_action_at(&agent, &info.id, &click_coord(), t0)
        .await
        .unwrap_err();
    assert!(
        matches!(nolease, SessionError::InputNotOwner(_)),
        "{nolease:?}"
    );
    assert_eq!(
        h.drivers.lock().unwrap()[0].clicks.load(Ordering::SeqCst),
        0
    );

    let lease = h
        .service
        .takeover_acquire_at(&agent, &info.id, t0)
        .await
        .unwrap();
    assert_eq!(lease.owner, "human");
    assert_eq!(lease.principal_id.as_deref(), Some(agent.id.as_str()));

    // Agent act rejects conflict/422 naming the owner; driver frozen.
    let act_err = h
        .service
        .act(
            &agent,
            &act_req(
                &info.id,
                vec![SessionAction::Navigate {
                    url: "http://127.0.0.1/".to_string(),
                    timeout_ms: None,
                }],
            ),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(act_err, SessionError::InputOwnerConflict(_)),
        "{act_err:?}"
    );
    assert_eq!(act_err.code(), "conflict");
    assert_eq!(act_err.status(), 422);
    assert!(
        act_err.detail().message.contains(&agent.id),
        "owner named: {}",
        act_err.detail().message
    );
    assert_eq!(
        h.drivers.lock().unwrap()[0]
            .navigated
            .load(Ordering::SeqCst),
        0
    );

    // Human click reaches the driver; ActionLog actor is human/<id>.
    let res = h
        .service
        .human_action_at(&agent, &info.id, &click_coord(), t0 + 1)
        .await
        .unwrap();
    assert_eq!(res.status, "ok");
    assert_eq!(
        h.drivers.lock().unwrap()[0].clicks.load(Ordering::SeqCst),
        1
    );
    // Human key press: driver sees the key; the log redacts it.
    let res = h
        .service
        .human_action_at(
            &agent,
            &info.id,
            &SessionAction::PressKey {
                key: "x".to_string(),
                modifiers: vec![],
            },
            t0 + 2,
        )
        .await
        .unwrap();
    assert_eq!(res.status, "ok");
    let log = h.service.action_log(&agent, &info.id).await.unwrap();
    let click_row = log.iter().find(|r| r.action == "click").expect("click row");
    assert_eq!(click_row.actor_principal_id, format!("human/{}", agent.id));
    let key_row = log
        .iter()
        .find(|r| r.action == "press_key")
        .expect("key row");
    assert_eq!(key_row.actor_principal_id, format!("human/{}", agent.id));
    assert!(
        key_row.payload_json.contains("<redacted>"),
        "{}",
        key_row.payload_json
    );
    assert!(
        !key_row.payload_json.contains("\"x\""),
        "typed char leaked: {}",
        key_row.payload_json
    );

    // Explicit release restores agent act.
    let released = h
        .service
        .takeover_release_at(&agent, &info.id, t0 + 3)
        .await
        .unwrap();
    assert_eq!(released.owner, "agent");
    let ok = h
        .service
        .act(
            &agent,
            &act_req(
                &info.id,
                vec![SessionAction::Navigate {
                    url: "http://127.0.0.1/".to_string(),
                    timeout_ms: None,
                }],
            ),
        )
        .await
        .unwrap();
    assert_eq!(ok[0].status, "ok");
    assert_eq!(
        h.drivers.lock().unwrap()[0]
            .navigated
            .load(Ordering::SeqCst),
        1
    );
    // Agent rows keep the plain principal id (additive marking).
    let log = h.service.action_log(&agent, &info.id).await.unwrap();
    let nav_row = log
        .iter()
        .find(|r| r.action == "navigate")
        .expect("navigate row");
    assert_eq!(nav_row.actor_principal_id, agent.id);

    let rows = audit_rows(&h.store).await;
    assert!(rows
        .iter()
        .any(|r| r.action == "session.hitl.takeover" && r.decision == "allow"));
    assert!(rows
        .iter()
        .any(|r| r.action == "session.hitl.release" && r.decision == "allow"));
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

#[tokio::test]
async fn takeover_foreign_principal_reads_not_found() {
    let h = harness(true, false).await;
    let agent = make_agent(&h.auth, "leaseowner", &["session"]).await;
    let foreign = make_agent(&h.auth, "leaseforeign", &["session"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    h.service
        .takeover_acquire_at(&agent, &info.id, T0)
        .await
        .unwrap();
    // Foreign acquire: not-found (no existence leak).
    let err = h
        .service
        .takeover_acquire_at(&foreign, &info.id, T0)
        .await
        .unwrap_err();
    assert!(matches!(err, SessionError::NotFound), "{err:?}");
    // Foreign release: not-found too.
    let err = h
        .service
        .takeover_release_at(&foreign, &info.id, T0)
        .await
        .unwrap_err();
    assert!(matches!(err, SessionError::NotFound), "{err:?}");
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

#[tokio::test]
async fn lease_idle_expiry_releases_lazily() {
    let t0 = nyx_store::now_unix();
    let h = harness(true, false).await;
    let agent = make_agent(&h.auth, "idleholder", &["session"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    h.service
        .takeover_acquire_at(&agent, &info.id, t0)
        .await
        .unwrap();
    // 121 s later (> pinned 120 s idle timeout): the lease has
    // expired, so human input now refuses as not-owner and the
    // agent batch path is open again.
    let err = h
        .service
        .human_action_at(&agent, &info.id, &click_coord(), t0 + 121)
        .await
        .unwrap_err();
    assert!(matches!(err, SessionError::InputNotOwner(_)), "{err:?}");
    assert_eq!(
        h.drivers.lock().unwrap()[0].clicks.load(Ordering::SeqCst),
        0
    );
    let ok = h
        .service
        .act(
            &agent,
            &act_req(
                &info.id,
                vec![SessionAction::Navigate {
                    url: "http://127.0.0.1/".to_string(),
                    timeout_ms: None,
                }],
            ),
        )
        .await
        .unwrap();
    assert_eq!(ok[0].status, "ok");
    let rows = audit_rows(&h.store).await;
    assert!(
        rows.iter()
            .any(|r| r.action == "session.hitl.release" && r.detail_json.contains("idle_timeout")),
        "idle release audited"
    );
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

#[tokio::test]
async fn race_agent_batch_vs_human_input_serialized() {
    let h = harness(true, true).await;
    let agent = make_agent(&h.auth, "racer", &["session"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    // Start an agent batch whose navigate blocks inside the driver.
    let svc = Arc::clone(&h.service);
    let agent2 = agent.clone();
    let sid = info.id.clone();
    let batch = tokio::spawn(async move {
        svc.act(
            &agent2,
            &act_req(
                &sid,
                vec![SessionAction::Navigate {
                    url: "http://127.0.0.1/".to_string(),
                    timeout_ms: None,
                }],
            ),
        )
        .await
    });
    // Wait until the driver is inside navigate (gate held).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.drivers.lock().unwrap()[0]
        .navigated
        .load(Ordering::SeqCst)
        == 0
    {
        assert!(
            std::time::Instant::now() < deadline,
            "batch never reached driver"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    // Deterministic arbitration: takeover and human input deny while
    // the agent batch holds the gate — no interleaving within a batch.
    let err = h
        .service
        .takeover_acquire_at(&agent, &info.id, T0)
        .await
        .unwrap_err();
    assert!(
        matches!(err, SessionError::InputOwnerConflict(_)),
        "{err:?}"
    );
    let err = h
        .service
        .human_action_at(&agent, &info.id, &click_coord(), T0)
        .await
        .unwrap_err();
    assert!(
        matches!(err, SessionError::InputOwnerConflict(_)),
        "{err:?}"
    );
    assert_eq!(
        h.drivers.lock().unwrap()[0].clicks.load(Ordering::SeqCst),
        0
    );
    // Release the driver; the batch completes ok.
    {
        let inner = h.drivers.lock().unwrap()[0].clone();
        inner
            .nav_release
            .as_ref()
            .unwrap()
            .store(true, Ordering::SeqCst);
        if let Some(n) = &inner.nav_notify {
            n.notify_waiters();
        }
    }
    let results = batch.await.unwrap().unwrap();
    assert_eq!(results[0].status, "ok");
    // Now takeover + human input proceed.
    h.service
        .takeover_acquire_at(&agent, &info.id, T0)
        .await
        .unwrap();
    let res = h
        .service
        .human_action_at(&agent, &info.id, &click_coord(), T0 + 1)
        .await
        .unwrap();
    assert_eq!(res.status, "ok");
    assert_eq!(
        h.drivers.lock().unwrap()[0].clicks.load(Ordering::SeqCst),
        1
    );
    let _ = std::fs::remove_dir_all(&h.db_dir);
}

/// P4R-3.5 (Phase 4 Batch 0): ticket issue against a failing
/// audit sink fails closed — typed `AuditUnavailable`, no allow
/// audit row lands, and no usable ticket comes into existence
/// (the raw ticket is never returned; once the sink recovers, a
/// fresh issue works and consumes normally, proving the failed
/// attempt minted nothing a caller could hold).
#[tokio::test]
async fn ticket_issue_failing_audit_sink_fails_closed_no_ticket() {
    let h = harness(true, false).await;
    let agent = make_agent(&h.auth, "viewer-failsink", &["session"]).await;
    let info = h
        .service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();
    // Arm the sink: the fail-closed allow-row append on the
    // issue path must fail before any ticket is minted.
    h.flaky.fail_next.store(true, Ordering::SeqCst);
    let res = h.service.issue_view_ticket_at(&agent, &info.id, T0).await;
    match res {
        Err(SessionError::AuditUnavailable(_)) => {}
        other => panic!("expected fail-closed AuditUnavailable, got {other:?}"),
    }
    let rows = audit_rows(&h.store).await;
    assert!(
        !rows
            .iter()
            .any(|r| r.action == "session.view.ticket_issue" && r.decision == "allow"),
        "no allow row may land when the sink fails: {rows:?}"
    );
    assert!(
        !rows.iter().any(|r| r.action == "session.view.ticket_issue"),
        "the failed append left no ticket-issue row at all: {rows:?}"
    );
    // Sink recovered (one-shot arm consumed): issue works and the
    // freshly minted ticket consumes exactly once.
    let issued = h
        .service
        .issue_view_ticket_at(&agent, &info.id, T0 + 1)
        .await
        .expect("issue succeeds once the sink recovers");
    let holder = h
        .service
        .consume_view_ticket_at(&issued.ticket, &info.id, T0 + 2)
        .await
        .expect("recovered-sink ticket consumes");
    assert_eq!(holder.id, agent.id);
    let _ = std::fs::remove_dir_all(&h.db_dir);
}
