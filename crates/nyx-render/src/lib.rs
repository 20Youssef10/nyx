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
// Chromium/CDP reference adapter (v1; Spike S3 skeleton)
// ---------------------------------------------------------------------------

use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::fetch::{
    ContinueRequestParams, EnableParams, EventRequestPaused, FailRequestParams, RequestPattern,
};
use chromiumoxide::cdp::browser_protocol::network::ErrorReason;
use chromiumoxide::{Browser, BrowserConfig};
use futures_util::StreamExt;
use nyx_fetch::PrivateHostGrant;

/// Render-path policy verdict for one intercepted request URL
/// (navigation, redirect target, or subresource — all are classified
/// identically, security review M1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    /// Request may proceed.
    Allow,
    /// Request must fail closed; carries the deny reason.
    Deny(String),
}

/// Pure policy decision: scheme allow-list (http/https only), then the
/// `nyx-fetch` SSRF classifier over the resolved addresses — mixed
/// answers and always-denied ranges reject outright, grantable-denied
/// (private/loopback/link-local) addresses need a [`PrivateHostGrant`]
/// for this exact host. Hermetically testable: callers resolve once
/// and pass the answers in.
pub fn policy_decision(
    url: &str,
    resolved_ips: &[IpAddr],
    grants: &[PrivateHostGrant],
) -> PolicyDecision {
    let Ok(parsed) = url::Url::parse(url) else {
        return PolicyDecision::Deny(format!("unparseable URL: {url}"));
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return PolicyDecision::Deny(format!(
            "scheme not allowed (http/https only): {}",
            parsed.scheme()
        ));
    }
    let Some(host) = parsed.host_str() else {
        return PolicyDecision::Deny(format!("no host in URL: {url}"));
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match nyx_fetch::check_resolved_ips(host, resolved_ips, grants) {
        Ok(()) => PolicyDecision::Allow,
        Err(e) => PolicyDecision::Deny(e.to_string()),
    }
}

/// Resolve a URL's host once for the policy decision (typed IPs pass
/// through; names go through the system resolver under a 5s budget).
/// Returns the bare host and its addresses, or a deny reason string.
async fn resolve_for_policy(url: &str) -> Result<(String, Vec<IpAddr>), String> {
    let parsed = url::Url::parse(url).map_err(|e| e.to_string())?;
    let raw = parsed.host_str().ok_or("no host")?;
    if raw.contains('%') {
        return Err(format!("zone identifiers are not supported: {raw}"));
    }
    let host = raw
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok((host, vec![ip]));
    }
    let port = parsed.port_or_known_default().unwrap_or(80);
    let addrs = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await
    .map_err(|_| "dns lookup timed out".to_string())?
    .map_err(|e| format!("dns lookup for {host}: {e}"))?;
    let ips: Vec<IpAddr> = addrs.map(|a| a.ip()).collect();
    if ips.is_empty() {
        return Err(format!("no addresses resolved for {host}"));
    }
    Ok((host, ips))
}

