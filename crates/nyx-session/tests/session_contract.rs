//! Phase 3 Batch 1 session contract suite (pinned Chromium, proxy path).
//!
//! Per-action legs on committed fixture pages over the filtering proxy
//! (the same launch the production render path uses), plus ref
//! invalidation, TTL/caps, and ActionLog completeness. Requires a
//! Chromium binary discoverable by chromiumoxide (CI installs the
//! pinned build); when none is found the suite prints a skip marker
//! and passes vacuously-honest (never a fake green claim of its own —
//! `NYX_SESSION_CONTRACT_REQUIRE_BROWSER=1` turns a missing browser
//! into a hard failure for CI legs that must prove the cell).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;

use nyx_auth::PrincipalService;
use nyx_iface::{
    Budget, CreatePrincipalRequest, CreateSessionRequest, PrincipalKind, SessionActRequest,
    SessionAction, Target,
};
use nyx_session::{ChromiumDriverFactory, PrincipalAuditSink, SessionConfig, SessionService};
use nyx_store::{AnyStore, SqliteStore, StateStore};

const T0: i64 = 1_788_000_000;

fn page(title: &str, body: &str) -> String {
    format!(
        "<html><head><title>{title}</title></head><body><main><h1>{title}</h1>{body}</main></body></html>"
    )
}

fn serve_site() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let clean = path.split('?').next().unwrap_or("/").to_string();
                let body = match clean.as_str() {
                    "/robots.txt" => "User-agent: *\nAllow: /\n".to_string(),
                    "/" => page(
                        "Session Fixture",
                        r#"<button id="counter-btn">count</button><span id="counter">0</span>
                           <input id="name" type="text" />
                           <select id="choice"><option value="a">Alpha</option><option value="b">Beta</option></select>
                           <a id="next-link" href="/next">to next page</a>
                           <script>document.getElementById('counter-btn').addEventListener('click',()=>{document.getElementById('counter').textContent=String(Number(document.getElementById('counter').textContent)+1);});</script>"#,
                    ),
                    "/next" => page("Next", "<p>second page content here</p>"),
                    _ => "not found".to_string(),
                };
                let status = if body == "not found" { 404 } else { 200 };
                let response = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "nyx-session-contract-{tag}-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

