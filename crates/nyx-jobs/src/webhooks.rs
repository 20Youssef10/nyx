//! Webhook registration validation + delivery dispatcher (Batch 3).
//!
//! Delivery is SSRF-guarded exactly like the fetch path: the target
//! host is resolved once, every answer is classified via
//! `nyx_fetch::check_resolved_ips` (always-denied ranges rejected
//! outright; private ranges only with the registration-time
//! `allow_private` entitlement, which REST/CLI only set when the
//! principal held `net:private`), and the connection is pinned to the
//! resolved addresses (`reqwest` resolve) with SNI verification intact.
//! Redirects are not followed.
//!
//! Secret storage (decision recorded Batch 3): the security spec
//! mandates HTTPS-only + SSRF-guarded delivery + the `webhook:register`
//! scope (§10, T11) but is silent on at-rest storage for the HMAC
//! secret. HMAC signing needs the key itself, so the plaintext secret
//! lives in the local DB file column `webhooks.secret` (local-first
//! trust boundary, documented tradeoff); `secret_hash` keeps a sha256
//! fingerprint. The secret is NEVER returned by any API/CLI listing.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use nyx_fetch::PrivateHostGrant;
use nyx_store::{DeliveryRecord, StateStore};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// Maximum delivery attempts per dispatch (brief: 5).
pub const MAX_ATTEMPTS: usize = 5;
/// Default backoff schedule between attempts (seconds): 1,2,4,8,16.
pub const DEFAULT_BACKOFF_SECS: [u64; 4] = [1, 2, 4, 8];
/// Dead-letter retention: deliveries older than this are swept in tick.
pub const DELIVERY_RETENTION_SECS: i64 = 7 * 24 * 3600;

