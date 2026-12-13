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

use std::path::Path;

use chromiumoxide::{Browser, BrowserConfig};
use futures_util::StreamExt;

/// Chromium-family adapter over raw CDP via chromiumoxide (pinned `=0.9.1`).
///
/// Phase 1 slice: launch is real, but **navigation is capability-off**
/// (security review M1): Chromium does not inherit the fetch SSRF guard,
/// so until the Nyx filtering proxy (or CDP Fetch interception,
/// fail-closed) exists, `navigate` fails honestly with
/// `UnsupportedCapability` for http/https URLs and every capability
/// stays `false` — this adapter never claims a capability it has not
/// probed (docs/phase1/spike-s3-inventory.md). `--no-sandbox` is
/// available only through the explicit container opt-in
/// ([`ChromiumCdpRuntime::launch_no_sandbox`]), never by default.
pub struct ChromiumCdpRuntime {
    browser: Option<Browser>,
    page: Option<chromiumoxide::Page>,
    capabilities: Capabilities,
}

impl ChromiumCdpRuntime {
    /// An adapter with no browser launched: all capabilities false, and
    /// every operation fails honestly (`BrowserGone`).
    pub fn unlaunched() -> Self {
        ChromiumCdpRuntime {
            browser: None,
            page: None,
            capabilities: Capabilities::default(),
        }
    }

    /// Launch a Chromium-family browser (headless, sandbox on).
    /// `executable` points at a specific Chrome/Chromium binary
    /// (managed runtime or system install, resolved by upper layers);
    /// `None` uses chromiumoxide's own detection. Downloading a browser
    /// is never mandatory at this layer — callers decide
    /// managed/system/remote (`nyx doctor`).
    ///
    /// All capabilities remain `false` (notably `navigate`, M1) until
    /// the filtering proxy exists; launch only proves the process
    /// starts.
    pub async fn launch(executable: Option<&Path>) -> Result<Self, RenderError> {
        Self::launch_inner(executable, false).await
    }

    /// Launch with Chromium's sandbox disabled — **containerised
    /// deployments only**, where the sandbox cannot run. This is an
    /// explicit risk acceptance by the caller (a browser exploit then
    /// reaches the container boundary directly), never the default and
    /// never presented as safe for untrusted rendering. Navigation
    /// still stays capability-off (M1).
    pub async fn launch_no_sandbox(executable: Option<&Path>) -> Result<Self, RenderError> {
        Self::launch_inner(executable, true).await
    }

    async fn launch_inner(
        executable: Option<&Path>,
        no_sandbox: bool,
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
            // navigate stays false until the filtering proxy lands (M1).
            capabilities: Capabilities::default(),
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
        self.capabilities
    }

    fn navigate(
        &mut self,
        url: &str,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let url = url.to_string();
        async move {
            let _browser = self
                .browser
                .as_ref()
                .ok_or_else(|| RenderError::BrowserGone("browser not launched".to_string()))?;
            if !is_navigation_scheme_allowed(&url) {
                return Err(RenderError::NavigationFailed(format!(
                    "navigation scheme not allowed (http/https only): {url}"
                )));
            }
            // M1 gate: no filtering proxy yet, so no caller may navigate
            // an untrusted URL through Chromium (which would resolve
            // freely and bypass the fetch SSRF guard entirely).
            Err(RenderError::UnsupportedCapability(
                "navigate requires the Nyx filtering proxy (not yet available)",
            ))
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

    /// S3 inventory execution point: `NYX_CHROMIUM_PATH=/path/to/chrome
    /// cargo test -p nyx-render -- --ignored` (CI cell job sets this once
    /// a pinned Chromium install step lands).
    #[tokio::test]
    #[ignore = "requires a Chromium binary; set NYX_CHROMIUM_PATH"]
    async fn launch_and_navigate_real_chromium() {
        let exe = std::env::var_os("NYX_CHROMIUM_PATH").map(PathBuf::from);
        let mut rt = ChromiumCdpRuntime::launch(exe.as_deref()).await.unwrap();
        // M1: navigate stays capability-off until the filtering proxy
        // exists, even against a real Chromium.
        assert!(!rt.capabilities().navigate);
        let err = rt.navigate("https://example.com").await.unwrap_err();
        assert!(
            matches!(err, RenderError::UnsupportedCapability(_)),
            "got {err:?}"
        );
    }

    use std::path::PathBuf;
}
