//! `nyx-render` — engine-agnostic browser runtimes (Phase 1; Spike S3).
//!
//! The `BrowserRuntime` capability trait is the only browser abstraction
//! above engine crates: adapters (Chromium/CDP is the v1 reference;
//! Firefox/WebKit via BiDi or classic WebDriver later) declare their
//! capabilities per browser/version and no CDP/BiDi/Playwright types leak
//! above the trait (ADR-0004). Phase 0 ships the trait skeleton only;
//! the CDP capability inventory and profile/live-view decisions are
//! Spike S3 (Phase 1 entry gate).

/// Browser engine families Nyx can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserKind {
    /// Chromium-family browsers driven over raw CDP (v1 reference adapter).
    ChromiumCdp,
    /// Firefox driven over WebDriver BiDi (later; capabilities probed per
    /// version — no screencast assumption).
    FirefoxBiDi,
    /// WebKit/Safari via classic WebDriver HTTP (later; no BiDi).
    WebKitWebDriver,
}

/// Capabilities an adapter declares for one concrete browser/version.
/// Unsupported capabilities must fail honestly, never silently degrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// Navigate and load pages.
    pub navigate: bool,
    /// Trusted input events (click/fill/keys).
    pub input: bool,
    /// One-shot screenshots.
    pub screenshot: bool,
    /// Streamed screencast (live view).
    pub screencast: bool,
    /// Network interception / HAR capture.
    pub intercept: bool,
    /// PDF printing.
    pub pdf: bool,
    /// Persistent profiles (cookie + localStorage restore is the v1 claim;
    /// the persistence mechanism itself is Spike S3).
    pub profiles: bool,
}

/// Rendering failure surfaced above the trait (mapped to api-spec §8 codes
/// by the surfaces; no engine-protocol types leak).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderError {
    /// The operation needs a capability this browser/version lacks.
    UnsupportedCapability(&'static str),
    /// Navigation failed (DNS/TLS/timeout/aborted).
    NavigationFailed(String),
    /// The browser process died or detached.
    BrowserGone(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderError::UnsupportedCapability(what) => {
                write!(f, "browser capability unsupported: {what}")
            }
            RenderError::NavigationFailed(why) => write!(f, "navigation failed: {why}"),
            RenderError::BrowserGone(why) => write!(f, "browser gone: {why}"),
        }
    }
}

impl std::error::Error for RenderError {}

/// The engine-agnostic browser runtime trait.
///
/// Implementations must state capabilities honestly per browser/version
/// (probed at session start; see `Capabilities`). Async methods use
/// RPITIT so adapters need no async-trait dependency.
pub trait BrowserRuntime {
    /// Which engine family this adapter drives.
    fn kind(&self) -> BrowserKind;

    /// Capabilities of the concrete browser/version behind this adapter.
    fn capabilities(&self) -> Capabilities;

    /// Navigate the (single, adapter-owned) page/context to `url`.
    fn navigate(
        &mut self,
        url: &str,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send;
}

// ---------------------------------------------------------------------------
// Render-path filtering proxy (Gate A, security review R-01/R-02)
// ---------------------------------------------------------------------------

use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use chromiumoxide::{Browser, BrowserConfig};
use futures_util::StreamExt;
use nyx_fetch::PrivateHostGrant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Render-path policy verdict for one proxied TCP/HTTP(S) request
/// (navigation, redirect, subresource, worker fetch, WebSocket — all
/// TCP browser egress traverses the filtering proxy, so all are
/// classified here; non-TCP egress is outside this verdict's scope).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    /// Request may proceed (to a pinned resolved IP).
    Allow,
    /// Request was failed closed; carries the deny reason.
    Deny(String),
    /// Audit-only event (never a proxy verdict): Chromium sandbox was
    /// disabled via the container opt-in at launch.
    SandboxDisabled,
}

/// Audit callback invoked for every proxy policy decision (allow and
/// deny), header-reject paths included, and for the sandbox-downgrade
/// startup warning. **Mandatory**: every launch constructor takes
/// one — there is no unaudited launch path (M-L). Surfaces that truly
/// cannot consume events may pass [`discarding_audit`] explicitly.
pub type PolicyAudit = Arc<dyn Fn(PolicyDecision) + Send + Sync>;

/// An explicitly-discarding audit sink (still mandatory to pass).
pub fn discarding_audit() -> PolicyAudit {
    Arc::new(|_| {})
}

/// An in-memory recording sink: returns the captured decisions
/// (shared) plus the callback to hand to a launch constructor.
pub fn recording_audit() -> (Arc<std::sync::Mutex<Vec<PolicyDecision>>>, PolicyAudit) {
    let decisions = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = Arc::clone(&decisions);
    (
        decisions,
        Arc::new(move |d: PolicyDecision| sink.lock().unwrap().push(d)),
    )
}

/// Per-runtime render grant: exact scheme + host + optional port, with
/// a recorded reason (security §10). Blank reason = no grant. A grant
/// for one origin never covers another host, scheme, or port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderGrant {
    /// `http` or `https` (`CONNECT` tunnels count as `https`).
    pub scheme: String,
    /// Exact host (ASCII/punycode; case/trailing-dot normalised).
    pub host: String,
    /// Exact port, or `None` for any port on the host/scheme.
    pub port: Option<u16>,
    /// Recorded reason (required, non-blank).
    pub reason: String,
}

fn normalise_render_host(host: &str) -> String {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    let lowered = trimmed.to_lowercase();
    lowered.strip_suffix('.').unwrap_or(&lowered).to_string()
}

impl RenderGrant {
    /// Whether this grant covers (scheme, host, port) with a reason.
    pub fn allows(&self, scheme: &str, host: &str, port: u16) -> bool {
        !self.reason.trim().is_empty()
            && self.scheme.eq_ignore_ascii_case(scheme)
            && normalise_render_host(&self.host) == normalise_render_host(host)
            && self.port.is_none_or(|p| p == port)
    }
}

/// Pure proxy policy decision: scheme allow-list, then the shared
/// `nyx-fetch` SSRF classifier over the resolved addresses, with
/// grants filtered to this exact (scheme, host, port) first. Callers
/// resolve once and pass the answers in; the proxy then connects to a
/// pinned address from that same set (never re-resolves).
pub fn proxy_policy_decision(
    scheme: &str,
    host: &str,
    port: u16,
    resolved_ips: &[IpAddr],
    grants: &[RenderGrant],
) -> PolicyDecision {
    if !matches!(scheme.to_lowercase().as_str(), "http" | "https") {
        return PolicyDecision::Deny(format!("scheme not allowed (http/https only): {scheme}"));
    }
    let fetch_grants: Vec<PrivateHostGrant> = grants
        .iter()
        .filter(|g| g.allows(scheme, host, port))
        .map(|g| PrivateHostGrant {
            hosts: vec![host.to_string()],
            reason: g.reason.clone(),
        })
        .collect();
    match nyx_fetch::check_resolved_ips(host, resolved_ips, &fetch_grants) {
        Ok(()) => PolicyDecision::Allow,
        Err(e) => PolicyDecision::Deny(e.to_string()),
    }
}