/// Chromium-family adapter over raw CDP via chromiumoxide (pinned `=0.9.1`).
///
/// Navigation is enforceable only through the CDP Fetch interception
/// installed by `navigate` (security review M1): every request the
/// browser makes — main navigation, redirects, subresources, workers —
/// is paused, policy-checked via [`policy_decision`] (fail-closed:
/// block on deny, DNS failure, or policy error), and only then
/// continued or failed. There is no navigation path that bypasses
/// interception, which is what makes `capabilities.navigate = true`
/// honest. All other capabilities stay `false` until probed
/// (docs/phase1/spike-s3-inventory.md). `--no-sandbox` is available
/// only through the explicit container opt-in
/// ([`ChromiumCdpRuntime::launch_no_sandbox`]), never by default.
pub struct ChromiumCdpRuntime {
    browser: Option<Browser>,
    page: Option<chromiumoxide::Page>,
    capabilities: Capabilities,
    policy_grants: Vec<PrivateHostGrant>,
    intercept_task: Option<tokio::task::JoinHandle<()>>,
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
            intercept_task: None,
        }
    }

    /// Launch a Chromium-family browser (headless, sandbox on) with no
    /// private-host grants (private/loopback render targets denied).
    /// `executable` points at a specific Chrome/Chromium binary
    /// (managed runtime or system install, resolved by upper layers);
    /// `None` uses chromiumoxide's own detection. Downloading a browser
    /// is never mandatory at this layer — callers decide
    /// managed/system/remote (`nyx doctor`).
    ///
    /// `capabilities.navigate` is `true` because navigation exists only
    /// behind the Fetch interception policy in `navigate`; every other
    /// capability remains `false` until probed.
    pub async fn launch(executable: Option<&Path>) -> Result<Self, RenderError> {
        Self::launch_inner(executable, false, Vec::new()).await
    }

    /// Launch with per-host private-target grants for the render policy
    /// (security §10 `net:private`: exact hosts + recorded reasons,
    /// re-checked per intercepted request).
    pub async fn launch_with_policy(
        executable: Option<&Path>,
        grants: Vec<PrivateHostGrant>,
    ) -> Result<Self, RenderError> {
        Self::launch_inner(executable, false, grants).await
    }

    /// Launch with Chromium's sandbox disabled — **containerised
    /// deployments only**, where the sandbox cannot run. This is an
    /// explicit risk acceptance by the caller (a browser exploit then
    /// reaches the container boundary directly), never the default and
    /// never presented as safe for untrusted rendering. The Fetch
    /// interception policy applies identically.
    pub async fn launch_no_sandbox(executable: Option<&Path>) -> Result<Self, RenderError> {
        Self::launch_inner(executable, true, Vec::new()).await
    }

    /// Containerised-deployment launch with per-host policy grants
    /// (see [`ChromiumCdpRuntime::launch_no_sandbox`] for the sandbox
    /// risk acceptance; Fetch interception policy applies identically).
    pub async fn launch_no_sandbox_with_policy(
        executable: Option<&Path>,
        grants: Vec<PrivateHostGrant>,
    ) -> Result<Self, RenderError> {
        Self::launch_inner(executable, true, grants).await
    }

    async fn launch_inner(
        executable: Option<&Path>,
        no_sandbox: bool,
        grants: Vec<PrivateHostGrant>,
    ) -> Result<Self, RenderError> {
        let mut builder = BrowserConfig::builder();
        if no_sandbox {
            builder = builder.no_sandbox();
        }
        if let Some(path) = executable {
            builder = builder.chrome_executable(path);
        }
        let config = builder
            .build()
            .map_err(|e| RenderError::BrowserGone(format!("browser config: {e}")))?;
        let (browser, mut handler) = Browser::launch(config)
            .await
            .map_err(|e| RenderError::BrowserGone(format!("browser launch: {e}")))?;
        tokio::spawn(async move { while let Some(_event) = handler.next().await {} });
        Ok(ChromiumCdpRuntime {
            browser: Some(browser),
            page: None,
            // navigate is claimed only because navigate() installs
            // fail-closed Fetch interception before any navigation;
            // everything else stays unprobed/false (M1/S3).
            capabilities: Capabilities {
                navigate: true,
                ..Capabilities::default()
            },
            policy_grants: grants,
            intercept_task: None,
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

/// Spawn the per-page Fetch interception loop: every paused request is
/// resolved once, policy-checked, and continued or failed (fail-closed
/// on deny, DNS failure, or policy error). Runs until aborted (next
/// navigation) or the page's event stream ends.
fn spawn_interception(
    page: chromiumoxide::Page,
    grants: Vec<PrivateHostGrant>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut events = match page.event_listener::<EventRequestPaused>().await {
            Ok(events) => events,
            Err(_) => return,
        };
        while let Some(event) = events.next().await {
            let decision = match resolve_for_policy(&event.request.url).await {
                Ok((_host, ips)) => policy_decision(&event.request.url, &ips, &grants),
                Err(reason) => PolicyDecision::Deny(reason),
            };
            match decision {
                PolicyDecision::Allow => {
                    if let Ok(cmd) = ContinueRequestParams::builder()
                        .request_id(event.request_id.clone())
                        .build()
                    {
                        let _ = page.execute(cmd).await;
                    }
                }
                PolicyDecision::Deny(_reason) => {
                    if let Ok(cmd) = FailRequestParams::builder()
                        .request_id(event.request_id.clone())
                        .error_reason(ErrorReason::BlockedByClient)
                        .build()
                    {
                        let _ = page.execute(cmd).await;
                    }
                }
            }
        }
    })
}

impl BrowserRuntime for ChromiumCdpRuntime {
    fn kind(&self) -> BrowserKind {
        BrowserKind::ChromiumCdp
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn navigate(
        &mut self,
        url: &str,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let url = url.to_string();
        async move {
            let browser = self
                .browser
                .as_ref()
                .ok_or_else(|| RenderError::BrowserGone("browser not launched".to_string()))?;
            if !is_navigation_scheme_allowed(&url) {
                return Err(RenderError::NavigationFailed(format!(
                    "navigation scheme not allowed (http/https only): {url}"
                )));
            }
            // Pre-check the main URL before the browser touches it
            // (defence in depth; interception below re-checks every
            // request including this one).
            let main_decision = match resolve_for_policy(&url).await {
                Ok((_host, ips)) => policy_decision(&url, &ips, &self.policy_grants),
                Err(reason) => PolicyDecision::Deny(reason),
            };
            if let PolicyDecision::Deny(reason) = main_decision {
                return Err(RenderError::NavigationFailed(format!(
                    "blocked by render policy: {reason}"
                )));
            }
            // Fresh blank page, Fetch interception on, listener task
            // running — only then navigate, so no request (main,
            // redirect, subresource, worker) can escape classification.
            let page = browser
                .new_page("about:blank")
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("new page: {e}")))?;
            let pattern = RequestPattern::builder().url_pattern("*").build();
            let enable = EnableParams::builder().patterns(vec![pattern]).build();
            page.execute(enable)
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("fetch enable: {e}")))?;
            if let Some(old) = self.intercept_task.take() {
                old.abort();
            }
            self.intercept_task =
                Some(spawn_interception(page.clone(), self.policy_grants.clone()));
            page.goto(url.as_str())
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("goto {url}: {e}")))?;
            self.page = Some(page);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(matches!(err, RenderError::BrowserGone(_)), "got {err:?}");
    }

    #[test]
    fn navigation_scheme_allow_list() {
        assert!(is_navigation_scheme_allowed("https://example.com/a"));
        assert!(is_navigation_scheme_allowed("http://example.com"));
        assert!(!is_navigation_scheme_allowed("about:blank"));
        assert!(!is_navigation_scheme_allowed("file:///etc/passwd"));
        assert!(!is_navigation_scheme_allowed("data:text/html,hi"));
    }

    fn grant(host: &str) -> Vec<PrivateHostGrant> {
        vec![PrivateHostGrant {
            hosts: vec![host.to_string()],
            reason: "hermetic policy test".to_string(),
        }]
    }

    #[test]
    fn policy_decision_public_and_grants() {
        let public: IpAddr = "8.8.8.8".parse().unwrap();
        assert_eq!(
            policy_decision("https://example.com/a", &[public], &[]),
            PolicyDecision::Allow
        );
        // Private needs the exact-host grant.
        let private: IpAddr = "10.0.0.1".parse().unwrap();
        assert!(matches!(
            policy_decision("http://10.0.0.1/x", &[private], &[]),
            PolicyDecision::Deny(_)
        ));
        assert_eq!(
            policy_decision("http://10.0.0.1/x", &[private], &grant("10.0.0.1")),
            PolicyDecision::Allow
        );
        assert!(matches!(
            policy_decision("http://10.0.0.1/x", &[private], &grant("example.com")),
            PolicyDecision::Deny(_)
        ));
        // Always-denied wins even under a grant.
        let this_network: IpAddr = "0.0.0.1".parse().unwrap();
        assert!(matches!(
            policy_decision("http://0.0.0.1/x", &[this_network], &grant("0.0.0.1")),
            PolicyDecision::Deny(_)
        ));
        // Mixed answers reject (resolve-once rule).
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();
        assert!(matches!(
            policy_decision("https://example.com/", &[public, loopback], &[]),
            PolicyDecision::Deny(_)
        ));
    }

    #[test]
    fn policy_decision_schemes_and_targets() {
        let public: IpAddr = "8.8.8.8".parse().unwrap();
        for url in [
            "file:///etc/passwd",
            "data:text/html,hi",
            "ws://example.com/socket",
            "ftp://example.com/x",
        ] {
            assert!(
                matches!(
                    policy_decision(url, &[public], &[]),
                    PolicyDecision::Deny(_)
                ),
                "{url} must be denied"
            );
        }
        // Redirect/subresource-shaped targets are classified by their
        // own URL + addresses, never by the referrer: a grant for the
        // origin host does not cover a link-local redirect target.
        let metadata: IpAddr = "169.254.169.254".parse().unwrap();
        assert!(matches!(
            policy_decision(
                "http://169.254.169.254/latest/meta-data/",
                &[metadata],
                &grant("example.com")
            ),
            PolicyDecision::Deny(_)
        ));
        assert_eq!(
            policy_decision(
                "http://169.254.169.254/latest/meta-data/",
                &[metadata],
                &grant("169.254.169.254")
            ),
            PolicyDecision::Allow
        );
    }

    /// Loopback fixture pair for the S3 execution test: the good page
    /// (127.0.0.1, granted) references a subresource on 127.0.0.2 (NOT
    /// granted — a different exact host), whose server counts hits.
    /// Zero hits on the denied server is the honest observable that
    /// Fetch interception failed the request before any connection:
    /// `page_content()` alone cannot prove it, because the serialised
    /// DOM still contains the blocked tag's own markup (observed in
    /// spike run 49262087271).
    fn serve_s3_fixture() -> (
        String,
        String,
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let respond = |mut stream: std::net::TcpStream, body: &str| {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        };

        // Denied-target server first so the good page can reference it.
        let evil_hits = std::sync::Arc::new(AtomicUsize::new(0));
        let evil_listener = TcpListener::bind("127.0.0.2:0").unwrap();
        let evil_port = evil_listener.local_addr().unwrap().port();
        let evil_hits_thread = std::sync::Arc::clone(&evil_hits);
        std::thread::spawn(move || {
            for stream in evil_listener.incoming() {
                let Ok(stream) = stream else { continue };
                evil_hits_thread.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    respond(stream, "<html><body>EVIL-SHOULD-NOT-LOAD</body></html>")
                });
            }
        });
        let evil_base = format!("http://127.0.0.2:{evil_port}/");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = format!(
            "<html><head><title>S3 fixture</title></head><body>\
             <h1>NyxS3Fixture</h1>\
             <img src=\"{evil_base}evil.png\">\
             <script src=\"{evil_base}evil.js\"></script>\
             </body></html>"
        );
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let body = body.clone();
                std::thread::spawn(move || respond(stream, &body));
            }
        });
        (format!("http://127.0.0.1:{port}/"), evil_base, evil_hits)
    }

    /// S3 inventory execution point: `NYX_CHROMIUM_PATH=/path/to/chrome
    /// cargo test -p nyx-render -- --ignored` (the s3-spike CI workflow
    /// downloads a pinned Chrome-for-Testing build and runs exactly
    /// this; see docs/phase1/spike-s3-inventory.md).
    #[tokio::test]
    #[ignore = "requires a Chromium binary; set NYX_CHROMIUM_PATH"]
    async fn launch_and_navigate_real_chromium() {
        let exe = std::env::var_os("NYX_CHROMIUM_PATH").map(PathBuf::from);
        let (base, evil_base, evil_hits) = serve_s3_fixture();
        // Containerised spike runners (GitHub Actions) have no usable
        // Chromium sandbox (zygote exits 134); the workflow opts in via
        // NYX_CHROMIUM_NO_SANDBOX=1 — the documented container-only
        // risk acceptance, scoped to the throwaway spike cell.
        let mut rt = if std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1") {
            ChromiumCdpRuntime::launch_no_sandbox_with_policy(exe.as_deref(), grant("127.0.0.1"))
                .await
                .unwrap()
        } else {
            ChromiumCdpRuntime::launch_with_policy(exe.as_deref(), grant("127.0.0.1"))
                .await
                .unwrap()
        };
        // M1: navigate is claimed only behind Fetch interception; every
        // other capability stays unprobed/false.
        assert!(rt.capabilities().navigate);
        assert!(!rt.capabilities().screenshot);
        assert!(!rt.capabilities().input);
        // Loopback fixture page loads under its grant; its denied
        // subresources (127.0.0.2 img+script) are failed closed by
        // interception before any connection — the counting server
        // must see zero hits, and the page marker proves loading.
        rt.navigate(&base).await.unwrap();
        let html = rt.page_content().await.unwrap();
        assert!(
            html.contains("NyxS3Fixture"),
            "fixture page did not load: {html}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            evil_hits.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "denied subresource reached the network (interception did not fail it closed)"
        );
        // Direct navigation to a denied private target is refused
        // before the browser fetches it, and the previous page stays.
        let err = rt.navigate(&evil_base).await.unwrap_err();
        assert!(
            matches!(err, RenderError::NavigationFailed(_)),
            "got {err:?}"
        );
        let html = rt.page_content().await.unwrap();
        assert!(
            html.contains("NyxS3Fixture"),
            "previous page should survive a denied navigation"
        );
    }

    use std::path::PathBuf;
}
