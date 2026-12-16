//! F2-01 implicit-owner hardening: implicit owner applies only when
//! bind is loopback (state flag), peer address is loopback, Host is
//! loopback, and no Forwarded/X-Forwarded-* headers are present.
//! Bearer-auth mode is unaffected by forwarded/Host noise (keys
//! behind a proxy are the documented pattern).

use std::net::SocketAddr;
use std::path::PathBuf;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use nyx_iface::{Budget, CreatePrincipalRequest, PrincipalKind};
use nyx_server::{router_with_state, state_for, AppState};
use tower::ServiceExt as _;

const T0: i64 = 1_782_000_000;

fn temp_db(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("nyx-implicit-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

struct CallOpts {
    host: Option<String>,
    forwarded: Option<(&'static str, &'static str)>,
    bearer: Option<String>,
    peer: Option<SocketAddr>,
    raw_authz: Option<Vec<u8>>,
}

async fn call(state: &AppState, uri: &str, opts: &CallOpts) -> StatusCode {
    let mut builder = Request::builder().method("GET").uri(uri);
    if let Some(h) = &opts.host {
        builder = builder.header("host", h.as_str());
    }
    if let Some((k, v)) = opts.forwarded {
        builder = builder.header(k, v);
    }
    if let Some(b) = &opts.bearer {
        builder = builder.header("authorization", format!("Bearer {b}"));
    }
    if let Some(raw) = &opts.raw_authz {
        builder = builder.header(
            "authorization",
            axum::http::HeaderValue::from_bytes(raw).unwrap(),
        );
    }
    let mut request = builder.body(Body::empty()).unwrap();
    if let Some(peer) = opts.peer {
        request.extensions_mut().insert(ConnectInfo(peer));
    }
    router_with_state(state.clone())
        .oneshot(request)
        .await
        .unwrap()
        .status()
}

fn loopback_peer() -> SocketAddr {
    "127.0.0.1:55123".parse().unwrap()
}

#[tokio::test]
async fn implicit_owner_gate_matrix() {
    let db = temp_db("matrix");
    let state = state_for(&db, true).await.unwrap();

    let clean = CallOpts {
        host: Some("127.0.0.1:7410".to_string()),
        forwarded: None,
        bearer: None,
        peer: Some(loopback_peer()),
        raw_authz: None,
    };
    // All conditions hold -> implicit owner -> 200 on a real route.
    assert_eq!(
        call(&state, "/v1/jobs", &clean).await,
        StatusCode::OK,
        "loopback peer+host, no forwarded: implicit owner expected"
    );

    // Forwarded headers refuse implicit owner (proxy fronting).
    for (k, v) in [
        ("x-forwarded-for", "203.0.113.7"),
        ("x-forwarded-host", "example.com"),
        ("forwarded", "for=203.0.113.7"),
    ] {
        let opts = CallOpts {
            host: clean.host.clone(),
            forwarded: Some((k, v)),
            bearer: None,
            peer: Some(loopback_peer()),
            raw_authz: None,
        };
        assert_eq!(
            call(&state, "/v1/jobs", &opts).await,
            StatusCode::UNAUTHORIZED,
            "{k} must refuse implicit owner"
        );
    }

    // Non-loopback or missing Host refuses implicit owner.
    for host in [
        Some("evil.example".to_string()),
        Some("localhost.evil.example:7410".to_string()),
        None,
    ] {
        let opts = CallOpts {
            forwarded: None,
            bearer: None,
            peer: Some(loopback_peer()),
            raw_authz: None,
            host,
        };
        assert_eq!(
            call(&state, "/v1/jobs", &opts).await,
            StatusCode::UNAUTHORIZED,
            "non-loopback/missing Host must refuse implicit owner"
        );
    }

    // Loopback Host spellings all pass (localhost, [::1], 127.x).
    for host in ["localhost:7410", "[::1]:7410", "127.0.0.2:7410"] {
        let opts = CallOpts {
            host: Some(host.to_string()),
            forwarded: None,
            bearer: None,
            peer: Some(loopback_peer()),
            raw_authz: None,
        };
        assert_eq!(
            call(&state, "/v1/jobs", &opts).await,
            StatusCode::OK,
            "Host {host} is loopback"
        );
    }

    // Non-loopback peer refuses even with loopback Host (ConnectInfo
    // injected — oneshot has no real socket peer).
    let opts = CallOpts {
        host: Some("127.0.0.1:7410".to_string()),
        forwarded: None,
        bearer: None,
        peer: Some("10.0.0.9:55123".parse().unwrap()),
        raw_authz: None,
    };
    assert_eq!(
        call(&state, "/v1/jobs", &opts).await,
        StatusCode::UNAUTHORIZED,
        "non-loopback peer must refuse implicit owner"
    );

    // No ConnectInfo (in-process embedding) + loopback Host: trusted
    // local by construction.
    let opts = CallOpts {
        host: Some("127.0.0.1:7410".to_string()),
        forwarded: None,
        bearer: None,
        peer: None,
        raw_authz: None,
    };
    assert_eq!(call(&state, "/v1/jobs", &opts).await, StatusCode::OK);

    // /healthz stays public even with forwarded headers.
    let opts = CallOpts {
        host: Some("anything.example".to_string()),
        forwarded: Some(("x-forwarded-for", "203.0.113.7")),
        bearer: None,
        peer: Some("10.0.0.9:55123".parse().unwrap()),
        raw_authz: None,
    };
    assert_eq!(call(&state, "/healthz", &opts).await, StatusCode::OK);

    // Bearer mode unaffected: valid key + forwarded + foreign Host.
    let owner = state.auth.bootstrap_owner(T0).await.unwrap();
    let created = state
        .auth
        .create_principal(
            &CreatePrincipalRequest {
                name: "gate-agent".to_string(),
                kind: PrincipalKind::Agent,
                scopes: vec!["job".to_string()],
                budget: Budget::default(),
            },
            &owner,
            T0,
        )
        .await
        .unwrap();
    let opts = CallOpts {
        host: Some("api.example.internal".to_string()),
        forwarded: Some(("x-forwarded-for", "203.0.113.7")),
        bearer: Some(created.api_key),
        peer: Some("10.0.0.9:55123".parse().unwrap()),
        raw_authz: None,
    };
    assert_eq!(
        call(&state, "/v1/jobs", &opts).await,
        StatusCode::OK,
        "bearer auth behind a proxy must keep working"
    );

    // Non-UTF8 Authorization: present-but-invalid credential — must
    // NOT fall through to implicit owner (delta residual, Low), even
    // with loopback peer + Host and no forwarded headers.
    let opts = CallOpts {
        host: Some("127.0.0.1:7410".to_string()),
        forwarded: None,
        bearer: None,
        peer: Some(loopback_peer()),
        raw_authz: Some(vec![0xff, 0xfe, 0x00]),
    };
    assert_eq!(
        call(&state, "/v1/jobs", &opts).await,
        StatusCode::UNAUTHORIZED,
        "non-UTF8 Authorization must be an explicit 401, never implicit owner"
    );

    // Implicit owner OFF: headerless is 401 even when everything is
    // loopback-shaped.
    let db2 = temp_db("off");
    let state_off = state_for(&db2, false).await.unwrap();
    assert_eq!(
        call(&state_off, "/v1/jobs", &clean).await,
        StatusCode::UNAUTHORIZED
    );
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
    let _ = std::fs::remove_dir_all(db2.parent().unwrap());
}

#[tokio::test]
async fn implicit_owner_gate_real_listener() {
    // Production path: axum::serve with ConnectInfo populated by the
    // real socket peer. Forwarded header -> 401; clean -> 200.
    let db = temp_db("listener");
    let state = state_for(&db, true).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router_with_state(state).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    // Async client (blocking std IO would deadlock the current-thread
    // test runtime against the spawned server task).
    async fn raw_get(addr: SocketAddr, extra: &str) -> u16 {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req =
            format!("GET /v1/jobs HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n{extra}\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 2048];
        let read_loop = async {
            loop {
                match stream.read(&mut chunk).await {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        };
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), read_loop).await;
        let text = String::from_utf8_lossy(&buf);
        text.split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0)
    }

    assert_eq!(
        raw_get(addr, "").await,
        200,
        "clean loopback request -> implicit owner"
    );
    assert_eq!(
        raw_get(addr, "X-Forwarded-For: 203.0.113.7\r\n").await,
        401,
        "forwarded header over real socket -> refused"
    );
    server.abort();
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}