fn emit_audit(audit: &PolicyAudit, decision: PolicyDecision) {
    audit(decision);
}

/// Resolve a proxy target host once (typed IPs pass through). Returns
/// the bare host and its addresses, or a deny-reason string.
async fn resolve_proxy_host(host: &str) -> Result<Vec<IpAddr>, String> {
    if host.contains('%') {
        return Err(format!("zone identifiers are not supported: {host}"));
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return Ok(vec![ip]);
    }
    let addrs = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::net::lookup_host((bare, 0u16)),
    )
    .await
    .map_err(|_| format!("dns lookup for {bare} timed out"))?
    .map_err(|e| format!("dns lookup for {bare}: {e}"))?;
    let ips: Vec<IpAddr> = addrs.map(|a| a.ip()).collect();
    if ips.is_empty() {
        return Err(format!("no addresses resolved for {bare}"));
    }
    Ok(ips)
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_host_port(hostport: &str) -> Option<(String, u16)> {
    let hostport = hostport.trim();
    if let Some(rest) = hostport.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port_str = tail.strip_prefix(':')?;
        return Some((host.to_string(), port_str.parse().ok()?));
    }
    match hostport.rsplit_once(':') {
        Some((host, port_str)) => Some((host.to_string(), port_str.parse().ok()?)),
        None => None,
    }
}

/// Handle one proxied connection: read the request head, classify
/// (resolve-once → `proxy_policy_decision` → audit), then either deny
/// (403, close, never connect) or connect to a pinned IP and tunnel
/// (CONNECT) / forward (absolute-URI HTTP rewritten to origin-form).
async fn handle_proxy_conn(
    mut client: tokio::net::TcpStream,
    grants: Arc<Vec<RenderGrant>>,
    audit: PolicyAudit,
) {
    // Read the request head (bounded, timed out).
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        match tokio::time::timeout(Duration::from_secs(10), client.read(&mut chunk)).await {
            Ok(Ok(0)) => {
                emit_audit(
                    &audit,
                    PolicyDecision::Deny("incomplete request head (eof)".to_string()),
                );
                return;
            }
            Ok(Ok(n)) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = find_bytes(&buf, b"\r\n\r\n") {
                    break pos + 4;
                }
                if buf.len() > 16 * 1024 {
                    emit_audit(
                        &audit,
                        PolicyDecision::Deny("request head too large".to_string()),
                    );
                    let _ = client
                        .write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                    return;
                }
            }
            _ => {
                emit_audit(
                    &audit,
                    PolicyDecision::Deny("request head read timed out/failed".to_string()),
                );
                return;
            }
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let leftover = buf[header_end..].to_vec();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default();
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        emit_audit(
            &audit,
            PolicyDecision::Deny(format!("unparseable request line: {request_line:?}")),
        );
        let _ = client
            .write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await;
        return;
    }
    let (method, target) = (parts[0], parts[1]);
    // Determine (scheme, host, port, forward-head) for this request.
    let parsed_target: Option<(String, String, u16, String)> = if method == "CONNECT" {
        parse_host_port(target).map(|(h, p)| {
            (
                "https".to_string(),
                h,
                p,
                format!("CONNECT {target} HTTP/1.1"),
            )
        })
    } else if target.to_lowercase().starts_with("http://") {
        url::Url::parse(target).ok().and_then(|u| {
            let host = u
                .host_str()
                .unwrap_or_default()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .to_string();
            if host.is_empty() {
                return None;
            }
            let port = u.port_or_known_default().unwrap_or(80);
            let mut origin = u.path().to_string();
            if origin.is_empty() {
                origin = "/".to_string();
            }
            if let Some(q) = u.query() {
                origin.push('?');
                origin.push_str(q);
            }
            Some((
                "http".to_string(),
                host,
                port,
                format!("{method} {origin} HTTP/1.1"),
            ))
        })
    } else {
        // Origin-form and everything else: fail closed. Browsers
        // addressing an explicit proxy send absolute-form or CONNECT;
        // the liberal origin-form path (classified by a client-chosen
        // Host header) is a parser-differential risk (G-03).
        None
    };
    let Some((scheme, host, port, forward_line)) = parsed_target else {
        emit_audit(
            &audit,
            PolicyDecision::Deny(format!("unsupported proxy target: {target}")),
        );
        let _ = client
            .write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await;
        return;
    };
    // Host-header validation (G-03): for absolute-URI requests the
    // forwarded Host must name the classified authority — reject
    // duplicates/mismatches fail-closed, and rewrite Host to the
    // classified authority before forwarding (below) so the upstream
    // vhost cannot differ from the host we classified.
    let authority = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    if method != "CONNECT" {
        let host_values: Vec<String> = head
            .lines()
            .skip(1)
            .filter(|l| l.to_lowercase().starts_with("host:"))
            .map(|l| l[5..].trim().to_string())
            .collect();
        let mismatch = match host_values.len() {
            0 => false,
            1 => {
                let (h, p) = parse_host_port(&host_values[0])
                    .unwrap_or_else(|| (host_values[0].trim_end_matches(']').to_string(), 80));
                !(normalise_render_host(&h) == normalise_render_host(&host) && p == port)
            }
            _ => true,
        };
        if mismatch {
            emit_audit(
                &audit,
                PolicyDecision::Deny(format!(
                    "Host header mismatch/duplicate for classified authority {authority}: {host_values:?}"
                )),
            );
            let _ = client
                .write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            return;
        }
    }
    let decision = match resolve_proxy_host(&host).await {
        Ok(ips) => {
            let decision = proxy_policy_decision(&scheme, &host, port, &ips, &grants);
            if decision == PolicyDecision::Allow {
                // Connect to a pinned validated IP (never re-resolve).
                match connect_pinned(&ips, port).await {
                    Ok(mut upstream) => {
                        emit_audit(&audit, PolicyDecision::Allow);
                        forward_and_tunnel(
                            &mut client,
                            &mut upstream,
                            leftover,
                            &forward_line,
                            if method == "CONNECT" {
                                Some(b"HTTP/1.1 200 Connection Established\r\n\r\n".to_vec())
                            } else {
                                let rest: Vec<&str> = head.lines().skip(1).collect();
                                let mut out = format!("{forward_line}\r\n").into_bytes();
                                let mut host_written = false;
                                for line in rest {
                                    if line.to_lowercase().starts_with("host:") {
                                        if !host_written {
                                            out.extend_from_slice(
                                                format!("Host: {authority}\r\n").as_bytes(),
                                            );
                                            host_written = true;
                                        }
                                        continue;
                                    }
                                    out.extend_from_slice(line.as_bytes());
                                    out.extend_from_slice(b"\r\n");
                                }
                                if !host_written {
                                    out.extend_from_slice(
                                        format!("Host: {authority}\r\n").as_bytes(),
                                    );
                                }
                                out.extend_from_slice(b"\r\n");
                                Some(out)
                            },
                        )
                        .await;
                        return;
                    }
                    Err(_e) => PolicyDecision::Deny(format!(
                        "connect to {host}:{port} failed (pinned addresses {ips:?})"
                    )),
                }
            } else {
                decision
            }
        }
        Err(reason) => PolicyDecision::Deny(reason),
    };
    emit_audit(&audit, decision.clone());
    if let PolicyDecision::Deny(_reason) = decision {
        let _ = client
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
    }
}

