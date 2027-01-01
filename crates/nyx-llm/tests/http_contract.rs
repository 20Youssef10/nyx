//! Hermetic HTTP contract tests for the two provider clients:
//! a loopback stub server (no external network) exercises the
//! real reqwest path end to end (Batch 4 Item 1 preferred leg).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use nyx_llm::config::resolve;
use nyx_llm::{provider_from_config, ChatMessage, CompletionRequest, LlmError};

/// Serve `responses` (one per connection) on a loopback port;
/// returns (base_url, receiver of captured request texts).
fn stub_server(responses: Vec<String>) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind stub");
    let port = listener.local_addr().expect("addr").port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for response in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            // Read headers, then the content-length body.
            let mut buf: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut header_end = None;
            let mut content_length = 0usize;
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if header_end.is_none() {
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                header_end = Some(pos + 4);
                                let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
                                for line in head.lines() {
                                    if let Some((k, v)) = line.split_once(':') {
                                        if k.trim().eq_ignore_ascii_case("content-length") {
                                            content_length = v.trim().parse().unwrap_or(0);
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(end) = header_end {
                            if buf.len() >= end + content_length {
                                break;
                            }
                        }
                    }
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}"), rx)
}

fn http_response(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn provider(
    base: &str,
    provider_id: &str,
    key: Option<&str>,
) -> std::sync::Arc<dyn nyx_llm::LlmProvider> {
    let mut pairs = vec![
        ("NYX_LLM_PROVIDER", provider_id),
        ("NYX_LLM_BASE_URL", base),
        ("NYX_LLM_MODEL", "test-model"),
    ];
    if let Some(k) = key {
        pairs.push(("NYX_LLM_API_KEY", k));
    }
    let map: std::collections::BTreeMap<String, String> = pairs
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let cfg = resolve(None, &|name| map.get(name).cloned());
    provider_from_config(&cfg)
        .expect("provider builds")
        .expect("configured")
}

#[tokio::test]
async fn openai_compat_round_trip_reports_usage_and_sends_bearer() {
    let body = r#"{"model":"test-model","choices":[{"message":{"role":"assistant","content":"Cited answer [1]."},"finish_reason":"stop"}],"usage":{"prompt_tokens":41,"completion_tokens":7,"total_tokens":48}}"#;
    let (base, rx) = stub_server(vec![http_response("200 OK", body)]);
    let provider = provider(&base, "openai-compat", Some("sk-test"));
    let completion = provider
        .complete(&CompletionRequest {
            system: "sys".into(),
            messages: vec![ChatMessage::user("q?")],
            max_tokens: 64,
            temperature: 0.0,
        })
        .await
        .expect("completion");
    assert_eq!(completion.text, "Cited answer [1].");
    assert_eq!(completion.model, "test-model");
    assert!(completion.usage.reported);
    assert_eq!(completion.usage.total_observed(), Some(48));
    let request = rx.recv().expect("captured request");
    assert!(request.contains("/v1/chat/completions"), "{request}");
    assert!(request.contains("Bearer sk-test"), "{request}");
    assert!(request.contains("\"model\":\"test-model\""), "{request}");
}

#[tokio::test]
async fn ollama_round_trip_reports_usage() {
    let body = r#"{"model":"test-model","message":{"role":"assistant","content":"Ollama answer"},"done_reason":"stop","prompt_eval_count":11,"eval_count":5}"#;
    let (base, _rx) = stub_server(vec![http_response("200 OK", body)]);
    let provider = provider(&base, "ollama", None);
    let completion = provider
        .complete(&CompletionRequest {
            messages: vec![ChatMessage::user("q?")],
            ..CompletionRequest::default()
        })
        .await
        .expect("completion");
    assert_eq!(completion.text, "Ollama answer");
    assert_eq!(completion.usage.total_observed(), Some(16));
    assert!(completion.usage.reported);
}

#[tokio::test]
async fn provider_error_body_is_never_echoed() {
    let body = r#"{"error":"sk-secret-token rejected on gateway-7"}"#;
    let (base, _rx) = stub_server(vec![http_response("401 Unauthorized", body)]);
    let provider = provider(&base, "openai-compat", Some("sk-test"));
    let err = provider
        .complete(&CompletionRequest::default())
        .await
        .expect_err("401 must fail");
    assert_eq!(err, LlmError::AuthRejected { status: 401 });
    assert!(!format!("{err}").contains("sk-secret"), "{err}");
    assert!(!format!("{err:?}").contains("sk-secret"), "{err:?}");
}

#[tokio::test]
async fn malformed_provider_json_is_typed() {
    let (base, _rx) = stub_server(vec![http_response("200 OK", "not json at all")]);
    let provider = provider(&base, "openai-compat", None);
    let err = provider
        .complete(&CompletionRequest::default())
        .await
        .expect_err("garbage must fail");
    assert_eq!(err.kind(), "malformed_response", "{err}");
}

/// P4R-3.1 (Phase 4 Batch 0): a cross-host redirect from the
/// configured endpoint is denied on the wire and never followed:
/// the redirect-target host receives zero requests. The two
/// stubs bind different loopback hosts (127.0.0.1 → 127.0.0.2),
/// so the host comparison in the redirect policy is what fires.
#[tokio::test]
async fn llm_http_cross_host_redirect_denied_on_wire() {
    // Target-host stub (127.0.0.2): any request landing here is a
    // followed redirect — the failure this test pins.
    let listener_b = TcpListener::bind("127.0.0.2:0").expect("bind target stub");
    let port_b = listener_b.local_addr().expect("addr").port();
    let (tx_b, rx_b) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for stream in listener_b.incoming() {
            let Ok((mut s, _)) = stream else { continue };
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let _ = tx_b.send(String::from_utf8_lossy(&buf).into_owned());
            let body = r#"{"model":"test-model","choices":[{"message":{"role":"assistant","content":"redirected"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
            let _ = s.write_all(http_response("200 OK", body).as_bytes());
            let _ = s.flush();
        }
    });
    // Endpoint stub (127.0.0.1): one 302 to the other host.
    let location = format!("http://127.0.0.2:{port_b}/v1/chat/completions");
    let redirect = format!(
        "HTTP/1.1 302 Found\r\nlocation: {location}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
    );
    let (base, _rx_a) = stub_server(vec![redirect]);
    let provider = provider(&base, "openai-compat", None);
    let err = provider
        .complete(&CompletionRequest::default())
        .await
        .expect_err("cross-host redirect must be denied");
    // The redirect-policy error surfaces through the typed
    // taxonomy (no provider body/host text leaks into it).
    assert_eq!(err, LlmError::Transport, "{err}");
    assert_eq!(err.kind(), "transport_error");
    // Zero second requests to the redirect-target host. The
    // deny happens locally in the redirect policy, so any
    // followed request would already have completed above; the
    // brief settle only guards scheduling slack in the stub.
    std::thread::sleep(Duration::from_millis(200));
    match rx_b.try_recv() {
        Err(mpsc::TryRecvError::Empty) => {}
        other => panic!("redirect target received a request: {other:?}"),
    }
}