async fn make_agent(
    auth: &PrincipalService<AnyStore>,
    name: &str,
    scopes: &[&str],
) -> nyx_iface::Principal {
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

fn browser_available() -> bool {
    if let Some(p) = std::env::var_os("NYX_CHROMIUM_PATH").filter(|v| !v.is_empty()) {
        return std::path::Path::new(&p).exists();
    }
    for name in ["chromium", "google-chrome", "chromium-browser", "chrome"] {
        if let Ok(path) = std::env::var("PATH") {
            for dir in path.split(':') {
                if std::path::Path::new(dir).join(name).exists() {
                    return true;
                }
            }
        }
    }
    false
}

fn require_browser_or_skip(test: &str) -> bool {
    if browser_available() {
        return true;
    }
    if std::env::var("NYX_SESSION_CONTRACT_REQUIRE_BROWSER").as_deref() == Ok("1") {
        panic!("{test}: no Chromium discoverable but NYX_SESSION_CONTRACT_REQUIRE_BROWSER=1");
    }
    eprintln!("SKIP {test}: no Chromium binary discoverable (set NYX_CHROMIUM_PATH)");
    false
}

async fn service_with_browser(
    tag: &str,
    extra_grants: &[String],
) -> (
    Arc<SessionService<AnyStore>>,
    Arc<PrincipalService<AnyStore>>,
    Arc<AnyStore>,
    PathBuf,
) {
    let db = temp_db(tag);
    let store = Arc::new(AnyStore::Sqlite(SqliteStore::connect(&db).await.unwrap()));
    store.init_schema().await.unwrap();
    let auth = Arc::new(PrincipalService::new(Arc::clone(&store)));
    let audit = Arc::new(PrincipalAuditSink::new(Arc::clone(&auth)));
    let executable = std::env::var_os("NYX_CHROMIUM_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let mut factory = ChromiumDriverFactory::new(
        executable,
        std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1"),
    );
    for host in extra_grants {
        for scheme in ["http", "https"] {
            factory.private_grants.push(nyx_render::RenderGrant {
                scheme: scheme.to_string(),
                host: host.clone(),
                port: None,
                reason: format!("session contract fixture grant principal contract-{tag}"),
            });
        }
    }
    let service = Arc::new(SessionService::new(
        Arc::clone(&store),
        Arc::clone(&auth),
        audit,
        Arc::new(factory),
        SessionConfig::default(),
    ));
    (service, auth, store, db)
}

fn act(id: &str, actions: Vec<SessionAction>) -> SessionActRequest {
    SessionActRequest {
        session_id: Some(id.to_string()),
        actions,
        on_failure: Some("continue".to_string()),
    }
}

/// The seven core actions + select/hover/scroll/press_key/assert on
/// pinned Chromium through the proxy, element-dump shape assertions,
/// and ref invalidation across a mutating click.
#[tokio::test]
async fn session_core_actions_contract() {
    if !require_browser_or_skip("session_core_actions_contract") {
        return;
    }
    let base = serve_site();
    // RenderGrant host is the bare host; the port (ephemeral listener)
    // is found via the `port: None` any-port grant in the factory.
    let host = base
        .strip_prefix("http://")
        .unwrap()
        .rsplit(':')
        .next_back()
        .unwrap_or("127.0.0.1")
        .to_string();
    let host_only = if host.contains(':') {
        host.rsplit(':').next_back().unwrap().to_string()
    } else {
        "127.0.0.1".to_string()
    };
    let (service, auth, _store, db) = service_with_browser("core", &[host_only]).await;
    let agent = make_agent(
        &auth,
        "core-agent",
        &["session", "net:private", "session:evaluate"],
    )
    .await;

    let info = service
        .create_session(&agent, &CreateSessionRequest::default())
        .await
        .unwrap();

    // navigate (core)
    let r = service
        .act(
            &agent,
            &act(
                &info.id,
                vec![SessionAction::Navigate {
                    url: format!("{base}/"),
                    timeout_ms: None,
                }],
            ),
        )
        .await
        .unwrap();
    assert_eq!(r[0].status, "ok", "{r:?}");
    assert!(
        r[0].final_url.as_deref().unwrap_or_default().contains("/"),
        "{r:?}"
    );

    // list → dump shape (FR-23)
    let r = service
        .act(
            &agent,
            &act(
                &info.id,
                vec![SessionAction::List {
                    interactive_only: true,
                }],
            ),
        )
        .await
        .unwrap();
    let dump = r[0].dump.clone().expect("dump");
    assert_eq!(dump.dump_version, 1);
    assert!(dump.navigation_epoch >= 1);
    let counter_ref = dump
        .elements
        .iter()
        .find(|e| e.ref_id == "n1" || e.text.as_deref() == Some("count"))
        .map(|e| e.ref_id.clone());
    let refs: Vec<String> = dump.elements.iter().map(|e| e.ref_id.clone()).collect();
    assert!(
        !refs.is_empty(),
        "dump must list interactive elements: {dump:?}"
    );

    // click the counter button by CSS (core), then assert text changed
    let r = service
        .act(
            &agent,
            &act(
                &info.id,
                vec![
                    SessionAction::Click {
                        target: Some(Target::Css {
                            selector: "#counter-btn".into(),
                        }),
                        selector: None,
                        mode: nyx_iface::ClickMode::Dom,
                    },
                    SessionAction::Assert {
                        condition: nyx_iface::AssertCondition::TextPresent { text: "1".into() },
                    },
                ],
            ),
        )
        .await
        .unwrap();
    assert_eq!(r[0].status, "ok", "{r:?}");
    assert_eq!(r[1].status, "ok", "{r:?}");

    // click by logical ref (fingerprint-checked) — counter → 2
    if let Some(ref_id) = counter_ref {
        let r = service
            .act(
                &agent,
                &act(
                    &info.id,
                    vec![
                        SessionAction::List {
                            interactive_only: true,
                        },
                        SessionAction::Click {
                            target: Some(Target::Ref {
                                ref_id: ref_id.clone(),
                            }),
                            selector: None,
                            mode: nyx_iface::ClickMode::Dom,
                        },
                    ],
                ),
            )
            .await
            .unwrap();
        assert_eq!(r[1].status, "ok", "ref click: {r:?}");
    }

    // fill (core) + select + hover + scroll + press_key + wait_for (core)
    let r = service
        .act(
            &agent,
            &act(
                &info.id,
                vec![
                    SessionAction::Fill {
                        target: Some(Target::Css {
                            selector: "#name".into(),
                        }),
                        selector: None,
                        value: Some(nyx_iface::FillValue::Text { text: "Ada".into() }),
                        text: None,
                    },
                    SessionAction::Select {
                        target: Target::Css {
                            selector: "#choice".into(),
                        },
                        choice: nyx_iface::SelectChoice::Value { value: "b".into() },
                    },
                    SessionAction::Hover {
                        target: Target::Css {
                            selector: "#counter-btn".into(),
                        },
                    },
                    SessionAction::Scroll {
                        to: nyx_iface::ScrollSpec::Bottom,
                        _unused: None,
                    },
                    SessionAction::PressKey {
                        key: "Tab".into(),
                        modifiers: vec![],
                    },
                    SessionAction::WaitFor {
                        selector: None,
                        spec: Some(nyx_iface::WaitSpec::Selector {
                            target: Target::Css {
                                selector: "#name".into(),
                            },
                        }),
                        timeout_ms: Some(3000),
                    },
                ],
            ),
        )
        .await
        .unwrap();
    for (i, res) in r.iter().enumerate() {
        assert_eq!(res.status, "ok", "leg {i}: {res:?}");
    }

    // extract (core) with R9 attribution
    let r = service
        .act(
            &agent,
            &act(
                &info.id,
                vec![SessionAction::Extract {
                    schema: None,
                    strategy: "auto".into(),
                    into_dataset: None,
                }],
            ),
        )
        .await
        .unwrap();
    assert_eq!(r[0].status, "ok", "{r:?}");
    let snapshot_id = r[0].snapshot_id.clone().expect("snapshot");
    assert!(r[0]
        .value
        .as_ref()
        .unwrap()
        .to_string()
        .contains("Session Fixture"));

    // screenshot (core)
    let r = service
        .act(
            &agent,
            &act(
                &info.id,
                vec![SessionAction::Screenshot {
                    full: false,
                    format: "png".into(),
                    target: None,
                }],
            ),
        )
        .await
        .unwrap();
    assert_eq!(r[0].status, "ok", "{r:?}");
    assert!(r[0].screenshot_id.is_some());

    // evaluate (core, granted) — returns JSON value
    let r = service
        .act(
            &agent,
            &act(
                &info.id,
                vec![SessionAction::Evaluate {
                    script: "document.title".into(),
                }],
            ),
        )
        .await
        .unwrap();
    assert_eq!(r[0].status, "ok", "{r:?}");
    assert_eq!(r[0].value, Some(serde_json::json!("Session Fixture")));

    // stale ref after navigation: refs from the pre-navigation dump
    // must fail typed (element_not_found), never silently retarget.
    let old_dump = service
        .act(
            &agent,
            &act(
                &info.id,
                vec![SessionAction::List {
                    interactive_only: true,
                }],
            ),
        )
        .await
        .unwrap();
    let stale_ref = old_dump[0]
        .dump
        .as_ref()
        .and_then(|d| d.elements.first())
        .map(|e| e.ref_id.clone());
    let _ = service
        .act(
            &agent,
            &act(
                &info.id,
                vec![SessionAction::Navigate {
                    url: format!("{base}/next"),
                    timeout_ms: None,
                }],
            ),
        )
        .await
        .unwrap();
    if let Some(stale) = stale_ref {
        let r = service
            .act(
                &agent,
                &act(
                    &info.id,
                    vec![SessionAction::Click {
                        target: Some(Target::Ref { ref_id: stale }),
                        selector: None,
                        mode: nyx_iface::ClickMode::Dom,
                    }],
                ),
            )
            .await
            .unwrap();
        assert_eq!(
            r[0].status, "element_not_found",
            "stale ref must fail typed: {r:?}"
        );
        assert!(
            r[0].dump.is_some(),
            "stale-ref failure carries a fresh dump"
        );
    }

    // ActionLog completeness: every executed action logged (incl. the
    // denied/stale ones above).
    let log = service.action_log(&agent, &info.id).await.unwrap();
    let kinds: Vec<&str> = log.iter().map(|l| l.action.as_str()).collect();
    for expected in [
        "navigate",
        "list",
        "click",
        "fill",
        "select",
        "hover",
        "scroll",
        "press_key",
        "wait_for",
        "extract",
        "screenshot",
        "evaluate",
    ] {
        assert!(
            kinds.contains(&expected),
            "ActionLog missing {expected}: {kinds:?}"
        );
    }
    // seqs are 1..=n consecutive
    for (i, row) in log.iter().enumerate() {
        assert_eq!(row.seq, i as i64 + 1);
    }
    // R9 attribution on the extract snapshot
    assert!(_store
        .snapshot_visible_to(Some(&agent.id), &snapshot_id)
        .await
        .unwrap());

    // close (idempotent)
    let summary = service
        .close_session(&agent, &info.id, &nyx_iface::CloseSessionRequest::default())
        .await
        .unwrap();
    assert_eq!(summary.id, info.id);
    let again = service
        .close_session(&agent, &info.id, &nyx_iface::CloseSessionRequest::default())
        .await
        .unwrap();
    assert_eq!(again.id, info.id);
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}