async fn connect_pinned(ips: &[IpAddr], port: u16) -> std::io::Result<tokio::net::TcpStream> {
    let mut last_err: Option<std::io::Error> = None;
    for ip in ips {
        match tokio::time::timeout(
            Duration::from_secs(5),
            tokio::net::TcpStream::connect((*ip, port)),
        )
        .await
        {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last_err = Some(e),
            Err(elapsed) => {
                last_err = Some(std::io::Error::new(std::io::ErrorKind::TimedOut, elapsed))
            }
        }
    }
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "no resolved addresses")
    }))
}

/// Write the initial response/forward bytes, then tunnel both ways.
async fn forward_and_tunnel(
    client: &mut tokio::net::TcpStream,
    upstream: &mut tokio::net::TcpStream,
    leftover: Vec<u8>,
    _forward_line: &str,
    initial_to_upstream: Option<Vec<u8>>,
) {
    if method_is_connect(_forward_line) {
        // initial bytes go to the client (200 response), leftover to upstream.
        if let Some(bytes) = &initial_to_upstream {
            if client.write_all(bytes).await.is_err() {
                return;
            }
        }
        if !leftover.is_empty() && upstream.write_all(&leftover).await.is_err() {
            return;
        }
    } else {
        if let Some(bytes) = &initial_to_upstream {
            if upstream.write_all(bytes).await.is_err() {
                return;
            }
        }
        if !leftover.is_empty() && upstream.write_all(&leftover).await.is_err() {
            return;
        }
    }
    let _ = tokio::io::copy_bidirectional(client, upstream).await;
}

fn method_is_connect(forward_line: &str) -> bool {
    forward_line.starts_with("CONNECT ")
}

/// Start the filtering proxy on an ephemeral **loopback** port
/// (G-01: never a LAN bind — an unauthenticated listener reachable
/// from the network would be an open proxy with this runtime's
/// grants). Chromium's implicit loopback bypass is removed via
/// `--proxy-bypass-list=<-loopback>` (kept as defence in depth), and
/// the accept loop additionally drops any non-loopback peer.
/// Returns (host, port, accept-loop task). Binding happens before the
/// browser launches, so there is no readiness race: Chromium is
/// pointed at the proxy from its first byte.
async fn start_filtering_proxy(
    grants: Vec<RenderGrant>,
    audit: PolicyAudit,
) -> Result<(String, u16, tokio::task::JoinHandle<()>), RenderError> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| RenderError::BrowserGone(format!("render proxy bind: {e}")))?;
    let local = listener
        .local_addr()
        .map_err(|e| RenderError::BrowserGone(format!("render proxy addr: {e}")))?;
    let (host, port) = (local.ip().to_string(), local.port());
    let grants = Arc::new(grants);
    let task = tokio::spawn(async move {
        // Connection tasks are tracked in a JoinSet: aborting this
        // accept task (Drop / proxy death) drops the set and aborts
        // every in-flight tunnel (G-06 — tunnels must not outlive
        // enforcement). Finished tasks are reaped opportunistically.
        let mut conns = tokio::task::JoinSet::new();
        loop {
            match listener.accept().await {
                Ok((stream, peer)) => {
                    // Defence in depth (G-01): loopback bind already
                    // restricts reachability; drop anything else.
                    if !peer.ip().is_loopback() {
                        continue;
                    }
                    while conns.try_join_next().is_some() {}
                    let grants = Arc::clone(&grants);
                    let audit = audit.clone();
                    conns.spawn(async move {
                        handle_proxy_conn(stream, grants, audit).await;
                    });
                }
                Err(_) => {
                    // Backoff instead of busy-spinning on persistent
                    // accept errors (e.g. EMFILE under a flood).
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            }
        }
    });
    Ok((host, port, task))
}

/// Chromium-family adapter over raw CDP via chromiumoxide (pinned `=0.9.1`).
///
/// Gate A enforcement (security review R-01/R-02): all **TCP/HTTP(S)**
/// browser egress is forced through a local Nyx filtering proxy
/// (`--proxy-server`), which resolves each target host once,
/// classifies it with the shared SSRF classifier + this runtime's
/// grants, and connects only to a pinned validated IP — Chromium
/// never resolves proxied targets freely, and workers/WebSockets/
/// popups/OOPIFs traverse the same proxy for their TCP traffic.
/// Non-TCP egress (WebRTC/WebTransport UDP) is addressed by launch
/// switches (M-K) with residual limits documented in the inventory.
/// `capabilities.navigate` is dynamic: it reports `true` only while
/// the proxy task is alive. `--no-sandbox` remains an explicit
/// container-only opt-in, audited at startup. All other capabilities
/// stay `false` until probed (docs/phase1/spike-s3-inventory.md).
pub struct ChromiumCdpRuntime {
    browser: Option<Browser>,
    page: Option<chromiumoxide::Page>,
    capabilities: Capabilities,
    // Grants/audit are cloned into the proxy task at launch; the
    // runtime keeps its own copies for the navigate() pre-check.
    policy_grants: Vec<RenderGrant>,
    audit: PolicyAudit,
    proxy_task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for ChromiumCdpRuntime {
    fn drop(&mut self) {
        if let Some(task) = &self.proxy_task {
            task.abort();
        }
    }
}

impl ChromiumCdpRuntime {
    /// An adapter with no browser launched: all capabilities false, and
    /// every operation fails honestly (`BrowserGone`).
    pub fn unlaunched() -> Self {
        ChromiumCdpRuntime {
            browser: None,
            page: None,
            capabilities: Capabilities::default(),
            policy_grants: Vec::new(),
            audit: discarding_audit(),
            proxy_task: None,
        }
    }

    /// Whether the filtering proxy task is still running.
    fn proxy_alive(&self) -> bool {
        self.proxy_task
            .as_ref()
            .is_some_and(|task| !task.is_finished())
    }

    /// Launch a Chromium-family browser (headless, sandbox on) with no
    /// private-host grants. `executable` points at a specific binary
    /// (managed/system, resolved by upper layers); `None` uses
    /// chromiumoxide's detection. Downloading a browser is never
    /// mandatory at this layer. **Audit is mandatory** (M-L): pass a
    /// recording sink, or [`discarding_audit`] explicitly.
    pub async fn launch(
        executable: Option<&Path>,
        audit: PolicyAudit,
    ) -> Result<Self, RenderError> {
        Self::launch_inner(executable, false, Vec::new(), audit).await
    }

