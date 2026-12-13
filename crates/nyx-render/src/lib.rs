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