/// Hex HMAC-SHA256 signature of `body` under `secret` (no prefix).
pub fn webhook_signature_hex(secret: &str, body: &[u8]) -> String {
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac accepts any key length");
    mac.update(body);
    let bytes = mac.finalize().into_bytes();
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Transport abstraction (fake in tests, reqwest in production).
#[async_trait::async_trait]
pub trait WebhookTransport: Send + Sync {
    /// POST `body` to `url` with `headers`; returns HTTP status.
    /// `allow_private` permits delivery to private-range addresses
    /// (registration-time entitlement, still always-denying
    /// link-local/metadata ranges via the shared classifier).
    async fn send(
        &self,
        url: &str,
        headers: &[(String, String)],
        body: &[u8],
        allow_private: bool,
    ) -> Result<u16, String>;
}

/// Production transport: resolve-once + classify + pinned-IP connect.
#[derive(Debug, Default)]
pub struct ReqwestTransport;

#[async_trait::async_trait]
impl WebhookTransport for ReqwestTransport {
    async fn send(
        &self,
        url: &str,
        headers: &[(String, String)],
        body: &[u8],
        allow_private: bool,
    ) -> Result<u16, String> {
        let parsed = url::Url::parse(url).map_err(|e| format!("invalid webhook url: {e}"))?;
        // Scheme re-asserted at delivery time (not just at
        // registration): stored rows can never deliver plaintext.
        if parsed.scheme() != "https" {
            return Err(format!(
                "webhook scheme must be https, got {}",
                parsed.scheme()
            ));
        }
        let host = parsed
            .host_str()
            .ok_or_else(|| "webhook url has no host".to_string())?
            .to_string();
        let port = parsed.port().unwrap_or(443);
        let addrs: Vec<std::net::SocketAddr> = tokio::time::timeout(
            Duration::from_secs(10),
            tokio::net::lookup_host((host.as_str(), port)),
        )
        .await
        .map_err(|_| "webhook dns: timed out after 10s".to_string())?
        .map_err(|e| format!("webhook dns: {e}"))?
        .collect();
        if addrs.is_empty() {
            return Err(format!("webhook dns: no addresses for {host}"));
        }
        let ips: Vec<IpAddr> = addrs.iter().map(|a| a.ip()).collect();
        let grants = if allow_private {
            vec![PrivateHostGrant {
                hosts: vec![host.clone()],
                reason: "webhook registration allow_private (net:private)".into(),
            }]
        } else {
            Vec::new()
        };
        nyx_fetch::check_resolved_ips(&host, &ips, &grants)
            .map_err(|e| format!("webhook ssrf guard: {e}"))?;
        // Pin ALL classified addresses (fetch-path parity): reqwest
        // may only connect to answers validated above.
        let pinned: Vec<std::net::SocketAddr> = addrs
            .iter()
            .map(|a| std::net::SocketAddr::new(a.ip(), 0))
            .collect();
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .resolve_to_addrs(&host, &pinned)
            .build()
            .map_err(|e| format!("webhook client: {e}"))?;
        let mut request = client.post(url);
        for (k, v) in headers {
            request = request.header(k.as_str(), v.as_str());
        }
        let response = request
            .body(body.to_vec())
            .send()
            .await
            .map_err(|e| format!("webhook send: {e}"))?;
        // Peer verification (fetch F-02 parity): the connected peer
        // must be among the validated addresses; an unavailable peer
        // address fails closed.
        match response.remote_addr() {
            Some(addr) if ips.contains(&addr.ip()) => {}
            Some(addr) => {
                return Err(format!(
                    "webhook peer {host}: connected peer {} was not among the validated addresses {ips:?}",
                    addr.ip()
                ));
            }
            None => {
                return Err(format!(
                    "webhook peer {host}: connected peer address unavailable, cannot verify pin"
                ));
            }
        }
        Ok(response.status().as_u16())
    }
}

/// Dispatcher configuration.
#[derive(Debug, Clone)]
pub struct DispatchConfig {
    /// Sleep before attempts 2..=5 (seconds). Tests pass zeros.
    pub backoff_secs: Vec<u64>,
}

impl Default for DispatchConfig {
    fn default() -> Self {
        DispatchConfig {
            backoff_secs: DEFAULT_BACKOFF_SECS.to_vec(),
        }
    }
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::fill(&mut buf);
    let mut out = String::with_capacity(bytes * 2);
    for b in &buf {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Deliver `event` with JSON `payload` to every subscribed enabled
/// webhook. One `deliveries` row per (webhook, dispatch) attempt-chain,
/// updated after each attempt; `delivered_at` set on the first 2xx.
/// Returns the number of successful deliveries. Store errors abort the
/// dispatch with `Err` (callers treat emission as best-effort).
pub async fn dispatch_event<S: StateStore>(
    store: &S,
    transport: &dyn WebhookTransport,
    event: &str,
    payload: &serde_json::Value,
    cfg: &DispatchConfig,
    now: i64,
) -> Result<usize, String> {
    let hooks = store
        .list_webhooks()
        .await
        .map_err(|e| format!("list webhooks: {e}"))?;
    let body_text = payload.to_string();
    let body = body_text.as_bytes();
    let mut delivered = 0usize;
    for hook in hooks
        .iter()
        .filter(|h| h.enabled && h.events.iter().any(|e| e == event))
    {
        let delivery_id = format!("whd_{}", random_hex(8));
        store
            .create_delivery(&DeliveryRecord {
                id: delivery_id.clone(),
                webhook_id: hook.id.clone(),
                event: event.to_string(),
                payload_json: body_text.clone(),
                attempts: 0,
                last_status: 0,
                created_at: now,
                delivered_at: None,
            })
            .await
            .map_err(|e| format!("delivery insert: {e}"))?;
        let signature = webhook_signature_hex(&hook.secret, body);
        let headers: Vec<(String, String)> = vec![
            ("X-Nyx-Signature".into(), format!("sha256={signature}")),
            ("X-Nyx-Event".into(), event.to_string()),
            ("X-Nyx-Delivery-Id".into(), delivery_id.clone()),
            ("Content-Type".into(), "application/json".into()),
        ];
        let mut last_status: u16;
        let mut succeeded = false;
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                let wait = cfg.backoff_secs.get(attempt - 1).copied().unwrap_or(0);
                if wait > 0 {
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                }
            }
            match transport
                .send(&hook.url, &headers, body, hook.allow_private)
                .await
            {
                Ok(status) => {
                    last_status = status;
                    if (200..300).contains(&status) {
                        succeeded = true;
                        store
                            .update_delivery(
                                &delivery_id,
                                (attempt + 1) as i64,
                                i64::from(status),
                                Some(now),
                            )
                            .await
                            .map_err(|e| format!("delivery update: {e}"))?;
                        break;
                    }
                }
                Err(_) => {
                    last_status = 0;
                }
            }
            store
                .update_delivery(
                    &delivery_id,
                    (attempt + 1) as i64,
                    i64::from(last_status),
                    None,
                )
                .await
                .map_err(|e| format!("delivery update: {e}"))?;
        }
        if succeeded {
            delivered += 1;
        }
    }
    Ok(delivered)
}

/// Fire-and-forget emission (executor/monitor paths must not block on
/// retry backoff): spawns the dispatch; failures are dropped silently
/// (the deliveries rows remain the record).
pub fn emit_event_detached<S>(
    store: Arc<S>,
    transport: Arc<dyn WebhookTransport>,
    cfg: DispatchConfig,
    event: &'static str,
    payload: serde_json::Value,
    now: i64,
) where
    S: StateStore + Send + Sync + 'static,
{
    tokio::spawn(async move {
        let _ = dispatch_event(&*store, transport.as_ref(), event, &payload, &cfg, now).await;
    });
}

/// Dead-letter retention sweep (called from the serve scheduler tick).
pub async fn cleanup_old_deliveries<S: StateStore>(store: &S, now: i64) -> Result<u64, String> {
    store
        .delete_old_deliveries(now - DELIVERY_RETENTION_SECS)
        .await
        .map_err(|e| format!("delivery sweep: {e}"))
}

/// Validate a registration URL synchronously (scheme/host/literal-IP
/// class). DNS resolution checks happen in [`validate_webhook_target`].
pub fn validate_webhook_url(url: &str) -> Result<String, String> {
    let parsed = url::Url::parse(url).map_err(|e| format!("invalid webhook url: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("webhook url must use https (API registration is HTTPS-only)".into());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "webhook url has no host".to_string())?
        .to_string();
    Ok(host)
}

/// Full registration validation: https + host present + (for literal-IP
/// hosts and resolved answers) SSRF classification honoring the
/// registration-time `allow_private` entitlement.
pub async fn validate_webhook_target(url: &str, allow_private: bool) -> Result<(), String> {
    let host = validate_webhook_url(url)?;
    let parsed = url::Url::parse(url).map_err(|e| e.to_string())?;
    let port = parsed.port().unwrap_or(443);
    let ips: Vec<IpAddr> = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![ip]
    } else {
        tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|e| format!("webhook dns: {e}"))?
            .map(|a| a.ip())
            .collect()
    };
    let grants = if allow_private {
        vec![PrivateHostGrant {
            hosts: vec![host.clone()],
            reason: "webhook registration allow_private (net:private)".into(),
        }]
    } else {
        Vec::new()
    };
    nyx_fetch::check_resolved_ips(&host, &ips, &grants).map_err(|e| e.to_string())
}