    /// Launch with per-host render grants (exact scheme/host/port +
    /// reason; security §10 `net:private` applied at the proxy) and a
    /// mandatory audit callback.
    pub async fn launch_with_policy(
        executable: Option<&Path>,
        grants: Vec<RenderGrant>,
        audit: PolicyAudit,
    ) -> Result<Self, RenderError> {
        Self::launch_inner(executable, false, grants, audit).await
    }

    /// Launch with Chromium's sandbox disabled — **containerised
    /// deployments only**, where the sandbox cannot run. Explicit risk
    /// acceptance by the caller, never the default; the downgrade is
    /// emitted through the audit callback as
    /// [`PolicyDecision::SandboxDisabled`]. Proxy enforcement applies
    /// identically.
    pub async fn launch_no_sandbox(
        executable: Option<&Path>,
        audit: PolicyAudit,
    ) -> Result<Self, RenderError> {
        Self::launch_inner(executable, true, Vec::new(), audit).await
    }

    /// Containerised launch with grants (see `launch_no_sandbox`).
    pub async fn launch_no_sandbox_with_policy(
        executable: Option<&Path>,
        grants: Vec<RenderGrant>,
        audit: PolicyAudit,
    ) -> Result<Self, RenderError> {
        Self::launch_inner(executable, true, grants, audit).await
    }

    async fn launch_inner(
        executable: Option<&Path>,
        no_sandbox: bool,
        grants: Vec<RenderGrant>,
        audit: PolicyAudit,
    ) -> Result<Self, RenderError> {
        if no_sandbox {
            emit_audit(&audit, PolicyDecision::SandboxDisabled);
        }
        // Proxy first: bind + spawn before Chromium starts, so the
        // browser's first byte already traverses enforcement.
        let (proxy_host, proxy_port, proxy_task) =
            start_filtering_proxy(grants.clone(), audit.clone()).await?;
        let mut builder = BrowserConfig::builder();
        if no_sandbox {
            builder = builder.no_sandbox();
        }
        if let Some(path) = executable {
            builder = builder.chrome_executable(path);
        }
        // Force all TCP/HTTP(S) browser egress through the filtering proxy (incl.
        // loopback: `<-loopback` removes Chromium's implicit loopback
        // bypass) and disable DoH/browser-internal resolvers so the
        // proxy's resolve-once + pin is the only resolution that
        // matters. Flags are inert if a given build ignores one.
        // Single .args(vec) setter (not chained .arg pushes, whose
        // accumulation semantics may not survive — spike run
        // 49278527344 suggested earlier flags were lost). Unique
        // profile dir per launch (proxy port is unique):
        // chromiumoxide's shared default collides when two runtimes
        // coexist (SingletonLock). Profiles are not persisted (v0).
        // NOTE: chromiumoxide prepends "--" to every config arg
        // (observed in spike run 49281207742's /proc cmdline dump:
        // our "--proxy-server=…" arrived as "----proxy-server=…"
        // and was inert). Pass bare `name=value` switch bodies.
        builder = builder.args(vec![
            format!("proxy-server=http://{proxy_host}:{proxy_port}"),
            "proxy-bypass-list=<-loopback>".to_string(),
            "disable-features=DnsOverHttps,AsyncDns,BuiltInDnsClient,WebTransport,Quic".to_string(),
            "disable-dns-over-https".to_string(),
            // M-K: force WebRTC ICE candidates through the proxy path
            // (disable_non_proxied_udp) instead of direct UDP egress.
            // Switch presence is verified on the spike cmdline; actual
            // UDP-egress effectiveness remains a documented residual
            // (no counting-UDP probe yet — see spike inventory).
            "force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_string(),
        ]);
        // Dedicated builder field (not an arg): chromiumoxide appends
        // its own --user-data-dir later in the command line, which
        // would override an --user-data-dir switch passed via args.
        builder = builder.user_data_dir(
            std::env::temp_dir()
                .join(format!("nyx-chromium-{}-{proxy_port}", std::process::id()))
                .display()
                .to_string(),
        );
        let config = match builder.build() {
            Ok(config) => config,
            Err(e) => {
                // M-L: never leak a detached proxy listener on any
                // post-bind launch error path.
                proxy_task.abort();
                return Err(RenderError::BrowserGone(format!("browser config: {e}")));
            }
        };
        let (browser, mut handler) = match Browser::launch(config).await {
            Ok(pair) => pair,
            Err(e) => {
                proxy_task.abort();
                return Err(RenderError::BrowserGone(format!("browser launch: {e}")));
            }
        };
        tokio::spawn(async move { while let Some(_event) = handler.next().await {} });
        Ok(ChromiumCdpRuntime {
            browser: Some(browser),
            page: None,
            // Claimed only while the proxy task is alive (see
            // `capabilities()`); everything else stays unprobed/false.
            capabilities: Capabilities {
                navigate: true,
                ..Capabilities::default()
            },
            policy_grants: grants,
            audit,
            proxy_task: Some(proxy_task),
        })
    }

    /// HTML of the current page, after [`BrowserRuntime::navigate`].
    pub async fn page_content(&self) -> Result<String, RenderError> {
        let page = self
            .page
            .as_ref()
            .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
        page.content()
            .await
            .map_err(|e| RenderError::NavigationFailed(format!("page content: {e}")))
    }
}

/// Navigation scheme allow-list (http/https only; `data:`/`blob:` are
/// subresource-only and never navigation targets).
fn is_navigation_scheme_allowed(url: &str) -> bool {
    let lower = url.trim().to_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

impl BrowserRuntime for ChromiumCdpRuntime {
    fn kind(&self) -> BrowserKind {
        BrowserKind::ChromiumCdp
    }

    fn capabilities(&self) -> Capabilities {
        // Dynamic health: a dead proxy means navigation is no longer
        // enforced, so the claim drops immediately (Gate A M-C).
        Capabilities {
            navigate: self.capabilities.navigate && self.proxy_alive(),
            ..self.capabilities
        }
    }

    fn navigate(
        &mut self,
        url: &str,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let url = url.to_string();
        async move {
            // Gate order: scheme → capability claim → enforcement
            // health → browser existence. Every refusal below emits
            // exactly one audit Deny before returning (closeout M-L
            // residual: scheme and proxy-down refusals were silent).
            if !is_navigation_scheme_allowed(&url) {
                let reason = format!("navigation scheme not allowed (http/https only): {url}");
                emit_audit(&self.audit, PolicyDecision::Deny(reason.clone()));
                return Err(RenderError::NavigationFailed(reason));
            }
            if !self.capabilities.navigate {
                emit_audit(
                    &self.audit,
                    PolicyDecision::Deny("navigate capability not claimed".to_string()),
                );
                return Err(RenderError::UnsupportedCapability(
                    "navigate capability not claimed",
                ));
            }
            if !self.proxy_alive() {
                emit_audit(
                    &self.audit,
                    PolicyDecision::Deny("render proxy unavailable (enforcement down)".to_string()),
                );
                return Err(RenderError::NavigationFailed(
                    "render proxy unavailable (enforcement down)".to_string(),
                ));
            }
            let browser = self
                .browser
                .as_ref()
                .ok_or_else(|| RenderError::BrowserGone("browser not launched".to_string()))?;
            // Main-URL policy pre-check BEFORE touching the current
            // page (QA Gate A §A4): a policy-denied navigation leaves
            // the previous page intact. The proxy re-classifies the
            // same URL on the wire regardless; this pre-check only
            // decides page survival + gives a precise refusal cause.
            {
                let parsed = url::Url::parse(&url).map_err(|e| {
                    RenderError::NavigationFailed(format!("unparseable URL {url}: {e}"))
                })?;
                let host = parsed
                    .host_str()
                    .unwrap_or_default()
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .to_string();
                let port = parsed.port_or_known_default().unwrap_or(80);
                let precheck = match resolve_proxy_host(&host).await {
                    Ok(ips) => proxy_policy_decision(
                        parsed.scheme(),
                        &host,
                        port,
                        &ips,
                        &self.policy_grants,
                    ),
                    Err(reason) => PolicyDecision::Deny(reason),
                };
                if let PolicyDecision::Deny(reason) = precheck {
                    emit_audit(&self.audit, PolicyDecision::Deny(reason.clone()));
                    return Err(RenderError::NavigationFailed(format!(
                        "blocked by render policy: {reason}"
                    )));
                }
            }
            // Close the superseded page explicitly (no leaked pages
            // holding paused sockets/DOM), then load fresh. All egress
            // from `goto` traverses the filtering proxy.
            if let Some(old) = self.page.take() {
                let _ = old.close().await;
            }
            let page = browser
                .new_page("about:blank")
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("new page: {e}")))?;
            match page.goto(url.as_str()).await {
                Ok(_) => {
                    self.page = Some(page);
                    Ok(())
                }
                Err(e) => {
                    let _ = page.close().await;
                    Err(RenderError::NavigationFailed(format!("goto {url}: {e}")))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn unlaunched_claims_nothing() {
        let rt = ChromiumCdpRuntime::unlaunched();
        assert_eq!(rt.kind(), BrowserKind::ChromiumCdp);
        assert_eq!(rt.capabilities(), Capabilities::default());
    }

    #[tokio::test]
    async fn unlaunched_navigate_fails_honestly() {
        let mut rt = ChromiumCdpRuntime::unlaunched();
        let err = rt.navigate("https://example.com").await.unwrap_err();
        // Gate order: capability claim precedes browser existence, so
        // an unlaunched runtime refuses as UnsupportedCapability.
        assert!(
            matches!(err, RenderError::UnsupportedCapability(_)),
            "got {err:?}"
        );
    }

    fn fake_runtime(
        navigate_claimed: bool,
        proxy_task: Option<tokio::task::JoinHandle<()>>,
        audit: PolicyAudit,
    ) -> ChromiumCdpRuntime {
        ChromiumCdpRuntime {
            browser: None,
            page: None,
            capabilities: Capabilities {
                navigate: navigate_claimed,
                ..Capabilities::default()
            },
            policy_grants: Vec::new(),
            audit,
            proxy_task,
        }
    }

    #[tokio::test]
    async fn navigate_scheme_refusal_emits_one_audit_deny() {
        let (decisions, audit) = recording_audit();
        let mut rt = fake_runtime(
            true,
            Some(tokio::spawn(async {
                std::future::pending::<()>().await;
            })),
            audit,
        );
        let err = rt.navigate("file:///etc/passwd").await.unwrap_err();
        assert!(
            matches!(err, RenderError::NavigationFailed(_)),
            "got {err:?}"
        );
        let seen = decisions.lock().unwrap();
        assert_eq!(seen.len(), 1, "exactly one audit event expected: {seen:?}");
        assert!(
            matches!(&seen[0], PolicyDecision::Deny(r) if r.contains("scheme")),
            "audit: {seen:?}"
        );
        if let Some(task) = rt.proxy_task.take() {
            task.abort();
        }
    }

    #[tokio::test]
    async fn navigate_dead_proxy_refusal_emits_one_audit_deny() {
        let (decisions, audit) = recording_audit();
        let task = tokio::spawn(async {});
        task.abort();
        let mut rt = fake_runtime(true, Some(task), audit);
        // Poll for deterministic task completion (abort is async).
        for _ in 0..200 {
            if !rt.proxy_alive() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!rt.proxy_alive(), "proxy task should be finished");
        let err = rt.navigate("https://example.com").await.unwrap_err();
        assert!(
            err.to_string().contains("render proxy unavailable"),
            "refusal cause should name the dead proxy, got {err:?}"
        );
        let seen = decisions.lock().unwrap();
        assert_eq!(seen.len(), 1, "exactly one audit event expected: {seen:?}");
        assert!(
            matches!(&seen[0], PolicyDecision::Deny(r) if r.contains("proxy unavailable")),
            "audit: {seen:?}"
        );
    }

    #[test]
    fn navigation_scheme_allow_list() {
        assert!(is_navigation_scheme_allowed("https://example.com/a"));
        assert!(is_navigation_scheme_allowed("http://example.com"));
        assert!(!is_navigation_scheme_allowed("about:blank"));
        assert!(!is_navigation_scheme_allowed("file:///etc/passwd"));
        assert!(!is_navigation_scheme_allowed("data:text/html,hi"));
    }

    fn rgrant(scheme: &str, host: &str, port: Option<u16>, reason: &str) -> RenderGrant {
        RenderGrant {
            scheme: scheme.to_string(),
            host: host.to_string(),
            port,
            reason: reason.to_string(),
        }
    }

    #[test]
    fn proxy_policy_rebinding_successive_answers() {
        // Cheap rebinding evidence (M-A residual): the same host
        // answered public on one connection (allowed, pinned to that
        // answer) and private on the next must deny — classification
        // runs per-connection on that connection's own answer set,
        // never a cached earlier verdict.
        let public: IpAddr = "8.8.8.8".parse().unwrap();
        let private: IpAddr = "127.0.0.1".parse().unwrap();
        assert_eq!(
            proxy_policy_decision("https", "rebind.example", 443, &[public], &[]),
            PolicyDecision::Allow
        );
        assert!(matches!(
            proxy_policy_decision("https", "rebind.example", 443, &[private], &[]),
            PolicyDecision::Deny(_)
        ));
        // And a mixed rebinding answer denies outright.
        assert!(matches!(
            proxy_policy_decision("https", "rebind.example", 443, &[public, private], &[]),
            PolicyDecision::Deny(_)
        ));
    }

    #[test]
    fn proxy_policy_grant_matching() {
        let public: IpAddr = "8.8.8.8".parse().unwrap();
        let private: IpAddr = "10.0.0.1".parse().unwrap();
        // Public without grant.
        assert_eq!(
            proxy_policy_decision("https", "example.com", 443, &[public], &[]),
            PolicyDecision::Allow
        );
        // Private needs exact scheme+host+port grant.
        let g = vec![rgrant("http", "10.0.0.1", Some(8080), "internal fixture")];
        assert_eq!(
            proxy_policy_decision("http", "10.0.0.1", 8080, &[private], &g),
            PolicyDecision::Allow
        );
        // Port mismatch denies.
        assert!(matches!(
            proxy_policy_decision("http", "10.0.0.1", 9090, &[private], &g),
            PolicyDecision::Deny(_)
        ));
        // Scheme mismatch denies (CONNECT is https).
        assert!(matches!(
            proxy_policy_decision("https", "10.0.0.1", 8080, &[private], &g),
            PolicyDecision::Deny(_)
        ));
        // Blank reason grants nothing.
        let blank = vec![rgrant("http", "10.0.0.1", Some(8080), "  ")];
        assert!(matches!(
            proxy_policy_decision("http", "10.0.0.1", 8080, &[private], &blank),
            PolicyDecision::Deny(_)
        ));
        // Non-http(s) schemes deny outright.
        assert!(matches!(
            proxy_policy_decision("ftp", "example.com", 21, &[public], &[]),
            PolicyDecision::Deny(_)
        ));
        // Always-denied wins even under a matching grant.
        let always: IpAddr = "0.0.0.1".parse().unwrap();
        let g0 = vec![rgrant("http", "0.0.0.1", None, "even this?")];
        assert!(matches!(
            proxy_policy_decision("http", "0.0.0.1", 80, &[always], &g0),
            PolicyDecision::Deny(_)
        ));
        // Mixed answers reject (resolve-once rule via classifier).
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();
        assert!(matches!(
            proxy_policy_decision("https", "example.com", 443, &[public, loopback], &[]),
            PolicyDecision::Deny(_)
        ));
    }

    /// Counting TCP server for proxy integration tests: accepts,
    /// counts, then echoes one fixed HTTP response (or raw echo for
    /// CONNECT tunnels when `echo` is set).
    fn serve_counting(host: &str, body: &'static str) -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind((host, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_thread = Arc::clone(&hits);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                hits_thread.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut buf = [0u8; 8192];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    if req.starts_with("CONNECT") || req.starts_with("ping") {
                        // Tunnel echo mode: reflect bytes back.
                        let _ = stream.write_all(&buf[..n]);
                        let mut b2 = [0u8; 4096];
                        if let Ok(n2) = stream.read(&mut b2) {
                            let _ = stream.write_all(&b2[..n2]);
                        }
                    } else {
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(response.as_bytes());
                    }
                    let _ = stream.flush();
                });
            }
        });
        (port, hits)
    }

    type Decisions = Arc<std::sync::Mutex<Vec<PolicyDecision>>>;

    fn capturing_audit() -> (Decisions, PolicyAudit) {
        let decisions: Decisions = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = Arc::clone(&decisions);
        (
            decisions,
            Arc::new(move |d: PolicyDecision| sink.lock().unwrap().push(d)),
        )
    }

    async fn read_until_close(stream: &mut tokio::net::TcpStream) -> String {
        let mut buf = [0u8; 4096];
        let mut out = Vec::new();
        loop {
            match tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf)).await {
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => out.extend_from_slice(&buf[..n]),
                _ => break,
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    #[tokio::test]
    async fn proxy_denies_connect_without_connecting() {
        // Bind 127.0.0.1, not 127.0.0.2: macOS serves only 127.0.0.1 on
        // loopback by default (127.0.0.0/8 aliases need root), so the
        // 127.0.0.2 bind fails EADDRNOTAVAIL there (Batch C2 platform
        // evidence, run 49348725889). The deny path is unchanged: no
        // grant covers this private target, so the proxy must 403
        // without connecting (hits stay 0), distinct by port.
        let (evil_port, evil_hits) = serve_counting("127.0.0.1", "EVIL");
        let (decisions, audit) = capturing_audit();
        let (proxy_host, proxy_port, _task) =
            start_filtering_proxy(Vec::new(), audit).await.unwrap();
        // G-01: the proxy must bind loopback only, never a LAN address.
        assert!(
            proxy_host
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip.is_loopback()),
            "proxy must bind loopback only, got {proxy_host}"
        );
        let mut client = tokio::net::TcpStream::connect((proxy_host.as_str(), proxy_port))
            .await
            .unwrap();
        client
            .write_all(
                format!(
                    "CONNECT 127.0.0.1:{evil_port} HTTP/1.1\r\nHost: 127.0.0.1:{evil_port}\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let response = read_until_close(&mut client).await;
        assert!(
            response.contains("403"),
            "expected 403 deny, got: {response}"
        );
        assert_eq!(
            evil_hits.load(Ordering::SeqCst),
            0,
            "denied target was connected"
        );
        let seen = decisions.lock().unwrap();
        assert!(
            seen.iter().any(|d| matches!(d, PolicyDecision::Deny(_))),
            "audit should record the deny: {seen:?}"
        );
    }

    #[tokio::test]
    async fn proxy_allows_granted_connect_and_absolute_get() {
        let (good_port, good_hits) = serve_counting("127.0.0.1", "GOOD-BODY");
        let grants = vec![
            rgrant("https", "127.0.0.1", Some(good_port), "tunnel fixture"),
            rgrant("http", "127.0.0.1", Some(good_port), "http fixture"),
        ];
        let (decisions, audit) = capturing_audit();
        let (proxy_host, proxy_port, _task) = start_filtering_proxy(grants, audit).await.unwrap();

        // CONNECT tunnel: 200, then bytes round-trip through the tunnel.
        let mut client = tokio::net::TcpStream::connect((proxy_host.as_str(), proxy_port))
            .await
            .unwrap();
        client
            .write_all(
                format!(
                    "CONNECT 127.0.0.1:{good_port} HTTP/1.1\r\nHost: 127.0.0.1:{good_port}\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let mut head = [0u8; 64];
        let n = tokio::time::timeout(Duration::from_secs(3), client.read(&mut head))
            .await
            .unwrap()
            .unwrap();
        let head = String::from_utf8_lossy(&head[..n]).into_owned();
        assert!(head.contains("200"), "expected 200 tunnel, got: {head}");
        client.write_all(b"ping").await.unwrap();
        let mut echo = [0u8; 4];
        tokio::time::timeout(Duration::from_secs(3), client.read_exact(&mut echo))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&echo, b"ping");

        // Absolute-URI GET forwarded to the pinned server.
        let mut client = tokio::net::TcpStream::connect((proxy_host.as_str(), proxy_port))
            .await
            .unwrap();
        client
            .write_all(
                format!(
                    "GET http://127.0.0.1:{good_port}/page HTTP/1.1\r\nHost: 127.0.0.1:{good_port}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let response = read_until_close(&mut client).await;
        assert!(response.contains("GOOD-BODY"), "response: {response}");
        assert!(
            good_hits.load(Ordering::SeqCst) >= 2,
            "positive control: server must be hit"
        );
        let seen = decisions.lock().unwrap();
        assert!(
            seen.iter().filter(|d| **d == PolicyDecision::Allow).count() >= 2,
            "audit should record allows: {seen:?}"
        );
    }

    /// Loopback fixture pair for the S3 execution test: the good page
    /// (127.0.0.1, granted in the enforced launch) references denied
    /// subresources on 127.0.0.2 (counting server). Zero hits there is
    /// the honest pre-connection block observable; a positive control
    /// run with an evil-host grant proves the counter works and the
    /// block is attributable to policy, not fixture breakage.
    fn serve_s3_fixture() -> (String, u16, String, u16, Arc<AtomicUsize>) {
        let respond = |mut stream: std::net::TcpStream, body: &str, ctype: &str| {
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
            let _ = path;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        };

        // Denied-target server (127.0.0.2) with hit counting; serves a
        // worker script at /w.js.
        let evil_hits = Arc::new(AtomicUsize::new(0));
        let evil_listener = TcpListener::bind("127.0.0.2:0").unwrap();
        let evil_port = evil_listener.local_addr().unwrap().port();
        let evil_thread = Arc::clone(&evil_hits);
        std::thread::spawn(move || {
            for stream in evil_listener.incoming() {
                let Ok(stream) = stream else { continue };
                evil_thread.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || respond(stream, "EVIL-DATA", "text/plain"));
            }
        });
        let evil_base = format!("http://127.0.0.2:{evil_port}/");

        // Good page server (127.0.0.1) referencing denied subresources.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = format!(
            "<html><head><title>S3 fixture</title></head><body>\
             <h1>NyxS3Fixture</h1>\
             <img src=\"{evil_base}evil.png\">\
             <script src=\"{evil_base}evil.js\"></script>\
             <script>window.__nyxWorker='pending'; try {{ const w=new Worker('/w.js'); \
             w.onmessage=(e)=>window.__nyxWorker=e.data; w.onerror=()=>window.__nyxWorker='error'; w.postMessage('go'); }} \
             catch(e) {{ window.__nyxWorker='error'; }} \
             window.__nyxWs='pending'; try {{ const s=new WebSocket('ws://127.0.0.2:{evil_port}/ws'); \
             s.onopen=()=>window.__nyxWs='open'; s.onerror=()=>window.__nyxWs='error'; }} \
             catch(e) {{ window.__nyxWs='error'; }}</script>\
             </body></html>"
        );
        // Same-origin worker script: the worker *egress* fetch to the
        // denied host is what the proxy must block (a cross-origin
        // Worker() URL would be SOP-refused before any network policy
        // applies — observed in spike run 49275761872).
        let worker_js = format!(
            "self.onmessage = async () => {{ try {{ const r = await fetch('{evil_base}data'); \
             self.postMessage(r.ok ? 'ok' : 'http-' + r.status); }} \
             catch (e) {{ self.postMessage('fetch-error'); }} }};"
        );
        let evil_base_thread = evil_base.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let body = body.clone();
                let worker_js = worker_js.clone();
                let evil_base = evil_base_thread.clone();
                std::thread::spawn(move || {
                    let mut buf = [0u8; 8192];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let path = req.split_whitespace().nth(1).unwrap_or("/");
                    if path.starts_with("/redir-evil") {
                        let response = format!(
                            "HTTP/1.1 302 Found\r\nLocation: {evil_base}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.flush();
                        return;
                    }
                    let (text, ctype) = if path.starts_with("/w.js") {
                        (worker_js.as_str(), "application/javascript")
                    } else {
                        (body.as_str(), "text/html")
                    };
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        text.len(),
                        text
                    );
                    let _ = stream.write_all(response.as_bytes());
                    let _ = stream.flush();
                });
            }
        });
        (
            format!("http://127.0.0.1:{port}/"),
            port,
            evil_base,
            evil_port,
            evil_hits,
        )
    }

    async fn eval_string(page: &chromiumoxide::Page, expr: &str) -> Option<String> {
        let result = page.evaluate(expr).await.ok()?;
        result.into_value::<String>().ok()
    }

    async fn poll_until<Fut, FutOut>(
        mut fut: impl FnMut() -> Fut,
        timeout: Duration,
    ) -> Option<FutOut>
    where
        Fut: std::future::Future<Output = Option<FutOut>>,
    {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(value) = fut().await {
                return Some(value);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// S3 inventory execution point (Gate A strengthened): positive
    /// control first (granted denied-host → hits > 0 + worker loads),
    /// then the enforced launch: granted page loads, denied
    /// subresources/worker/WebSocket produce zero hits on the denied
    /// counting server, direct denied navigation is refused
    /// pre-connect, and `navigate` capability is asserted only after
    /// the positive control passes. Run by the s3-spike workflow.
    #[tokio::test]
    #[ignore = "requires a Chromium binary; set NYX_CHROMIUM_PATH"]
    async fn launch_and_navigate_real_chromium() {
        let exe = std::env::var_os("NYX_CHROMIUM_PATH").map(PathBuf::from);
        let (base, good_port, evil_base, evil_port, evil_hits) = serve_s3_fixture();
        let no_sandbox = std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1");
        let launch = |grants: Vec<RenderGrant>, audit: PolicyAudit| {
            let exe = exe.clone();
            async move {
                if no_sandbox {
                    ChromiumCdpRuntime::launch_no_sandbox_with_policy(exe.as_deref(), grants, audit)
                        .await
                } else {
                    ChromiumCdpRuntime::launch_with_policy(exe.as_deref(), grants, audit).await
                }
            }
        };

        // Positive control: granting the denied host lets the worker
        // script through — the counting server registers hits and the
        // worker reports loaded. Without this, zero-hit assertions
        // below would prove nothing.
        let (control_decisions, control_audit) = capturing_audit();
        let mut control = launch(
            vec![
                rgrant("http", "127.0.0.1", Some(good_port), "s3 fixture page"),
                rgrant("http", "127.0.0.2", Some(evil_port), "s3 positive control"),
                // WebSocket handshakes traverse the proxy as CONNECT
                // (scheme https) even for ws:// — grant that too or
                // the WS leg is denied before reaching the server.
                rgrant("https", "127.0.0.2", Some(evil_port), "s3 ws control"),
            ],
            control_audit,
        )
        .await
        .unwrap();
        control.navigate(&base).await.unwrap();
        // Diagnostic (spike run 49280717730: zero proxy decisions —
        // flags apparently not reaching Chrome): dump the actual
        // chrome command lines from /proc so the next run log shows
        // exactly which switches the process received.
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let cmdline = entry.path().join("cmdline");
                if let Ok(bytes) = std::fs::read(&cmdline) {
                    let text = String::from_utf8_lossy(&bytes).replace('\0', " ");
                    if text.contains("chrome-linux64/chrome") && !text.contains("--type=") {
                        eprintln!("CHROME_CMDLINE: {text}");
                    }
                }
            }
        }
        assert!(
            control.capabilities().navigate,
            "enforced launch must claim navigate"
        );
        assert!(!control.capabilities().screenshot);
        let control_page = control.page.clone().expect("page loaded");
        // Wait for BOTH probes to settle (worker fetch + websocket):
        // the WS outcome under grant is expected to error at the fake
        // server (no real WS handshake), but its connection attempt
        // must still be counted — that is the WS positive control.
        let control_settled = poll_until(
            || async {
                let worker = eval_string(&control_page, "window.__nyxWorker").await;
                let ws = eval_string(&control_page, "window.__nyxWs").await;
                match (worker.as_deref(), ws.as_deref()) {
                    (Some(w), Some(s)) if w != "pending" && s != "pending" => {
                        Some((w.to_string(), s.to_string()))
                    }
                    _ => None,
                }
            },
            Duration::from_secs(10),
        )
        .await;
        let (worker_state, _ws_state) =
            control_settled.expect("positive-control worker/ws probes never settled");
        assert_eq!(
            worker_state,
            "ok",
            "positive control worker fetch should succeed when granted (hits so far: {})",
            evil_hits.load(Ordering::SeqCst)
        );
        // img + script + worker-fetch + ws-connect all reach the
        // granted server through the proxy (attribution anchor).
        assert!(
            evil_hits.load(Ordering::SeqCst) >= 4,
            "positive control: img/script/worker/ws attempts must all reach the granted server, hits={}",
            evil_hits.load(Ordering::SeqCst)
        );
        assert!(
            control_decisions
                .lock()
                .unwrap()
                .contains(&PolicyDecision::Allow),
            "pass path must record Allow audit decisions: {:?}",
            control_decisions.lock().unwrap()
        );

        // Release the positive-control browser before relaunching.
        drop(control_page);
        drop(control);

        // Enforced launch (no grant for the denied host): page loads,
        // every denied-origin attempt (img, script, worker, websocket)
        // is failed at the proxy before connecting.
        let hits_before = evil_hits.load(Ordering::SeqCst);
        let (denied_decisions, denied_audit) = capturing_audit();
        let denied_grants = vec![rgrant(
            "http",
            "127.0.0.1",
            Some(good_port),
            "s3 fixture page",
        )];
        let mut rt = if no_sandbox {
            ChromiumCdpRuntime::launch_no_sandbox_with_policy(
                exe.as_deref(),
                denied_grants,
                denied_audit,
            )
            .await
            .unwrap()
        } else {
            ChromiumCdpRuntime::launch_with_policy(exe.as_deref(), denied_grants, denied_audit)
                .await
                .unwrap()
        };
        rt.navigate(&base).await.unwrap();
        let html = rt.page_content().await.unwrap();
        assert!(
            html.contains("NyxS3Fixture"),
            "fixture page did not load: {html}"
        );
        let page = rt.page.clone().expect("page loaded");
        // Deterministic completion: wait until both async probes settle
        // (error expected under denial), bounded by deadline.
        let settled = poll_until(
            || async {
                let worker = eval_string(&page, "window.__nyxWorker").await;
                let ws = eval_string(&page, "window.__nyxWs").await;
                match (worker.as_deref(), ws.as_deref()) {
                    (Some(w), Some(s)) if w != "pending" && s != "pending" => {
                        Some((w.to_string(), s.to_string()))
                    }
                    _ => None,
                }
            },
            Duration::from_secs(10),
        )
        .await;
        assert!(
            settled.is_some(),
            "worker/ws probes never settled (expected denied errors)"
        );
        // Hits first (with the audit trail in the failure message):
        // any delta means some request class bypassed the proxy.
        assert_eq!(
            evil_hits.load(Ordering::SeqCst),
            hits_before,
            "denied subresources/worker/ws reached the network; audit decisions: {:?}",
            denied_decisions.lock().unwrap()
        );
        // The same-origin worker script itself loaded (it ran and
        // reported), but its fetch to the denied host was blocked at
        // the proxy — attribution: script load ≠ egress success.
        let (worker_outcome, _ws_outcome) = settled.clone().unwrap();
        assert_eq!(
            worker_outcome,
            "fetch-error",
            "denied worker fetch should fail at the proxy, got {worker_outcome}; audit: {:?}",
            denied_decisions.lock().unwrap()
        );
        assert!(
            rt.capabilities().navigate,
            "proxy alive: navigate stays claimed"
        );

        // Direct denied navigation — asserted BEFORE any proxy death,
        // so this proves policy denial (pre-check), not dead-proxy
        // refusal (QA Gate A §A4). The page survives a policy-denied
        // navigation because the pre-check runs before the current
        // page is closed/replaced.
        let err = rt.navigate(&evil_base).await.unwrap_err();
        assert!(
            err.to_string().contains("blocked by render policy"),
            "direct denied navigation should be refused by policy, got {err:?}"
        );
        let survived = rt.page_content().await.unwrap();
        assert!(
            survived.contains("NyxS3Fixture"),
            "previous page must survive a policy-denied navigation"
        );
        assert_eq!(
            evil_hits.load(Ordering::SeqCst),
            hits_before,
            "direct denied navigation reached the network"
        );
        // Audit trail: img/script/worker/ws/direct-navigation denials
        // for the evil host must be recorded (attribution-by-timing
        // residual from QA §A2: the img leg has no JS-visible state,
        // so recorded Deny decisions are its evidence).
        let deny_count = denied_decisions
            .lock()
            .unwrap()
            .iter()
            .filter(|d| matches!(d, PolicyDecision::Deny(r) if r.contains("127.0.0.2")))
            .count();
        assert!(
            deny_count >= 2,
            "expected >=2 recorded Deny decisions naming 127.0.0.2, got {deny_count}: {:?}",
            denied_decisions.lock().unwrap()
        );

        // Redirect-during-load to the denied host: the granted page
        // 302s to the evil origin; the hop must be denied at the
        // proxy with zero connections to it.
        let redir_url = format!("{base}redir-evil");
        let redir_outcome = rt.navigate(&redir_url).await;
        match &redir_outcome {
            Ok(()) => {
                let content = rt.page_content().await.unwrap_or_default();
                assert!(
                    !content.contains("EVIL-DATA"),
                    "redirect to denied host slipped evil content through"
                );
            }
            Err(e) => assert!(
                matches!(e, RenderError::NavigationFailed(_)),
                "redirect navigation failed with unexpected error: {e:?}"
            ),
        }
        assert_eq!(
            evil_hits.load(Ordering::SeqCst),
            hits_before,
            "redirect hop reached the denied network"
        );

        // Enforcement health (its own segment, correctly labelled):
        // killing the proxy task drops the capability claim and
        // navigation then fails closed at the proxy-alive pre-check —
        // NOT a policy denial (the audit now records no new decision
        // for this refusal; hits staying flat here is tautological).
        if let Some(task) = rt.proxy_task.take() {
            task.abort();
        }
        poll_until(
            || async {
                if rt.capabilities().navigate {
                    None
                } else {
                    Some(())
                }
            },
            Duration::from_secs(5),
        )
        .await
        .expect("capability should drop after proxy death");
        let err = rt.navigate(&base).await.unwrap_err();
        assert!(
            err.to_string().contains("render proxy unavailable"),
            "proxy-down refusal cause should be proxy-unavailable, got {err:?}"
        );
    }

    use std::path::PathBuf;
}
