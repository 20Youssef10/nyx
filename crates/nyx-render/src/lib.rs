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
    /// Persistent profiles (cookie + localStorage storage-state
    /// restore is the v1 claim — Batch 2 contract-proved on the
    /// pinned build; IndexedDB restore is never claimed).
    pub profiles: bool,
    /// Browser runs in its own Linux network namespace whose only
    /// non-loopback path is the veth link to the host filtering proxy
    /// (R1 containment; true only after isolated launch completes).
    pub network_isolated: bool,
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
    /// Main-URL robots.txt disallows the navigation (Gate B pre-check).
    RobotsDisallowed(String),
    /// Per-navigation deadline exceeded.
    NavigationTimeout(String),
    /// Page/byte budget exhausted (policy accounting).
    BudgetExceeded(String),
    /// Target element not found within the wait window (carries a
    /// selector hint; surfaced with a fresh dump by the session layer).
    ElementNotFound(String),
    /// A logical element ref failed fingerprint/epoch validation:
    /// never silently retargeted to whatever now sits at the index.
    StaleRef(String),
    /// `evaluate` was refused below the trait (caps exceeded, or the
    /// adapter-level deny). Grant decisions live in `nyx-session`.
    EvaluateDenied(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderError::UnsupportedCapability(what) => {
                write!(f, "browser capability unsupported: {what}")
            }
            RenderError::NavigationFailed(why) => write!(f, "navigation failed: {why}"),
            RenderError::BrowserGone(why) => write!(f, "browser gone: {why}"),
            RenderError::RobotsDisallowed(why) => write!(f, "robots.txt disallows: {why}"),
            RenderError::NavigationTimeout(why) => write!(f, "navigation timed out: {why}"),
            RenderError::BudgetExceeded(why) => write!(f, "render budget exceeded: {why}"),
            RenderError::ElementNotFound(what) => write!(f, "element not found: {what}"),
            RenderError::StaleRef(why) => write!(f, "stale element ref: {why}"),
            RenderError::EvaluateDenied(why) => write!(f, "evaluate denied: {why}"),
        }
    }
}

impl std::error::Error for RenderError {}

/// Screencast capture configuration above the trait (Batch 5;
/// architecture §6.1/§7.2). The defaults quote the R12 **partial-pass
/// measured envelope only** (probe record
/// `docs/phase3/probe-r12-screencast.md`, run 50024302727): 52
/// ack-flow-controlled JPEG frames over 65.2 s on pinned Chromium
/// 159.0.8154.59 under the proxy-pointed launch — 8,452–38,396 bytes
/// (mean 28,825) at 1280×800, quality 80, every-nth-frame 1. The
/// measured 0.80 fps was stimulus-bound (one DOM mutation/second);
/// maximum sustainable fps is unmeasured and unclaimed, and no
/// 2–5 fps or adaptive-quality claim is made anywhere. The probe's
/// ≥60-frame bar failed in-log (`R12_VERDICT_FAIL`); partial pass is
/// the disclosed mapping to the §7.2 criteria, not a probe-bar pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreencastConfig {
    /// JPEG quality, 0–100 (probe envelope value: 80).
    pub quality: u8,
    /// Maximum frame width in pixels (probe cap: 1280).
    pub max_width: u32,
    /// Maximum frame height in pixels (probe cap: 800).
    pub max_height: u32,
    /// Send every n-th compositor frame (probe value: 1).
    pub every_nth_frame: u32,
}

impl Default for ScreencastConfig {
    fn default() -> Self {
        ScreencastConfig {
            quality: 80,
            max_width: 1280,
            max_height: 800,
            every_nth_frame: 1,
        }
    }
}

/// One screencast frame above the trait: opaque JPEG bytes plus a
/// monotonic sequence id. Frames are page content
/// (`source_trust: untrusted_web_content` end-to-end): they are data
/// to render as an image, never markup or instructions. No
/// wall-clock capture timestamp is claimed — `frame_id` is the
/// monotonic per-stream sequence (starting at 1), assigned by the
/// adapter in arrival order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreencastFrame {
    /// Monotonic per-stream frame sequence (consumer acks this id).
    pub frame_id: u64,
    /// JPEG-encoded frame bytes.
    pub jpeg: Vec<u8>,
    /// Frame width in pixels (device pixels, metadata when present).
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
}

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

    /// Actions v0 (Gate B): trusted-input operations. Default impls
    /// fail honestly with `UnsupportedCapability` until an adapter
    /// implements and probes them (capabilities().input gates claims).
    fn click(
        &mut self,
        _selector: &str,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("click")) }
    }

    /// Focus `selector` and type `text` into it.
    fn fill(
        &mut self,
        _selector: &str,
        _text: &str,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("fill")) }
    }

    /// Wait until `selector` matches an element (bounded by `timeout`).
    fn wait_for(
        &mut self,
        _selector: &str,
        _timeout: Duration,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("wait_for")) }
    }

    /// Capture a PNG screenshot of the current page.
    fn screenshot(
        &mut self,
    ) -> impl std::future::Future<Output = Result<Vec<u8>, RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("screenshot")) }
    }

    // --- Phase 3 typed session surface (Batch 1; architecture §1.1) ---
    // All default to `UnsupportedCapability`: an adapter implements a
    // method only when its probe evidence supports the matching
    // `Capabilities` claim. No engine-protocol (CDP/BiDi) types appear
    // in any signature — only `nyx-iface` schemas and std types.

    /// Navigate with session options; returns the committed outcome.
    /// Implementations MUST run the same gate order as `navigate`
    /// (scheme → capability → proxy health → budget → SSRF pre-check →
    /// robots pre-check → deadline-bounded load).
    fn navigate_typed(
        &mut self,
        _req: &nyx_iface::NavigateRequest,
    ) -> impl std::future::Future<Output = Result<nyx_iface::NavigateOutcome, RenderError>> + Send
    {
        async move { Err(RenderError::UnsupportedCapability("navigate_typed")) }
    }

    /// Trusted-input click on a resolved target (dom mode = trusted
    /// input events, never synthetic JS clicks).
    fn click_typed(
        &mut self,
        _t: &nyx_iface::Target,
        _mode: nyx_iface::ClickMode,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("click_typed")) }
    }

    /// Trusted-input fill of a resolved target with literal text
    /// (value resolution — env/credential — happens above the trait).
    fn fill_typed(
        &mut self,
        _t: &nyx_iface::Target,
        _value: &str,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("fill_typed")) }
    }

    /// Choose an option in a `<select>`.
    fn select_typed(
        &mut self,
        _t: &nyx_iface::Target,
        _choice: &nyx_iface::SelectChoice,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("select_typed")) }
    }

    /// Hover a resolved target.
    fn hover(
        &mut self,
        _t: &nyx_iface::Target,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("hover")) }
    }

    /// Scroll per the typed spec.
    fn scroll(
        &mut self,
        _spec: &nyx_iface::ScrollSpec,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("scroll")) }
    }

    /// Press a named key chord.
    fn press_key(
        &mut self,
        _key: &str,
        _modifiers: &[String],
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("press_key")) }
    }

    /// Wait for a typed condition; the session layer supplies the
    /// timeout policy through `spec` consumers above the trait.
    fn wait_for_typed(
        &mut self,
        _spec: &nyx_iface::WaitSpec,
        _timeout: Duration,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("wait_for_typed")) }
    }

    /// Screenshot with format/full-page/clip options.
    fn screenshot_typed(
        &mut self,
        _full: bool,
        _format: &str,
    ) -> impl std::future::Future<Output = Result<Vec<u8>, RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("screenshot_typed")) }
    }

    /// Sandbox-scoped JS evaluation with result/time caps enforced by
    /// the adapter. Callers enforce the `session:evaluate` grant and
    /// eval elicitation BEFORE calling (Gate B, `nyx-session`).
    fn evaluate(
        &mut self,
        _script: &str,
        _timeout: Duration,
    ) -> impl std::future::Future<Output = Result<serde_json::Value, RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("evaluate")) }
    }

    /// Deterministic interactive-element dump of the current page
    /// (pure read; no input dispatched).
    #[allow(clippy::manual_async_fn)]
    fn dom_dump_interactive(
        &mut self,
    ) -> impl std::future::Future<Output = Result<nyx_iface::ElementDump, RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("dom_dump_interactive")) }
    }

    /// Export the current storage state for profile persistence
    /// (Batch 2): all cookies in the browser context plus the
    /// localStorage of the current origin. The claimed mechanism
    /// behind `Capabilities::profiles`; callers seal the result —
    /// it is never logged or returned above the session layer.
    fn export_storage_state(
        &mut self,
    ) -> impl std::future::Future<Output = Result<nyx_iface::StorageState, RenderError>> + Send
    {
        async move { Err(RenderError::UnsupportedCapability("export_storage_state")) }
    }

    /// Import cookies (CDP `Storage.setCookies`, below the trait).
    fn import_cookies(
        &mut self,
        _cookies: &[nyx_iface::CookieRecord],
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("import_cookies")) }
    }

    /// Import localStorage entries for `origin`; the current page
    /// must already be at that origin (the session layer navigates
    /// through its gated path first).
    fn import_local_storage(
        &mut self,
        _origin: &str,
        _entries: &[nyx_iface::LocalStorageEntry],
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("import_local_storage")) }
    }

    // --- Screencast (Batch 5; architecture §6.1, probe-gated §7.2) ---
    // Frame delivery is poll-based (`next_screencast_frame` returns
    // the latest unconsumed frame, or `None` when none is ready) so
    // the session layer — which owns and mutates drivers — needs no
    // channel ownership transfer. Flow control mirrors the CDP
    // machinery below the trait: the adapter emits at most one
    // unacknowledged frame at a time (bounded latest-frame slot,
    // drop-to-latest above it); `ack_screencast_frame` signals
    // "consumed or deliberately dropped", releasing the next frame.
    // A consumer that never acks pauses the stream without buffering
    // growth (the browser itself withholds frames until acked).
    // `stop_screencast` defaults to a no-op so stop stays idempotent
    // on adapters that never started; start/next/ack default to
    // `UnsupportedCapability("screencast")` (the preferred reuse over
    // a new error variant, architecture §1.1).

    /// Start screencast capture with `cfg`. Idempotent on adapters
    /// that support it (a second start while running is a no-op).
    fn start_screencast(
        &mut self,
        _cfg: &ScreencastConfig,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("screencast")) }
    }

    /// Take the latest unconsumed frame, if one is ready (`None` =
    /// nothing new yet, or the stream is stopped). Taking a frame
    /// does not ack it: the producer stays paused until
    /// [`Self::ack_screencast_frame`] for that `frame_id`.
    fn next_screencast_frame(
        &mut self,
    ) -> impl std::future::Future<Output = Result<Option<ScreencastFrame>, RenderError>> + Send
    {
        async move { Err(RenderError::UnsupportedCapability("screencast")) }
    }

    /// Acknowledge `frame_id` as consumed-or-dropped, releasing the
    /// next frame. Stale ids (already superseded) are harmless
    /// no-ops on conforming adapters; consumers ack each frame they
    /// take (rendered or deliberately dropped).
    fn ack_screencast_frame(
        &mut self,
        _frame_id: u64,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Err(RenderError::UnsupportedCapability("screencast")) }
    }

    /// Stop screencast capture. Idempotent: stopping a stream that
    /// is not running is `Ok` on every adapter.
    fn stop_screencast(
        &mut self,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move { Ok(()) }
    }
}

/// Settle polling interval for [`ChromiumCdpRuntime::wait_for_settled_content`]
/// (Spike S4 constants; tuned from spike measurements, see
/// docs/phase1/spike-s4-settle.md).
pub const SETTLE_POLL_MS: u64 = 100;
/// Settle timeout after which the last non-empty content is returned.
pub const SETTLE_TIMEOUT_MS: u64 = 5_000;

/// Runtime accounting snapshot (`ChromiumCdpRuntime::stats`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenderStats {
    /// Pages successfully loaded (navigations completed).
    pub pages: u64,
    /// Proxy connections accepted.
    pub connections: u64,
    /// Bytes forwarded upstream→browser (responses/tunnel payload).
    pub bytes_in: u64,
    /// Bytes forwarded browser→upstream (requests/tunnel payload).
    pub bytes_out: u64,
    /// Audit events dropped by the installed sink (bounded ring
    /// evictions / file write failures), when the sink exposes a counter.
    pub audit_dropped: u64,
}

// ---------------------------------------------------------------------------
// Render-path filtering proxy (Gate A, security review R-01/R-02)
// ---------------------------------------------------------------------------

use std::collections::VecDeque;
use std::io::Write as _;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    /// Request may proceed (to a pinned resolved IP). Carries the
    /// classified authority and grant attribution (`grant` is the
    /// matched grant's recorded reason, or `"public"` when no grant
    /// was needed) so audit lines reconstruct what was allowed and
    /// under which authority (Gate B closeout F-B4).
    Allow {
        /// Classified scheme (`http`/`https`; CONNECT counts https).
        scheme: String,
        /// Classified host (as resolved/classified).
        host: String,
        /// Classified port.
        port: u16,
        /// Matched grant reason, or `"public"`.
        grant: String,
    },
    /// Request was failed closed; carries the deny reason.
    Deny(String),
    /// Audit-only event (never a proxy verdict): Chromium sandbox was
    /// disabled via the container opt-in at launch.
    SandboxDisabled,
    /// Audit-only event: a navigation proceeded under a robots
    /// override grant (reason recorded; bypass counted via these events).
    RobotsBypass(String),
}

/// Shared proxy/runtime accounting counters.
#[derive(Debug, Default)]
pub struct ProxyCounters {
    /// Accepted proxy connections.
    pub connections: AtomicU64,
    /// Bytes forwarded upstream→browser.
    pub bytes_in: AtomicU64,
    /// Bytes forwarded browser→upstream.
    pub bytes_out: AtomicU64,
    /// Set when the byte budget trips; cleared at each navigation start.
    pub budget_exceeded: AtomicBool,
}

impl ProxyCounters {
    fn total_bytes(&self) -> u64 {
        self.bytes_in.load(Ordering::Relaxed) + self.bytes_out.load(Ordering::Relaxed)
    }
}

/// Audit callback invoked for every proxy policy decision (allow and
/// deny), header-reject paths included, and for the sandbox-downgrade
/// startup warning. **Mandatory**: every launch constructor takes
/// one — there is no unaudited launch path (M-L). Surfaces that truly
/// cannot consume events may pass [`discarding_audit`] explicitly.
pub type PolicyAudit = Arc<dyn Fn(PolicyDecision) + Send + Sync>;

/// TEST-ONLY explicitly-discarding audit sink (still mandatory to
/// pass). Production surfaces (CLI/server/MCP) must install a
/// recording or file sink — discarding voids §10 audit stamping
/// (Gate B M-E leftover). Hidden from docs to discourage surface use.
#[doc(hidden)]
pub fn discarding_audit() -> PolicyAudit {
    Arc::new(|_| {})
}

/// Bounded in-memory audit log behind [`bounded_recording_audit`]:
/// a ring of the most recent `capacity` decisions; evictions are
/// counted in `dropped` (surfaced via `RenderStats::audit_dropped`
/// when its counter is wired into the policy).
#[derive(Debug, Clone)]
pub struct AuditLog {
    entries: VecDeque<PolicyDecision>,
    dropped_counter: Arc<AtomicU64>,
    capacity: usize,
}

impl AuditLog {
    /// Snapshot of retained decisions, oldest first.
    pub fn snapshot(&self) -> Vec<PolicyDecision> {
        self.entries.iter().cloned().collect()
    }
    /// Decisions evicted (or rejected) because the ring was full.
    pub fn dropped(&self) -> u64 {
        self.dropped_counter.load(Ordering::Relaxed)
    }
    /// Shared dropped counter (wire into `RenderPolicy::audit_dropped_counter`
    /// so `stats().audit_dropped` is truthful for bounded sinks too).
    pub fn dropped_counter(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.dropped_counter)
    }
    /// Retained decision count.
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    /// Whether no decisions are retained.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Bounded recording sink (Gate B): capacity-bounded ring + dropped
/// counter, replacing the former unbounded test recorder semantics
/// for production-shaped use. `recording_audit` keeps its name as a
/// 1024-capacity alias; tests that need exact streams should use
/// [`AuditLog::snapshot`].
pub fn bounded_recording_audit(capacity: usize) -> (Arc<std::sync::Mutex<AuditLog>>, PolicyAudit) {
    let log = Arc::new(std::sync::Mutex::new(AuditLog {
        entries: VecDeque::new(),
        dropped_counter: Arc::new(AtomicU64::new(0)),
        capacity,
    }));
    let sink = Arc::clone(&log);
    (
        log,
        Arc::new(move |d: PolicyDecision| {
            let mut guard = sink.lock().unwrap();
            guard.entries.push_back(d);
            while guard.entries.len() > guard.capacity {
                guard.entries.pop_front();
                guard.dropped_counter.fetch_add(1, Ordering::Relaxed);
            }
        }),
    )
}

/// In-memory recording sink with a 1024-decision ring (see
/// [`bounded_recording_audit`]). Returns the shared log plus the
/// callback to hand to a launch constructor.
pub fn recording_audit() -> (Arc<std::sync::Mutex<AuditLog>>, PolicyAudit) {
    bounded_recording_audit(1024)
}

/// Rotation threshold for [`FileAuditSink`]: at 10 MiB the current
/// file is renamed to `<path>.1` (single retained archive; further
/// rotations overwrite it) and a fresh file started — disk use stays
/// bounded at roughly 2× the cap plus one line.
pub const FILE_AUDIT_CAP_BYTES: u64 = 10 * 1024 * 1024;

struct FileSinkState {
    file: Option<std::fs::File>,
    size: u64,
}

/// Persistent JSONL audit sink (Gate B M-E): appends one JSON object
/// per decision to `path`, rotating once at [`FILE_AUDIT_CAP_BYTES`].
/// Write failures increment `dropped` instead of panicking the proxy
/// path (auditing must never take down enforcement).
///
/// Cross-process residual (documented, Phase 2 delta §4 / Phase 3
/// R4): rotation is serialised only within one process (the
/// `state` mutex + single `write_all` per record prevent line
/// interleaving in-process). Two processes sharing one audit file
/// can race rotation and split lines across the archive; there is
/// deliberately no inter-process file lock here (the spawn model
/// gives each long-lived personality its own sink file — that is
/// the supported topology). Re-assessed in Phase 3 Batch 0: no
/// cheap correct fix exists without a lock-file protocol, so the
/// residual stands as documented here and in `PHASE3.md`.
pub struct FileAuditSink {
    path: PathBuf,
    state: std::sync::Mutex<FileSinkState>,
    dropped: Arc<AtomicU64>,
}

fn json_escape_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

impl FileAuditSink {
    /// Open (creating parent dirs + file) the JSONL sink at `path`.
    pub fn new(path: PathBuf) -> Result<Arc<Self>, RenderError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| RenderError::BrowserGone(format!("audit dir: {e}")))?;
            }
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| RenderError::BrowserGone(format!("audit file {}: {e}", path.display())))?;
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(Arc::new(FileAuditSink {
            path,
            state: std::sync::Mutex::new(FileSinkState {
                file: Some(file),
                size,
            }),
            dropped: Arc::new(AtomicU64::new(0)),
        }))
    }

    /// Audit decisions dropped by this sink (write/rotation failures).
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Shared dropped counter (wire into `RenderPolicy::audit_dropped_counter`).
    pub fn dropped_counter(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.dropped)
    }

    /// The callback to hand to a launch constructor.
    pub fn audit(self: &Arc<Self>) -> PolicyAudit {
        let sink = Arc::clone(self);
        Arc::new(move |d: PolicyDecision| sink.record(&d))
    }

    /// Attempt rotation. `true` when the caller should proceed to
    /// write (either rotated, or rename failed and the old file/size
    /// are kept for a later retry); `false` when the fresh-file open
    /// failed after a successful rename — the caller counts the
    /// current record dropped exactly once and skips the write.
    fn rotate_locked(&self, state: &mut FileSinkState) -> bool {
        let old_file = state.file.take();
        let backup = PathBuf::from(format!("{}.1", self.path.display()));
        match std::fs::rename(&self.path, &backup) {
            Err(_) => {
                // Rename failed: keep the old handle and tracked size
                // (resetting size here would silently unbound disk use).
                state.file = old_file;
                true
            }
            Ok(()) => match std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)
            {
                Ok(f) => {
                    state.file = Some(f);
                    state.size = 0;
                    true
                }
                Err(_) => false,
            },
        }
    }

    fn record(&self, decision: &PolicyDecision) {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let line = match decision {
            PolicyDecision::Allow {
                scheme,
                host,
                port,
                grant,
            } => format!(
                "{{\"ts\":{ts},\"decision\":\"allow\",\"scheme\":\"{}\",\"host\":\"{}\",\"port\":{port},\"grant\":\"{}\"}}",
                json_escape_str(scheme),
                json_escape_str(host),
                json_escape_str(grant)
            ),
            PolicyDecision::Deny(r) => format!(
                "{{\"ts\":{ts},\"decision\":\"deny\",\"reason\":\"{}\"}}",
                json_escape_str(r)
            ),
            PolicyDecision::SandboxDisabled => {
                format!("{{\"ts\":{ts},\"decision\":\"sandbox_disabled\"}}")
            }
            PolicyDecision::RobotsBypass(r) => format!(
                "{{\"ts\":{ts},\"decision\":\"robots_bypass\",\"reason\":\"{}\"}}",
                json_escape_str(r)
            ),
        };
        let mut state = self.state.lock().unwrap();
        if state.size >= FILE_AUDIT_CAP_BYTES
            && state.file.is_some()
            && !self.rotate_locked(&mut state)
        {
            // Fresh-file open failed after a successful rename:
            // count this record dropped exactly once (no
            // double-count from the write path below).
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        // Single write_all of line+newline: no partial-line splits.
        let mut buf = line.into_bytes();
        buf.push(b'\n');
        match state.file.as_mut() {
            Some(file) => {
                if file.write_all(&buf).is_ok() {
                    state.size += buf.len() as u64;
                } else {
                    self.dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
            None => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// Create a [`FileAuditSink`] at `path` plus its callback.
pub fn file_audit_sink(path: PathBuf) -> Result<(Arc<FileAuditSink>, PolicyAudit), RenderError> {
    let sink = FileAuditSink::new(path)?;
    let audit = sink.audit();
    Ok((sink, audit))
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

/// Runtime policy bundle for one launched browser (Gate B): grants,
/// robots handling, budgets and deadlines live here instead of in
/// scattered constructor parameters. Grants are (re)evaluated at
/// every navigation and every proxied connection.
#[derive(Debug, Clone)]
pub struct RenderPolicy {
    /// Exact scheme+host(+port) private-target grants with reasons.
    pub grants: Vec<RenderGrant>,
    /// Robots bypass grant; when complete, main navigations skip the
    /// robots pre-check and the bypass is audit-counted per navigation.
    pub robots_override: Option<nyx_fetch::RobotsOverride>,
    /// Honour robots.txt for main navigations (default true).
    /// Subresource robots remains the crawler's job, not the
    /// browser's: the proxy classifies subresources by SSRF policy
    /// only, exactly as it does for worker/fetch egress.
    pub respect_robots: bool,
    /// Overall per-navigation budget (default 30s) covering the
    /// SSRF/robots pre-checks and the load as one deadline with
    /// remaining-time propagation; settle after navigate should be
    /// budgeted from `navigation_deadline()` via
    /// `wait_for_settled_content_within`.
    pub navigation_timeout: Duration,
    /// Maximum pages loaded by this runtime (default 100).
    pub max_pages: usize,
    /// Byte budget across all proxy tunnels (default 50 MiB; 0 =
    /// unlimited counting-only). Exceeding it denies new connections
    /// and fails the in-flight navigation with `BudgetExceeded`.
    pub max_bytes: u64,
    /// Optional shared dropped-audit counter (e.g. from
    /// `FileAuditSink::dropped_counter`), surfaced in `stats()`.
    pub audit_dropped_counter: Option<Arc<AtomicU64>>,
}

impl Default for RenderPolicy {
    fn default() -> Self {
        RenderPolicy {
            grants: Vec::new(),
            robots_override: None,
            respect_robots: true,
            navigation_timeout: Duration::from_secs(30),
            max_pages: 100,
            max_bytes: 50 * 1024 * 1024,
            audit_dropped_counter: None,
        }
    }
}

/// Launch configuration for [`ChromiumCdpRuntime::launch_config`].
#[derive(Debug, Clone)]
pub struct LaunchConfig {
    /// Specific browser executable; `None` = chromiumoxide detection.
    pub executable: Option<PathBuf>,
    /// Disable Chromium's sandbox (containerised deployments only;
    /// audited via `SandboxDisabled`).
    pub no_sandbox: bool,
    /// Grants/robots/budgets for this runtime.
    pub policy: RenderPolicy,
    /// Persistent profile directory (cookies/localStorage survive
    /// across launches sharing it). `None` + `ephemeral_profile`
    /// creates a per-launch temp profile removed on drop.
    pub user_data_dir: Option<PathBuf>,
    /// Create + clean up an ephemeral profile when no
    /// `user_data_dir` is given (default true).
    pub ephemeral_profile: bool,
}

impl Default for LaunchConfig {
    fn default() -> Self {
        LaunchConfig {
            executable: None,
            no_sandbox: false,
            policy: RenderPolicy::default(),
            user_data_dir: None,
            ephemeral_profile: true,
        }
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
        Ok(()) => PolicyDecision::Allow {
            scheme: scheme.to_string(),
            host: host.to_string(),
            port,
            grant: grants
                .iter()
                .find(|g| g.allows(scheme, host, port))
                .map(|g| g.reason.clone())
                .unwrap_or_else(|| "public".to_string()),
        },
        Err(e) => PolicyDecision::Deny(e.to_string()),
    }
}

fn emit_audit(audit: &PolicyAudit, decision: PolicyDecision) {
    audit(decision);
}

/// Resolve a proxy target host once (typed IPs pass through), bounded
/// by `budget` (the navigate overall deadline in the pre-check path;
/// the proxy path passes its own 5s per-connection budget).
async fn resolve_proxy_host_within(host: &str, budget: Duration) -> Result<Vec<IpAddr>, String> {
    if host.contains('%') {
        return Err(format!("zone identifiers are not supported: {host}"));
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return Ok(vec![ip]);
    }
    let addrs = tokio::time::timeout(
        budget.max(Duration::from_millis(1)),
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

async fn resolve_proxy_host(host: &str) -> Result<Vec<IpAddr>, String> {
    resolve_proxy_host_within(host, Duration::from_secs(5)).await
}

fn remaining_of(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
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
    counters: Arc<ProxyCounters>,
    max_bytes: u64,
) {
    counters.connections.fetch_add(1, Ordering::Relaxed);
    if max_bytes > 0 && counters.total_bytes() >= max_bytes {
        counters.budget_exceeded.store(true, Ordering::Relaxed);
        emit_audit(
            &audit,
            PolicyDecision::Deny(format!(
                "byte budget exceeded ({}/{max_bytes} bytes); new connections denied",
                counters.total_bytes()
            )),
        );
        let _ = client
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return;
    }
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
    // Count the request head itself (browser->upstream) from byte
    // zero; leftover bytes beyond the head are counted again at
    // forward time in forward_and_tunnel (no overlap: head segment
    // ends exactly where leftover begins).
    counters
        .bytes_out
        .fetch_add(header_end as u64, Ordering::Relaxed);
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
            if matches!(decision, PolicyDecision::Allow { .. }) {
                // Connect to a pinned validated IP (never re-resolve).
                match connect_pinned(&ips, port).await {
                    Ok(upstream) => {
                        emit_audit(&audit, decision.clone());
                        forward_and_tunnel(
                            client,
                            upstream,
                            leftover,
                            &forward_line,
                            counters.clone(),
                            max_bytes,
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

/// Write the initial response/forward bytes, then tunnel both ways
/// with byte accounting (Gate B M-G): every chunk in both directions
/// is counted; exceeding `max_bytes` (when > 0) flags the shared
/// counters and tears the tunnel down. Single-task select pump so a
/// budget trip closes both directions immediately.
async fn forward_and_tunnel(
    mut client: tokio::net::TcpStream,
    mut upstream: tokio::net::TcpStream,
    leftover: Vec<u8>,
    _forward_line: &str,
    counters: Arc<ProxyCounters>,
    max_bytes: u64,
    initial_to_upstream: Option<Vec<u8>>,
) {
    let over_budget = |counters: &ProxyCounters| -> bool {
        if max_bytes > 0 && counters.total_bytes() >= max_bytes {
            counters.budget_exceeded.store(true, Ordering::Relaxed);
            return true;
        }
        false
    };
    if method_is_connect(_forward_line) {
        if let Some(bytes) = &initial_to_upstream {
            counters
                .bytes_in
                .fetch_add(bytes.len() as u64, Ordering::Relaxed);
            if client.write_all(bytes).await.is_err() {
                return;
            }
        }
        if !leftover.is_empty() {
            counters
                .bytes_out
                .fetch_add(leftover.len() as u64, Ordering::Relaxed);
            if upstream.write_all(&leftover).await.is_err() {
                return;
            }
        }
    } else {
        if let Some(bytes) = &initial_to_upstream {
            counters
                .bytes_out
                .fetch_add(bytes.len() as u64, Ordering::Relaxed);
            if upstream.write_all(bytes).await.is_err() {
                return;
            }
        }
        if !leftover.is_empty() {
            counters
                .bytes_out
                .fetch_add(leftover.len() as u64, Ordering::Relaxed);
            if upstream.write_all(&leftover).await.is_err() {
                return;
            }
        }
    }
    if over_budget(&counters) {
        return;
    }
    let (mut client_r, mut client_w) = tokio::io::split(client);
    let (mut upstream_r, mut upstream_w) = tokio::io::split(upstream);
    let mut buf_c = [0u8; 8192];
    let mut buf_u = [0u8; 8192];
    loop {
        tokio::select! {
            res = client_r.read(&mut buf_c) => {
                match res {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        counters.bytes_out.fetch_add(n as u64, Ordering::Relaxed);
                        if over_budget(&counters) || upstream_w.write_all(&buf_c[..n]).await.is_err() {
                            break;
                        }
                    }
                }
            }
            res = upstream_r.read(&mut buf_u) => {
                match res {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        counters.bytes_in.fetch_add(n as u64, Ordering::Relaxed);
                        if over_budget(&counters) || client_w.write_all(&buf_u[..n]).await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
    }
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
    counters: Arc<ProxyCounters>,
    max_bytes: u64,
) -> Result<(String, u16, tokio::task::JoinHandle<()>), RenderError> {
    start_filtering_proxy_on(grants, audit, counters, max_bytes, "127.0.0.1", "127.0.0.1").await
}

/// Proxy variant with explicit bind/peer addresses: isolated launches
/// bind the host end of the veth pair and accept only the peer end
/// (10.99.0.2) as the browser-side peer; the default loopback launch
/// keeps the G-01 loopback-only posture.
async fn start_filtering_proxy_on(
    grants: Vec<RenderGrant>,
    audit: PolicyAudit,
    counters: Arc<ProxyCounters>,
    max_bytes: u64,
    bind_ip: &str,
    expected_peer_ip: &str,
) -> Result<(String, u16, tokio::task::JoinHandle<()>), RenderError> {
    let listener = tokio::net::TcpListener::bind((bind_ip, 0u16))
        .await
        .map_err(|e| RenderError::BrowserGone(format!("render proxy bind: {e}")))?;
    let local = listener
        .local_addr()
        .map_err(|e| RenderError::BrowserGone(format!("render proxy addr: {e}")))?;
    let (host, port) = (local.ip().to_string(), local.port());
    let grants = Arc::new(grants);
    let expected_peer_ip = expected_peer_ip.to_string();
    let task = tokio::spawn(async move {
        // Connection tasks are tracked in a JoinSet: aborting this
        // accept task (Drop / proxy death) drops the set and aborts
        // every in-flight tunnel (G-06 — tunnels must not outlive
        // enforcement). Finished tasks are reaped opportunistically.
        let mut conns = tokio::task::JoinSet::new();
        loop {
            match listener.accept().await {
                Ok((stream, peer)) => {
                    // Defence in depth: only the expected peer (the
                    // loopback browser, or the veth peer end in
                    // isolated mode) may use this proxy.
                    if peer.ip().to_string() != expected_peer_ip {
                        continue;
                    }
                    while conns.try_join_next().is_some() {}
                    let grants = Arc::clone(&grants);
                    let audit = audit.clone();
                    let counters = Arc::clone(&counters);
                    conns.spawn(async move {
                        handle_proxy_conn(stream, grants, audit, counters, max_bytes).await;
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
/// Non-TCP egress (WebRTC/WebTransport UDP) is NOT contained by
/// available switches on Chrome 159 (measured: direct STUN UDP
/// observed in the counting-UDP spike leg — see spike-s3-inventory
/// UDP disposition). TCP/HTTP(S)/WS containment is the guarantee.
/// `capabilities.navigate` is dynamic: it reports `true` only while
/// the proxy task is alive. `--no-sandbox` remains an explicit
/// container-only opt-in, audited at startup. All other capabilities
/// stay `false` until probed (docs/phase1/spike-s3-inventory.md).
pub struct ChromiumCdpRuntime {
    browser: Option<Browser>,
    page: Option<chromiumoxide::Page>,
    capabilities: Capabilities,
    policy: RenderPolicy,
    counters: Arc<ProxyCounters>,
    robots_cache: Arc<nyx_fetch::RobotsCache>,
    pages_done: AtomicU64,
    active_deadline: Option<Instant>,
    profile_dir: Option<PathBuf>,
    profile_ephemeral: bool,
    #[cfg(target_os = "linux")]
    isolated: Option<IsolatedNet>,
    // Grants/audit are cloned into the proxy task at launch; the
    // runtime keeps its own policy copy for navigate-time checks.
    audit: PolicyAudit,
    proxy_task: Option<tokio::task::JoinHandle<()>>,
    /// True when this runtime attached to an external endpoint
    /// (`Browser::connect`) instead of launching: close() must not
    /// terminate the foreign browser, and the filtering proxy is not
    /// on its traffic path (documented at the attach call site).
    attached_external: bool,
    /// Navigation epoch counter for element-dump refs (Phase 3 §1.4).
    nav_epoch: std::sync::atomic::AtomicU64,
    /// Last dump produced by this runtime (ref resolution source).
    last_dump: std::sync::Arc<std::sync::Mutex<Option<nyx_iface::ElementDump>>>,
    /// Live screencast stream state (Batch 5): the frame-listener
    /// task plus the bounded latest-frame slot it feeds. `None` =
    /// screencast not running. CDP/BiDi types stay inside the task.
    screencast: Option<ScreencastTask>,
}

/// Shared screencast producer state (Chromium adapter, below the
/// trait): latest unconsumed frame + consumer ack signal + stop
/// flag. Holds at most one unacknowledged frame by construction.
struct ScreencastShared {
    latest: std::sync::Mutex<Option<ScreencastFrame>>,
    ack_tx: tokio::sync::watch::Sender<Option<u64>>,
    stop: AtomicBool,
}

struct ScreencastTask {
    shared: Arc<ScreencastShared>,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for ChromiumCdpRuntime {
    fn drop(&mut self) {
        if let Some(task) = &self.proxy_task {
            task.abort();
        }
        if let Some(stream) = &self.screencast {
            stream.handle.abort();
        }
        #[cfg(target_os = "linux")]
        if let Some(net) = &self.isolated {
            teardown_isolated_sync(net);
        }
        if self.profile_ephemeral {
            if let Some(dir) = self.profile_dir.clone() {
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    // Best-effort ephemeral profile cleanup (Gate B):
                    // failure leaves a temp dir for the OS to reap;
                    // no async context here means the dir also stays.
                    handle.spawn(async move {
                        let _ = tokio::fs::remove_dir_all(dir).await;
                    });
                }
            }
        }
    }
}

/// Linux network-namespace isolation state (R1): host veth end,
/// peer end (moved into the browser's netns), wrapper temp dir, and
/// whether setup needed sudo. Teardown deletes the host end (the
/// peer dies with it) and removes the wrapper dir.
#[cfg(target_os = "linux")]
#[derive(Debug)]
struct IsolatedNet {
    host_iface: String,
    netns_name: String,
    wrapper_dir: PathBuf,
    use_sudo: bool,
    sleeper_pid: Option<u32>,
}

#[cfg(target_os = "linux")]
async fn run_ip_cmd(args: &[&str], sudo: bool) -> Result<std::process::Output, RenderError> {
    let mut cmd = if sudo {
        let mut c = tokio::process::Command::new("sudo");
        c.arg("ip");
        c
    } else {
        tokio::process::Command::new("ip")
    };
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| RenderError::BrowserGone(format!("ip command spawn: {e}")))
}

/// Run an `ip` mutation: without sudo first, retrying with sudo on
/// failure. Returns (output, used_sudo). Never silently proceeds
/// unisolated: callers treat double failure as a hard launch error.
#[cfg(target_os = "linux")]
async fn ip_mutation(args: &[&str]) -> Result<(std::process::Output, bool), RenderError> {
    let direct = run_ip_cmd(args, false).await?;
    if direct.status.success() {
        return Ok((direct, false));
    }
    let sudo_out = run_ip_cmd(args, true).await?;
    if sudo_out.status.success() {
        return Ok((sudo_out, true));
    }
    Err(RenderError::BrowserGone(format!(
        "ip {:?} failed (direct: {}; sudo: {})",
        args,
        String::from_utf8_lossy(&direct.stderr).trim(),
        String::from_utf8_lossy(&sudo_out.stderr).trim()
    )))
}

#[cfg(target_os = "linux")]
fn teardown_isolated_sync(net: &IsolatedNet) {
    if let Some(pid) = net.sleeper_pid {
        let _ = std::process::Command::new("kill")
            .arg(pid.to_string())
            .stdin(std::process::Stdio::null())
            .output();
    }
    let mut cmd = if net.use_sudo {
        let mut c = std::process::Command::new("sudo");
        c.arg("ip");
        c
    } else {
        std::process::Command::new("ip")
    };
    let _ = cmd
        .args(["link", "del", net.host_iface.as_str()])
        .stdin(std::process::Stdio::null())
        .output();
    let mut cmd2 = if net.use_sudo {
        let mut c = std::process::Command::new("sudo");
        c.arg("ip");
        c
    } else {
        std::process::Command::new("ip")
    };
    let _ = cmd2
        .args(["netns", "delete", net.netns_name.as_str()])
        .stdin(std::process::Stdio::null())
        .output();
    let _ = std::fs::remove_dir_all(&net.wrapper_dir);
}

/// Resolve a real Chrome executable for the isolation wrapper:
/// explicit path wins, else PATH probe (chromiumoxide detection
/// cannot be reused inside the wrapper, which execs by path).
/// Unguessable per-launch re-entry token for the isolation wrapper
/// (Batch 1 Item 7): pid + a nanosecond timestamp + a process-random
/// component, hex-encoded. The wrapper compares equality, so a
/// pre-set `NYX_IN_NS=1` (or any foreign value) in the launching
/// environment never satisfies the guard — nsenter still runs.
#[cfg(target_os = "linux")]
fn isolated_launch_token() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut seed = [0u8; 16];
    // Best-effort OS randomness without a new dependency: read from
    // /dev/urandom when present, else mix pid/time/address entropy.
    // Failure to read still yields a time+pid-mixed token (unguessable
    // enough for an env-presence guard in the launching shell).
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read as _;
        let _ = f.read_exact(&mut seed);
    }
    let mixed = nanos ^ u128::from(std::process::id()) << 64 ^ u128::from(seed[0]) << 56;
    format!(
        "{mixed:032x}{:016x}",
        u64::from_le_bytes(seed[..8].try_into().unwrap_or([0; 8]))
    )
}

/// Whether the wrapper guard is satisfied for a given environment
/// value: exact token equality (Batch 1 Item 7). Any other value —
/// including a pre-set `NYX_IN_NS=1` — means "not entered": nsenter
/// must still run. Unit-tested below.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
fn in_ns_guard_satisfied(env_value: Option<&str>, token: &str) -> bool {
    env_value == Some(token)
}

#[cfg(target_os = "linux")]
fn resolve_chrome_executable(explicit: Option<&Path>) -> Result<PathBuf, RenderError> {
    if let Some(path) = explicit {
        return Ok(path.to_path_buf());
    }
    for name in [
        "chromium",
        "google-chrome",
        "chromium-browser",
        "microsoft-edge",
        "chrome",
    ] {
        if let Ok(paths) = std::env::var("PATH") {
            for dir in paths.split(':') {
                let candidate = Path::new(dir).join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    Err(RenderError::BrowserGone(
        "network-isolated launch needs a resolvable Chrome executable (pass one explicitly or put chromium/google-chrome on PATH)"
            .to_string(),
    ))
}

impl ChromiumCdpRuntime {
    /// An adapter with no browser launched: all capabilities false, and
    /// every operation fails honestly (`BrowserGone`).
    pub fn unlaunched() -> Self {
        ChromiumCdpRuntime {
            browser: None,
            page: None,
            capabilities: Capabilities::default(),
            policy: RenderPolicy::default(),
            counters: Arc::new(ProxyCounters::default()),
            robots_cache: Arc::new(nyx_fetch::RobotsCache::new()),
            pages_done: AtomicU64::new(0),
            active_deadline: None,
            profile_dir: None,
            profile_ephemeral: false,
            #[cfg(target_os = "linux")]
            isolated: None,
            audit: discarding_audit(),
            proxy_task: None,
            attached_external: false,
            nav_epoch: std::sync::atomic::AtomicU64::new(0),
            last_dump: std::sync::Arc::new(std::sync::Mutex::new(None)),
            screencast: None,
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
    /// recording sink, or [`discarding_audit`] explicitly (tests only).
    pub async fn launch(
        executable: Option<&Path>,
        audit: PolicyAudit,
    ) -> Result<Self, RenderError> {
        Self::launch_config(
            LaunchConfig {
                executable: executable.map(Path::to_path_buf),
                ..LaunchConfig::default()
            },
            audit,
        )
        .await
    }

    /// Launch with per-host render grants (exact scheme/host/port +
    /// reason; security §10 `net:private` applied at the proxy) and a
    /// mandatory audit callback.
    pub async fn launch_with_policy(
        executable: Option<&Path>,
        grants: Vec<RenderGrant>,
        audit: PolicyAudit,
    ) -> Result<Self, RenderError> {
        Self::launch_config(
            LaunchConfig {
                executable: executable.map(Path::to_path_buf),
                policy: RenderPolicy {
                    grants,
                    ..RenderPolicy::default()
                },
                ..LaunchConfig::default()
            },
            audit,
        )
        .await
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
        Self::launch_config(
            LaunchConfig {
                executable: executable.map(Path::to_path_buf),
                no_sandbox: true,
                ..LaunchConfig::default()
            },
            audit,
        )
        .await
    }

    /// Containerised launch with grants (see `launch_no_sandbox`).
    pub async fn launch_no_sandbox_with_policy(
        executable: Option<&Path>,
        grants: Vec<RenderGrant>,
        audit: PolicyAudit,
    ) -> Result<Self, RenderError> {
        Self::launch_config(
            LaunchConfig {
                executable: executable.map(Path::to_path_buf),
                no_sandbox: true,
                policy: RenderPolicy {
                    grants,
                    ..RenderPolicy::default()
                },
                ..LaunchConfig::default()
            },
            audit,
        )
        .await
    }

    /// Attach to an external browser over its CDP websocket endpoint
    /// (FR-21; architecture §1.7 rule 3). The grant/robots pre-checks
    /// still run on navigations this runtime initiates (same gate
    /// order as `navigate`), and attaches are audited by the caller;
    /// NO filtering proxy is started — the endpoint's own traffic
    /// policy is the endpoint operator's (documented residual). The
    /// endpoint reaches a page through `new_page`, gated by the same
    /// pre-checks as any navigation.
    pub async fn attach_cdp_endpoint(
        endpoint: &str,
        policy: RenderPolicy,
        audit: PolicyAudit,
    ) -> Result<Self, RenderError> {
        let (browser, mut handler) = Browser::connect(endpoint.to_string())
            .await
            .map_err(|e| RenderError::BrowserGone(format!("cdp attach failed: {e}")))?;
        tokio::spawn(async move { while let Some(_event) = handler.next().await {} });
        let policy_clone = policy.clone();
        Ok(ChromiumCdpRuntime {
            browser: Some(browser),
            page: None,
            capabilities: Capabilities {
                navigate: true,
                input: true,
                screenshot: true,
                ..Capabilities::default()
            },
            policy: policy_clone,
            counters: Arc::new(ProxyCounters::default()),
            robots_cache: Arc::new(nyx_fetch::RobotsCache::new()),
            pages_done: AtomicU64::new(0),
            active_deadline: None,
            profile_dir: None,
            profile_ephemeral: false,
            #[cfg(target_os = "linux")]
            isolated: None,
            audit,
            proxy_task: None,
            attached_external: true,
            nav_epoch: std::sync::atomic::AtomicU64::new(0),
            last_dump: std::sync::Arc::new(std::sync::Mutex::new(None)),
            // Attached runtimes never claim screencast (no probe
            // evidence for foreign endpoints; Batch 5 claim boundary).
            screencast: None,
        })
    }

    /// Launch from a full [`LaunchConfig`] (policy, profile, sandbox).
    /// Per-launch browser process gives per-principal isolation (no
    /// shared cookie/cache between concurrent runtimes); two launches
    /// sharing one `user_data_dir` share its profile persistence
    /// (probed in the S3 spike before any claim is made).
    pub async fn launch_config(cfg: LaunchConfig, audit: PolicyAudit) -> Result<Self, RenderError> {
        Self::launch_inner(cfg, audit).await
    }

    /// Linux-only network-isolated launch (R1/M-K containment): the
    /// browser runs in its own network namespace whose only
    /// non-loopback path is a veth link to this host's filtering
    /// proxy; direct UDP (WebRTC STUN/ICE, QUIC) has no route out.
    ///
    /// Setup (all-or-nothing; never silently unisolated): create the
    /// veth pair (host 10.99.0.1/30, peer in the browser netns),
    /// bind the proxy on the host end, spawn Chrome through a
    /// wrapper that `unshare`s the netns, waits for the peer to be
    /// moved in, assigns 10.99.0.2/30, then execs real Chrome with
    /// chromiumoxide's arguments. Teardown deletes the host veth
    /// end (peer dies with it) and the wrapper temp dir. No IP
    /// forwarding is enabled on the host.
    #[cfg(target_os = "linux")]
    pub async fn launch_isolated_linux(
        executable: Option<&Path>,
        mut cfg: LaunchConfig,
        audit: PolicyAudit,
    ) -> Result<Self, RenderError> {
        let pid_suffix = std::process::id() % 100_000;
        let host_iface = format!("nyxp{pid_suffix}");
        let peer_iface = format!("nyxns{pid_suffix}");
        let netns_name = format!("nyx{pid_suffix}");
        let host_ip = "10.99.0.1";
        let peer_ip = "10.99.0.2";
        let mut use_sudo = false;
        // All-or-nothing setup, fully host-side before Chrome starts:
        // named netns + veth pair + peer moved in by name. The wrapper
        // (below) only nsenters into the sleeper's namespace; the peer
        // address/lo configuration happens here via ip netns exec, so
        // failures surface host-side with exact stderr.
        let netns_exec = |name: &str, inner: &[&str]| -> Vec<String> {
            let mut v = vec!["netns".to_string(), "exec".to_string(), name.to_string()];
            v.extend(inner.iter().map(|s| s.to_string()));
            v
        };
        let mut setup_err: Option<RenderError> = None;
        'setup: {
            let owned_steps: Vec<Vec<String>> = vec![
                vec!["netns".into(), "add".into(), netns_name.clone()],
                vec![
                    "link".into(),
                    "add".into(),
                    host_iface.clone(),
                    "type".into(),
                    "veth".into(),
                    "peer".into(),
                    "name".into(),
                    peer_iface.clone(),
                ],
                vec![
                    "addr".into(),
                    "add".into(),
                    "10.99.0.1/30".into(),
                    "dev".into(),
                    host_iface.clone(),
                ],
                vec!["link".into(), "set".into(), host_iface.clone(), "up".into()],
                vec![
                    "link".into(),
                    "set".into(),
                    peer_iface.clone(),
                    "netns".into(),
                    netns_name.clone(),
                ],
                netns_exec(&netns_name, &["ip", "link", "set", "lo", "up"]),
                netns_exec(
                    &netns_name,
                    &[
                        "ip",
                        "addr",
                        "add",
                        "10.99.0.2/30",
                        "dev",
                        peer_iface.as_str(),
                    ],
                ),
                netns_exec(
                    &netns_name,
                    &["ip", "link", "set", peer_iface.as_str(), "up"],
                ),
            ];
            // The netns add above ran but sudo success wasn't tracked; redo
            // tracking by checking existence via the first owned step's peer move.
            for step in &owned_steps {
                let refs: Vec<&str> = step.iter().map(String::as_str).collect();
                match ip_mutation(&refs).await {
                    Ok((_out, sudo)) => use_sudo |= sudo,
                    Err(e) => {
                        setup_err = Some(e);
                        break 'setup;
                    }
                }
            }
        }
        if let Some(e) = setup_err {
            let _ = run_ip_cmd(&["link", "del", host_iface.as_str()], use_sudo).await;
            let _ = run_ip_cmd(&["netns", "delete", netns_name.as_str()], use_sudo).await;
            return Err(e);
        }
        let real_chrome = match resolve_chrome_executable(executable) {
            Ok(p) => p,
            Err(e) => {
                let _ = run_ip_cmd(&["link", "del", host_iface.as_str()], use_sudo).await;
                let _ = run_ip_cmd(&["netns", "delete", netns_name.as_str()], use_sudo).await;
                return Err(e);
            }
        };
        // Sleeper holding the namespace open; it writes its own pid
        // to a pidfile (shared /tmp mount) so the host knows the exact
        // nsenter target without /proc netns scanning.
        let wrapper_dir = std::env::temp_dir().join(format!(
            "nyx-netns-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let pidfile = wrapper_dir.join("sleeper.pid");
        let _ = std::fs::create_dir_all(&wrapper_dir);
        let sleeper_child = {
            let mut cmd = if use_sudo {
                let mut c = tokio::process::Command::new("sudo");
                c.arg("-n");
                c
            } else {
                tokio::process::Command::new("ip")
            };
            if use_sudo {
                cmd.arg("ip");
            }
            cmd.args([
                "netns",
                "exec",
                netns_name.as_str(),
                "sh",
                "-c",
                &format!("printf %s $$ > {}; exec sleep 3600", pidfile.display()),
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        };
        let sleeper_child = match sleeper_child {
            Ok(child) => child,
            Err(e) => {
                let _ = run_ip_cmd(&["link", "del", host_iface.as_str()], use_sudo).await;
                let _ = run_ip_cmd(&["netns", "delete", netns_name.as_str()], use_sudo).await;
                return Err(RenderError::BrowserGone(format!(
                    "netns sleeper spawn: {e}"
                )));
            }
        };
        let sleeper_pid = {
            let mut found: Option<u32> = None;
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline {
                if let Ok(text) = std::fs::read_to_string(&pidfile) {
                    if let Ok(pid) = text.trim().parse::<u32>() {
                        found = Some(pid);
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            found
        };
        let net = IsolatedNet {
            host_iface: host_iface.clone(),
            netns_name: netns_name.clone(),
            wrapper_dir: wrapper_dir.clone(),
            use_sudo,
            sleeper_pid,
        };
        let fail = |net: &IsolatedNet, proxy_task: Option<tokio::task::JoinHandle<()>>| {
            if let Some(t) = proxy_task {
                t.abort();
            }
            teardown_isolated_sync(net);
        };
        if sleeper_pid.is_none() {
            fail(&net, None);
            return Err(RenderError::BrowserGone(format!(
                "netns sleeper pid not found for {netns_name} (ip netns exec did not enter?)"
            )));
        }
        let sleeper_pid = sleeper_pid.unwrap();
        // Proxy on the host veth end; browser peer must be 10.99.0.2.
        let grants = cfg.policy.grants.clone();
        let counters = Arc::new(ProxyCounters::default());
        let (proxy_host, proxy_port, proxy_task) = match start_filtering_proxy_on(
            grants,
            audit.clone(),
            Arc::clone(&counters),
            cfg.policy.max_bytes,
            host_ip,
            peer_ip,
        )
        .await
        {
            Ok(v) => v,
            Err(e) => {
                fail(&net, None);
                return Err(e);
            }
        };
        // Wrapper: nsenter the sleeper's netns (sudo when setup needed
        // it), then exec real Chrome with chromiumoxide's arguments.
        let wrapper_path = wrapper_dir.join("wrap.sh");
        // Chrome stderr is teed to `chrome.stderr` in the wrapper
        // dir as well as rewritten to the peer address for
        // chromiumoxide (R1 next step): a launch failure surfaces
        // the tail below instead of a bare DevTools timeout.
        let chrome_stderr_log = wrapper_dir.join("chrome.stderr");
        // Per-launch re-entry token (security delta §5, Batch 1 Item 7):
        // the guard is an unguessable per-launch value, NOT mere env
        // presence — a pre-set `NYX_IN_NS=1` in the launching
        // environment must never skip nsenter while this runtime
        // claims `network_isolated`. `sudo` strips the environment, so
        // the token is re-set inside the sudo command (`env`, below);
        // otherwise the wrapper nsenters itself forever and Chrome
        // never runs (diagnosed from spike run 49781647768: bare
        // DevTools timeout, Chrome stderr empty). The launching env is
        // scrubbed of any inherited token before exec (see
        // `isolated_child_env`), and the token is single-launch: a
        // second wrapper invocation under the same token is the
        // re-entry we want; any other value means "not yet entered".
        let in_ns_token = isolated_launch_token();
        let nsenter_cmd = if use_sudo {
            format!("sudo -n env NYX_IN_NS={in_ns_token} nsenter -t {sleeper_pid} -n")
        } else {
            format!("NYX_IN_NS={in_ns_token} nsenter -t {sleeper_pid} -n")
        };
        let script = format!(
            "#!/bin/bash\nset -u\nif [ \"${{NYX_IN_NS:-}}\" != \"{token}\" ]; then\n  export NYX_IN_NS=\"{token}\"\n  exec {nsenter_cmd} \"$0\" \"$@\"\nfi\nexec \"{}\" \"$@\" 2> >(tee -a \"{}\" | sed -u 's|ws://127.0.0.1|ws://10.99.0.2|g' >&2)\n",
            real_chrome.display(),
            chrome_stderr_log.display(),
            nsenter_cmd = nsenter_cmd,
            token = in_ns_token,
        );
        let write_res: Result<(), RenderError> = (|| {
            std::fs::create_dir_all(&wrapper_dir)
                .map_err(|e| RenderError::BrowserGone(format!("wrapper dir: {e}")))?;
            std::fs::write(&wrapper_path, script.as_bytes())
                .map_err(|e| RenderError::BrowserGone(format!("wrapper write: {e}")))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&wrapper_path, std::fs::Permissions::from_mode(0o755))
                    .map_err(|e| RenderError::BrowserGone(format!("wrapper chmod: {e}")))?;
            }
            Ok(())
        })();
        if let Err(e) = write_res {
            fail(&net, Some(proxy_task));
            return Err(e);
        }
        cfg.executable = Some(wrapper_path.clone());
        let mut runtime = match Self::launch_inner_isolated(
            cfg,
            audit,
            proxy_task,
            counters,
            &proxy_host,
            proxy_port,
        )
        .await
        {
            Ok(rt) => rt,
            Err(e) => {
                // Surface the captured Chrome stderr tail: a bare
                // launch timeout is not diagnosable evidence.
                let tail = std::fs::read_to_string(&chrome_stderr_log)
                    .map(|text| {
                        let start = text.len().saturating_sub(2000);
                        let start = (start..text.len())
                            .find(|&i| text.is_char_boundary(i))
                            .unwrap_or(text.len());
                        text[start..].to_string()
                    })
                    .unwrap_or_default();
                if !tail.is_empty() {
                    eprintln!("isolated launch failed ({e}); chrome stderr tail:\n{tail}");
                }
                fail(&net, None);
                return Err(e);
            }
        };
        // Keep the sleeper child handle owned for the runtime lifetime
        // (killed explicitly at teardown via pid; handle just prevents
        // zombie accumulation semantics surprises).
        std::mem::forget(sleeper_child);
        runtime.isolated = Some(net);
        runtime.capabilities.network_isolated = true;
        Ok(runtime)
    }

    /// Non-Linux stub: isolation is Linux-netns-only; fail honestly.
    #[cfg(not(target_os = "linux"))]
    pub async fn launch_isolated_linux(
        _executable: Option<&Path>,
        _cfg: LaunchConfig,
        _audit: PolicyAudit,
    ) -> Result<Self, RenderError> {
        Err(RenderError::UnsupportedCapability(
            "network-isolated launch is Linux-only",
        ))
    }

    /// Isolated-launch inner: like `launch_inner` but reuses the
    /// already-started veth-bound proxy instead of binding loopback.
    #[cfg(target_os = "linux")]
    async fn launch_inner_isolated(
        cfg: LaunchConfig,
        audit: PolicyAudit,
        proxy_task: tokio::task::JoinHandle<()>,
        counters: Arc<ProxyCounters>,
        proxy_host: &str,
        proxy_port: u16,
    ) -> Result<Self, RenderError> {
        if cfg.no_sandbox {
            emit_audit(&audit, PolicyDecision::SandboxDisabled);
        }
        let mut builder = BrowserConfig::builder();
        if cfg.no_sandbox {
            builder = builder.no_sandbox();
        }
        if let Some(path) = &cfg.executable {
            builder = builder.chrome_executable(path);
        }
        builder = builder.args(vec![
            "remote-debugging-address=0.0.0.0".to_string(),
            format!("proxy-server=http://{proxy_host}:{proxy_port}"),
            "proxy-bypass-list=<-loopback>".to_string(),
            "disable-features=DnsOverHttps,AsyncDns,BuiltInDnsClient,WebTransport,Quic,WebRtcAllowDataChannelRecordingInWebrtcInternals,WebRtcAllowH265Receive,WebRtcAllowH265Send,WebRtcAllowInputVolumeAdjustment,WebRtcAllowWgcUsingTexture,WebRtcApmDownmixCaptureAudioMethod,WebRtcAudioNeuralResidualEchoEstimation,WebRtcAV1HWEncode,WebRTCColorAccuracy,WebRtcEncodedTransformRememberMetadata,WebRtcEncodedTransformRememberVideoFrameType,WebRtcEncryptedRtpHeaderExtensions,WebRtcGenerateRemoteTrackIds,WebRtcH265L1T2,WebRtcH265L1T3,WebRTCHardwareVideoEncoderFrameDrop,WebRtcHideLocalIpsWithMdns,WebRtcHWDecoding,WebRtcHWEncoding,WebRtcIgnoreUnspecifiedColorSpace,WebRtcImplicitRollbackClearsPendingRemoteDescription,WebRtcLogCapturePipeline,WebRtcMacSharedImageEncode,WebrtcMediaCapabilitiesParameters,WebRtcNeuralResidualEchoEstimationAsyncInit,WebRtcOperationsChainTracksUnsettledPromises,WebRtcPipeWireCamera,WebRtcPqcForDtls,WebRtcRtpScriptTransformerFrameRestrictions,WebRtcSuppressDtlsStateChangeOnClose,WebRtcSuspendInhibition,WebRtcUseCaptureBeginTimestamp,WebRtcUseMinMaxVEADimensions,WebRtcVoiceIsolationDenoiser,WebRtcVoiceIsolationProcessingFifo,WebRtcWgcRequireBorder,WebRtcWgcWindowCroppingFallback".to_string(),
            "disable-dns-over-https".to_string(),
            "force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_string(),
        ]);
        let (profile_dir, profile_ephemeral) = match (&cfg.user_data_dir, cfg.ephemeral_profile) {
            (Some(dir), _) => (Some(dir.clone()), false),
            (None, true) => (
                Some(
                    std::env::temp_dir()
                        .join(format!("nyx-chromium-{}-{proxy_port}", std::process::id())),
                ),
                true,
            ),
            (None, false) => (None, false),
        };
        if let Some(dir) = &profile_dir {
            builder = builder.user_data_dir(dir.display().to_string());
        }
        let config = match builder.build() {
            Ok(c) => c,
            Err(e) => {
                proxy_task.abort();
                return Err(RenderError::BrowserGone(format!("browser config: {e}")));
            }
        };
        let (browser, mut handler) = match Browser::launch(config).await {
            Ok(pair) => pair,
            Err(e) => {
                proxy_task.abort();
                return Err(RenderError::BrowserGone(format!(
                    "browser launch (isolated): {e}"
                )));
            }
        };
        tokio::spawn(async move { while let Some(_event) = handler.next().await {} });
        let mut rt = ChromiumCdpRuntime::unlaunched();
        rt.browser = Some(browser);
        rt.capabilities = Capabilities {
            navigate: true,
            input: true,
            screenshot: true,
            // Managed launch (isolated): same screencast machinery as
            // the proxy-pointed launch the R12 probe measured.
            screencast: true,
            // Batch 2: cookie+localStorage storage-state export/import
            // contract-proved in CI (session contract suite).
            profiles: true,
            ..Capabilities::default()
        };
        rt.policy = cfg.policy;
        rt.counters = counters;
        rt.profile_dir = profile_dir;
        rt.profile_ephemeral = profile_ephemeral;
        rt.audit = audit;
        rt.proxy_task = Some(proxy_task);
        Ok(rt)
    }

    async fn launch_inner(cfg: LaunchConfig, audit: PolicyAudit) -> Result<Self, RenderError> {
        if cfg.no_sandbox {
            emit_audit(&audit, PolicyDecision::SandboxDisabled);
        }
        let grants = cfg.policy.grants.clone();
        let counters = Arc::new(ProxyCounters::default());
        // Proxy first: bind + spawn before Chromium starts, so the
        // browser's first byte already traverses enforcement.
        let (proxy_host, proxy_port, proxy_task) = start_filtering_proxy(
            grants,
            audit.clone(),
            Arc::clone(&counters),
            cfg.policy.max_bytes,
        )
        .await?;
        let mut builder = BrowserConfig::builder();
        if cfg.no_sandbox {
            builder = builder.no_sandbox();
        }
        if let Some(path) = &cfg.executable {
            builder = builder.chrome_executable(path);
        }
        // Force all TCP/HTTP(S) browser egress through the filtering proxy (incl.
        // loopback: `<-loopback` removes Chromium's implicit loopback
        // bypass) and disable DoH/browser-internal resolvers so the
        // proxy's resolve-once + pin is the only resolution that
        // matters. Flags are inert if a given build ignores one.
        // Single .args(vec) setter (not chained .arg pushes, whose
        // accumulation semantics may not survive — spike run
        // 49278527344 suggested earlier flags were lost).
        // NOTE: chromiumoxide prepends "--" to every config arg
        // (observed in spike run 49281207742's /proc cmdline dump:
        // our "--proxy-server=…" arrived as "----proxy-server=…"
        // and was inert). Pass bare `name=value` switch bodies.
        builder = builder.args(vec![
            format!("proxy-server=http://{proxy_host}:{proxy_port}"),
            "proxy-bypass-list=<-loopback>".to_string(),
            "disable-features=DnsOverHttps,AsyncDns,BuiltInDnsClient,WebTransport,Quic,WebRtcAllowDataChannelRecordingInWebrtcInternals,WebRtcAllowH265Receive,WebRtcAllowH265Send,WebRtcAllowInputVolumeAdjustment,WebRtcAllowWgcUsingTexture,WebRtcApmDownmixCaptureAudioMethod,WebRtcAudioNeuralResidualEchoEstimation,WebRtcAV1HWEncode,WebRTCColorAccuracy,WebRtcEncodedTransformRememberMetadata,WebRtcEncodedTransformRememberVideoFrameType,WebRtcEncryptedRtpHeaderExtensions,WebRtcGenerateRemoteTrackIds,WebRtcH265L1T2,WebRtcH265L1T3,WebRTCHardwareVideoEncoderFrameDrop,WebRtcHideLocalIpsWithMdns,WebRtcHWDecoding,WebRtcHWEncoding,WebRtcIgnoreUnspecifiedColorSpace,WebRtcImplicitRollbackClearsPendingRemoteDescription,WebRtcLogCapturePipeline,WebRtcMacSharedImageEncode,WebrtcMediaCapabilitiesParameters,WebRtcNeuralResidualEchoEstimationAsyncInit,WebRtcOperationsChainTracksUnsettledPromises,WebRtcPipeWireCamera,WebRtcPqcForDtls,WebRtcRtpScriptTransformerFrameRestrictions,WebRtcSuppressDtlsStateChangeOnClose,WebRtcSuspendInhibition,WebRtcUseCaptureBeginTimestamp,WebRtcUseMinMaxVEADimensions,WebRtcVoiceIsolationDenoiser,WebRtcVoiceIsolationProcessingFifo,WebRtcWgcRequireBorder,WebRtcWgcWindowCroppingFallback".to_string(),
            "disable-dns-over-https".to_string(),
            // M-K: WebRTC IP handling policy (switch verified in
            // Chromium content_switches.cc as
            // kForceWebRtcIPHandlingPolicy). Counting-UDP spike
            // evidence: BOTH `disable_non_proxied_udp` and
            // `default_public_interface_only` were present on the
            // cmdline yet Chrome 159 still sent 6 direct STUN UDP
            // packets to a loopback STUN listener (runs 49433042170,
            // 49435207166). The WebRtc* feature family (merged into
            // --disable-features above) is the remaining switch-level
            // candidate; see spike inventory for the disposition.
            "force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_string(),
        ]);
        // Profile: explicit user_data_dir wins (persistent, never
        // cleaned); otherwise an ephemeral per-launch temp dir
        // (created by Chromium, removed on Drop via the runtime).
        // Dedicated builder field (not an arg): chromiumoxide appends
        // its own --user-data-dir later in the command line, which
        // would override an --user-data-dir switch passed via args.
        let (profile_dir, profile_ephemeral) = match (&cfg.user_data_dir, cfg.ephemeral_profile) {
            (Some(dir), _) => (Some(dir.clone()), false),
            (None, true) => (
                Some(
                    std::env::temp_dir()
                        .join(format!("nyx-chromium-{}-{proxy_port}", std::process::id())),
                ),
                true,
            ),
            (None, false) => (None, false),
        };
        if let Some(dir) = &profile_dir {
            builder = builder.user_data_dir(dir.display().to_string());
        }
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
            // `capabilities()`); input/screenshot claimed after the
            // Batch D spike actions legs passed (click counter, fill
            // value, wait_for delayed element, PNG screenshot —
            // spike run 49431458593). profiles claimed after the
            // Batch 2 storage-state contract legs passed in CI.
            // screencast claimed for managed launches only (Batch 5):
            // the R12 partial-pass probe ran this exact proxy-pointed
            // launch (run 50024302727) and the Batch 5 contract test
            // re-proves the trait path on the pinned build; attached
            // runtimes stay false.
            capabilities: Capabilities {
                navigate: true,
                input: true,
                screenshot: true,
                screencast: true,
                profiles: true,
                ..Capabilities::default()
            },
            policy: cfg.policy,
            counters,
            robots_cache: Arc::new(nyx_fetch::RobotsCache::new()),
            pages_done: AtomicU64::new(0),
            active_deadline: None,
            profile_dir,
            profile_ephemeral,
            #[cfg(target_os = "linux")]
            isolated: None,
            audit,
            proxy_task: Some(proxy_task),
            attached_external: false,
            nav_epoch: std::sync::atomic::AtomicU64::new(0),
            last_dump: std::sync::Arc::new(std::sync::Mutex::new(None)),
            screencast: None,
        })
    }

    /// Accounting snapshot (Gate B M-G): pages loaded, proxy
    /// connections, forwarded bytes both ways, dropped audit events.
    pub fn stats(&self) -> RenderStats {
        RenderStats {
            pages: self.pages_done.load(Ordering::Relaxed),
            connections: self.counters.connections.load(Ordering::Relaxed),
            bytes_in: self.counters.bytes_in.load(Ordering::Relaxed),
            bytes_out: self.counters.bytes_out.load(Ordering::Relaxed),
            audit_dropped: self
                .policy
                .audit_dropped_counter
                .as_ref()
                .map(|c| c.load(Ordering::Relaxed))
                .unwrap_or(0),
        }
    }

    /// Deadline of the most recent navigation attempt (overall
    /// budget incl. pre-checks + load), for callers budgeting a
    /// post-navigation settle phase against the same deadline.
    pub fn navigation_deadline(&self) -> Option<Instant> {
        self.active_deadline
    }

    /// Profile directory in use (ephemeral temp dir or configured
    /// persistent `user_data_dir`).
    pub fn profile_dir(&self) -> Option<&Path> {
        self.profile_dir.as_deref()
    }

    /// Whether the profile directory is ephemeral (removed on close).
    pub fn is_ephemeral_profile(&self) -> bool {
        self.profile_ephemeral
    }

    /// Current page URL after redirects, when known.
    pub async fn page_url(&self) -> Option<String> {
        let page = self.page.as_ref()?;
        page.url().await.ok().flatten()
    }

    /// Close the current page and terminate the browser process
    /// cleanly (profile-dir persistence legs rely on a real shutdown
    /// so locks flush before a same-dir relaunch).
    pub async fn close(&mut self) -> Result<(), RenderError> {
        // Stop any live screencast stream first (listener task +
        // CDP stop, best-effort) so no frame task outlives the page.
        let _ = <Self as BrowserRuntime>::stop_screencast(self).await;
        if let Some(task) = self.proxy_task.take() {
            task.abort();
        }
        if let Some(page) = self.page.take() {
            let _ = page.close().await;
        }
        if self.attached_external {
            // Attached to a foreign browser (FR-21): closing our
            // connection must never terminate the endpoint browser.
            self.browser.take();
            return Ok(());
        }
        if let Some(mut browser) = self.browser.take() {
            browser
                .close()
                .await
                .map_err(|e| RenderError::BrowserGone(format!("browser close: {e}")))?;
        }
        #[cfg(target_os = "linux")]
        if let Some(net) = self.isolated.take() {
            teardown_isolated_sync(&net);
        }
        Ok(())
    }

    /// Poll page content until non-empty and stable across two
    /// consecutive polls (Spike S4 settle helper), bounded by
    /// [`SETTLE_TIMEOUT_MS`]; on timeout the last non-empty content
    /// is returned (best effort) — extraction quality gates upstream
    /// decide whether thin content is acceptable.
    pub async fn wait_for_settled_content(&self) -> Result<String, RenderError> {
        self.settle_with_timeout_ms(SETTLE_TIMEOUT_MS).await
    }

    /// Settle bounded by an overall-budget remainder (e.g. from
    /// `navigation_deadline()`), so pre-check + load + settle share
    /// one navigation budget instead of stacking independent ones.
    pub async fn wait_for_settled_content_within(
        &self,
        budget: Duration,
    ) -> Result<String, RenderError> {
        self.settle_with_timeout_ms(budget.as_millis() as u64).await
    }

    async fn settle_with_timeout_ms(&self, timeout_ms: u64) -> Result<String, RenderError> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut prev: Option<String> = None;
        let mut stable = 0u32;
        let mut last = String::new();
        loop {
            let content = self.page_content().await?;
            if !content.trim().is_empty() {
                if prev.as_deref() == Some(content.as_str()) {
                    stable += 1;
                    if stable >= 2 {
                        return Ok(content);
                    }
                } else {
                    stable = 0;
                }
                last = content.clone();
                prev = Some(content);
            }
            if Instant::now() >= deadline {
                if last.trim().is_empty() {
                    return Err(RenderError::NavigationTimeout(
                        "page content never became non-empty within settle window".to_string(),
                    ));
                }
                return Ok(last);
            }
            tokio::time::sleep(Duration::from_millis(SETTLE_POLL_MS)).await;
        }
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
            // Gate order: scheme -> capability claim -> enforcement
            // health -> browser existence -> page budget -> SSRF
            // pre-check -> robots pre-check -> deadline-bounded load.
            // Every refusal emits exactly one audit decision.
            // One overall navigation budget (Gate B closeout): pre-checks,
            // load, and (via navigation_deadline()) the caller's settle
            // all draw from this single deadline.
            let nav_deadline = Instant::now() + self.policy.navigation_timeout;
            self.active_deadline = Some(nav_deadline);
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
            if !self.proxy_alive() && !self.attached_external {
                emit_audit(
                    &self.audit,
                    PolicyDecision::Deny("render proxy unavailable (enforcement down)".to_string()),
                );
                return Err(RenderError::NavigationFailed(
                    "render proxy unavailable (enforcement down)".to_string(),
                ));
            }
            if self.pages_done.load(Ordering::Relaxed) >= self.policy.max_pages as u64 {
                let reason = format!(
                    "page budget exceeded ({}/{})",
                    self.pages_done.load(Ordering::Relaxed),
                    self.policy.max_pages
                );
                emit_audit(&self.audit, PolicyDecision::Deny(reason.clone()));
                return Err(RenderError::BudgetExceeded(reason));
            }
            self.counters
                .budget_exceeded
                .store(false, Ordering::Relaxed);
            let browser = self
                .browser
                .as_ref()
                .ok_or_else(|| RenderError::BrowserGone("browser not launched".to_string()))?;
            // Main-URL policy pre-check BEFORE touching the current
            // page: a policy-denied navigation leaves the previous
            // page intact. The proxy re-classifies the same URL on
            // the wire regardless; this pre-check only decides page
            // survival + gives a precise refusal cause.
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
                if remaining_of(nav_deadline).is_zero() {
                    let reason = format!("navigation deadline exceeded before pre-check: {url}");
                    emit_audit(&self.audit, PolicyDecision::Deny(reason.clone()));
                    return Err(RenderError::NavigationTimeout(reason));
                }
                let precheck =
                    match resolve_proxy_host_within(&host, remaining_of(nav_deadline)).await {
                        Ok(ips) => proxy_policy_decision(
                            parsed.scheme(),
                            &host,
                            port,
                            &ips,
                            &self.policy.grants,
                        ),
                        Err(reason) => PolicyDecision::Deny(reason),
                    };
                if let PolicyDecision::Deny(reason) = precheck {
                    emit_audit(&self.audit, PolicyDecision::Deny(reason.clone()));
                    return Err(RenderError::NavigationFailed(format!(
                        "blocked by render policy: {reason}"
                    )));
                }
                if remaining_of(nav_deadline).is_zero() {
                    let reason = format!("navigation deadline exceeded before robots check: {url}");
                    emit_audit(&self.audit, PolicyDecision::Deny(reason.clone()));
                    return Err(RenderError::NavigationTimeout(reason));
                }
                // Robots pre-check for the MAIN navigation only (Gate B
                // M-H; subresource robots is the crawler's job — the
                // proxy classifies subresources by SSRF policy only).
                if self.policy.respect_robots {
                    let overridden = self
                        .policy
                        .robots_override
                        .as_ref()
                        .map(nyx_fetch::RobotsOverride::allows_bypass)
                        .unwrap_or(false);
                    if overridden {
                        let reason = self
                            .policy
                            .robots_override
                            .as_ref()
                            .map(|o| {
                                if o.attestation.trim().is_empty() {
                                    o.reason.clone()
                                } else {
                                    format!("{} (attestation: {})", o.reason, o.attestation)
                                }
                            })
                            .unwrap_or_default();
                        emit_audit(&self.audit, PolicyDecision::RobotsBypass(reason));
                    } else {
                        let fetch_opts = nyx_fetch::FetchOptions {
                            private_grants: self
                                .policy
                                .grants
                                .iter()
                                .map(|g| nyx_fetch::PrivateHostGrant {
                                    hosts: vec![g.host.clone()],
                                    reason: g.reason.clone(),
                                })
                                .collect(),
                            robots_override: self.policy.robots_override.clone(),
                            timeout: remaining_of(nav_deadline),
                            ..nyx_fetch::FetchOptions::default()
                        };
                        match nyx_fetch::check_robots(&url, &fetch_opts, &self.robots_cache).await {
                            Ok(()) => {}
                            Err(nyx_fetch::FetchError::RobotsDisallowed(path)) => {
                                emit_audit(
                                    &self.audit,
                                    PolicyDecision::Deny(format!("robots: {path}")),
                                );
                                return Err(RenderError::RobotsDisallowed(path));
                            }
                            Err(e) => {
                                emit_audit(
                                    &self.audit,
                                    PolicyDecision::Deny(format!("robots check failed: {e}")),
                                );
                                return Err(RenderError::NavigationFailed(format!(
                                    "robots check failed: {e}"
                                )));
                            }
                        }
                    }
                }
            }
            // Deadline-bounded load: close the superseded page
            // explicitly (no leaked pages), then goto. All egress
            // from `goto` traverses the filtering proxy.
            let timeout_dur = remaining_of(nav_deadline);
            let mut old_page = self.page.take();
            let load = async {
                if let Some(old) = old_page.take() {
                    let _ = old.close().await;
                }
                let page = browser
                    .new_page("about:blank")
                    .await
                    .map_err(|e| RenderError::NavigationFailed(format!("new page: {e}")))?;
                match page.goto(url.as_str()).await {
                    Ok(_) => Ok(page),
                    Err(e) => {
                        let _ = page.close().await;
                        Err(RenderError::NavigationFailed(format!("goto {url}: {e}")))
                    }
                }
            };
            match tokio::time::timeout(timeout_dur, load).await {
                Err(_elapsed) => {
                    // Budget trip during the load surfaces as the distinct
                    // BudgetExceeded kind, not a generic failure/timeout.
                    if self.counters.budget_exceeded.load(Ordering::Relaxed) {
                        let reason = format!(
                            "byte budget exceeded during navigation to {url} ({} bytes)",
                            self.counters.total_bytes()
                        );
                        emit_audit(&self.audit, PolicyDecision::Deny(reason.clone()));
                        return Err(RenderError::BudgetExceeded(reason));
                    }
                    let reason = format!(
                        "navigation deadline exceeded ({:?}): {url}",
                        self.policy.navigation_timeout
                    );
                    emit_audit(&self.audit, PolicyDecision::Deny(reason.clone()));
                    Err(RenderError::NavigationTimeout(reason))
                }
                Ok(Err(e)) => {
                    if self.counters.budget_exceeded.load(Ordering::Relaxed) {
                        let reason = format!(
                            "byte budget exceeded during navigation to {url} ({} bytes)",
                            self.counters.total_bytes()
                        );
                        emit_audit(&self.audit, PolicyDecision::Deny(reason.clone()));
                        return Err(RenderError::BudgetExceeded(reason));
                    }
                    Err(e)
                }
                Ok(Ok(page)) => {
                    self.page = Some(page);
                    self.pages_done.fetch_add(1, Ordering::Relaxed);
                    if self.counters.budget_exceeded.load(Ordering::Relaxed) {
                        let reason = format!(
                            "byte budget exceeded during navigation to {url} ({} bytes)",
                            self.counters.total_bytes()
                        );
                        emit_audit(&self.audit, PolicyDecision::Deny(reason.clone()));
                        return Err(RenderError::BudgetExceeded(reason));
                    }
                    Ok(())
                }
            }
        }
    }

    fn click(
        &mut self,
        selector: &str,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let selector = selector.to_string();
        async move {
            let page = self
                .page
                .as_ref()
                .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
            page.find_element(selector.as_str())
                .await
                .map_err(|e| {
                    RenderError::NavigationFailed(format!("find_element {selector}: {e}"))
                })?
                .click()
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("click {selector}: {e}")))?;
            Ok(())
        }
    }

    fn fill(
        &mut self,
        selector: &str,
        text: &str,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let selector = selector.to_string();
        let text = text.to_string();
        async move {
            let page = self
                .page
                .as_ref()
                .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
            let element = page.find_element(selector.as_str()).await.map_err(|e| {
                RenderError::NavigationFailed(format!("find_element {selector}: {e}"))
            })?;
            element
                .click()
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("click {selector}: {e}")))?;
            element
                .type_str(text.as_str())
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("fill {selector}: {e}")))?;
            Ok(())
        }
    }

    fn wait_for(
        &mut self,
        selector: &str,
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let selector = selector.to_string();
        async move {
            let page = self
                .page
                .as_ref()
                .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
            let deadline = Instant::now() + timeout;
            loop {
                if page.find_element(selector.as_str()).await.is_ok() {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err(RenderError::NavigationTimeout(format!(
                        "wait_for {selector} timed out after {timeout:?}"
                    )));
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }

    async fn screenshot(&mut self) -> Result<Vec<u8>, RenderError> {
        use chromiumoxide::page::ScreenshotParams;
        let page = self
            .page
            .as_ref()
            .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
        page.screenshot(ScreenshotParams::default())
            .await
            .map_err(|e| RenderError::NavigationFailed(format!("screenshot: {e}")))
    }

    // --- Phase 3 typed session surface ---

    fn navigate_typed(
        &mut self,
        req: &nyx_iface::NavigateRequest,
    ) -> impl std::future::Future<Output = Result<nyx_iface::NavigateOutcome, RenderError>> + Send
    {
        let url = req.url.clone();
        async move {
            self.navigate(&url).await?;
            let final_url = self.page_url().await.unwrap_or_else(|| url.clone());
            Ok(nyx_iface::NavigateOutcome {
                final_url,
                navigation_epoch: self
                    .nav_epoch
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    + 1,
            })
        }
    }

    fn click_typed(
        &mut self,
        t: &nyx_iface::Target,
        mode: nyx_iface::ClickMode,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let t = t.clone();
        async move {
            match mode {
                nyx_iface::ClickMode::Coord => {
                    let nyx_iface::Target::Coord { x, y } = t else {
                        return Err(RenderError::ElementNotFound(
                            "coord click mode requires a Coord target".to_string(),
                        ));
                    };
                    let page = self
                        .page
                        .as_ref()
                        .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
                    let point = chromiumoxide::layout::Point { x, y };
                    page.click(point)
                        .await
                        .map_err(|e| RenderError::NavigationFailed(format!("coord click: {e}")))?;
                    Ok(())
                }
                nyx_iface::ClickMode::Dom => {
                    let element = self.resolve_target_inner(&t).await?;
                    element
                        .click()
                        .await
                        .map_err(|e| RenderError::NavigationFailed(format!("click: {e}")))?;
                    Ok(())
                }
            }
        }
    }

    fn fill_typed(
        &mut self,
        t: &nyx_iface::Target,
        value: &str,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let t = t.clone();
        let value = value.to_string();
        async move {
            let element = self.resolve_target_inner(&t).await?;
            element
                .click()
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("fill click: {e}")))?;
            element
                .type_str(value.as_str())
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("fill: {e}")))?;
            Ok(())
        }
    }

    fn select_typed(
        &mut self,
        t: &nyx_iface::Target,
        choice: &nyx_iface::SelectChoice,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let t = t.clone();
        let choice = choice.clone();
        async move {
            let element = self.resolve_target_inner(&t).await?;
            // Native select semantics (value + change/input events)
            // dispatched from a page-scope snippet: below the trait,
            // after fingerprint-checked resolution above it.
            let (by, needle) = match &choice {
                nyx_iface::SelectChoice::Value { value } => ("value", value.clone()),
                nyx_iface::SelectChoice::Label { label } => ("label", label.clone()),
                nyx_iface::SelectChoice::Index { index } => ("index", index.to_string()),
            };
            let script = format!(
                r#"(() => {{
                    const el = document.querySelector(arguments[0]);
                    if (!el || el.tagName !== 'SELECT') return 'not-a-select';
                    const by = {by:?}; const needle = {needle:?};
                    let opt = null;
                    for (const o of el.options) {{
                        if (by === 'value' && o.value === needle) {{ opt = o; break; }}
                        if (by === 'label' && (o.label || o.textContent || '').trim() === needle) {{ opt = o; break; }}
                    }}
                    if (!opt && by === 'index') opt = el.options[parseInt(needle, 10)] || null;
                    if (!opt) return 'no-such-option';
                    el.value = opt.value;
                    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                    return 'ok';
                }})()"#
            );
            // Resolution above guarantees a CSS-findable element only
            // for Css targets; for other target kinds re-resolve via
            // the dump fingerprint path (css fallback covered below).
            let selector_css = match &t {
                nyx_iface::Target::Css { selector } => Some(selector.clone()),
                _ => None,
            };
            let result = if let Some(sel) = selector_css {
                let script = script.replace("arguments[0]", &format!("{sel:?}"));
                let page = self
                    .page
                    .as_ref()
                    .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
                let res = page
                    .evaluate(script.as_str())
                    .await
                    .map_err(|e| RenderError::NavigationFailed(format!("select: {e}")))?;
                res.value().cloned()
            } else {
                // Non-CSS targets: run the same snippet against the
                // already fingerprint-resolved element (`this`).
                let fn_src = format!(
                    "function() {{ const el = this; if (!el || el.tagName !== 'SELECT') return 'not-a-select'; \
                     const by = {by:?}; const needle = {needle:?}; let opt = null; \
                     for (const o of el.options) {{ \
                       if (by === 'value' && o.value === needle) {{ opt = o; break; }} \
                       if (by === 'label' && (o.label || o.textContent || '').trim() === needle) {{ opt = o; break; }} \
                     }} \
                     if (!opt && by === 'index') opt = el.options[parseInt(needle, 10)] || null; \
                     if (!opt) return 'no-such-option'; el.value = opt.value; \
                     el.dispatchEvent(new Event('input', {{ bubbles: true }})); \
                     el.dispatchEvent(new Event('change', {{ bubbles: true }})); return 'ok'; }}"
                );
                let resp = element
                    .call_js_fn(fn_src.as_str(), false)
                    .await
                    .map_err(|e| RenderError::NavigationFailed(format!("select: {e}")))?;
                resp.result.value
            };
            match result.as_ref().and_then(|v| v.as_str()) {
                Some("ok") => Ok(()),
                Some(other) => Err(RenderError::ElementNotFound(format!(
                    "select failed: {other}"
                ))),
                None => Err(RenderError::ElementNotFound(
                    "select: no result".to_string(),
                )),
            }
        }
    }

    fn hover(
        &mut self,
        t: &nyx_iface::Target,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let t = t.clone();
        async move {
            let element = self.resolve_target_inner(&t).await?;
            element
                .hover()
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("hover: {e}")))?;
            Ok(())
        }
    }

    fn scroll(
        &mut self,
        spec: &nyx_iface::ScrollSpec,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let spec = spec.clone();
        async move {
            let page = self
                .page
                .as_ref()
                .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
            match &spec {
                nyx_iface::ScrollSpec::Top => {
                    page.evaluate("window.scrollTo(0, 0)")
                        .await
                        .map_err(|e| RenderError::NavigationFailed(format!("scroll: {e}")))?;
                }
                nyx_iface::ScrollSpec::Bottom => {
                    page.evaluate(
                        "window.scrollTo(0, document.body ? document.body.scrollHeight : 0)",
                    )
                    .await
                    .map_err(|e| RenderError::NavigationFailed(format!("scroll: {e}")))?;
                }
                nyx_iface::ScrollSpec::Amount { dx, dy } => {
                    page.evaluate(format!("window.scrollBy({dx}, {dy})").as_str())
                        .await
                        .map_err(|e| RenderError::NavigationFailed(format!("scroll: {e}")))?;
                }
                nyx_iface::ScrollSpec::Target { target } => {
                    let element = self.resolve_target_inner(target).await?;
                    element
                        .scroll_into_view()
                        .await
                        .map_err(|e| RenderError::NavigationFailed(format!("scroll: {e}")))?;
                }
            }
            Ok(())
        }
    }

    fn press_key(
        &mut self,
        key: &str,
        modifiers: &[String],
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let key = key.to_string();
        let modifiers = modifiers.to_vec();
        async move {
            let (code, vk, mut bits, is_char): (String, i64, i64, bool) = match key.as_str() {
                "Enter" => ("Enter".into(), 13, 0, false),
                "Escape" => ("Escape".into(), 27, 0, false),
                "Tab" => ("Tab".into(), 9, 0, false),
                "Backspace" => ("Backspace".into(), 8, 0, false),
                "Delete" => ("Delete".into(), 46, 0, false),
                "ArrowUp" => ("ArrowUp".into(), 38, 0, false),
                "ArrowDown" => ("ArrowDown".into(), 40, 0, false),
                "ArrowLeft" => ("ArrowLeft".into(), 37, 0, false),
                "ArrowRight" => ("ArrowRight".into(), 39, 0, false),
                "Home" => ("Home".into(), 36, 0, false),
                "End" => ("End".into(), 35, 0, false),
                "PageUp" => ("PageUp".into(), 33, 0, false),
                "PageDown" => ("PageDown".into(), 34, 0, false),
                " " | "Space" => ("Space".into(), 32, 0, true),
                single if single.chars().count() == 1 => {
                    let mut c = single.chars().next().unwrap();
                    if c.is_ascii_lowercase() {
                        c = c.to_ascii_uppercase();
                    }
                    (
                        format!("Key{c}"),
                        c as i64,
                        0,
                        c.is_ascii_alphabetic() || c.is_ascii_digit(),
                    )
                }
                other => {
                    return Err(RenderError::ElementNotFound(format!(
                        "unknown key name: {other}"
                    )))
                }
            };
            for m in &modifiers {
                bits |= match m.to_ascii_lowercase().as_str() {
                    "alt" => 1,
                    "ctrl" | "control" => 2,
                    "meta" | "cmd" | "command" => 4,
                    "shift" => 8,
                    other => {
                        return Err(RenderError::ElementNotFound(format!(
                            "unknown modifier: {other}"
                        )))
                    }
                };
            }
            let page = self
                .page
                .as_ref()
                .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
            use chromiumoxide::cdp::browser_protocol::input::{
                DispatchKeyEventParams, DispatchKeyEventType,
            };
            let down = DispatchKeyEventParams {
                r#type: if is_char {
                    DispatchKeyEventType::Char
                } else {
                    DispatchKeyEventType::KeyDown
                },
                modifiers: Some(bits),
                timestamp: None,
                text: if is_char { Some(key.clone()) } else { None },
                unmodified_text: None,
                key_identifier: None,
                code: Some(code.clone()),
                key: Some(key.clone()),
                windows_virtual_key_code: Some(vk),
                native_virtual_key_code: None,
                auto_repeat: None,
                is_keypad: None,
                is_system_key: None,
                location: None,
                commands: None,
            };
            page.execute(down)
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("press_key down: {e}")))?;
            if !is_char {
                let up = DispatchKeyEventParams {
                    r#type: DispatchKeyEventType::KeyUp,
                    modifiers: Some(bits),
                    timestamp: None,
                    text: None,
                    unmodified_text: None,
                    key_identifier: None,
                    code: Some(code),
                    key: Some(key),
                    windows_virtual_key_code: Some(vk),
                    native_virtual_key_code: None,
                    auto_repeat: None,
                    is_keypad: None,
                    is_system_key: None,
                    location: None,
                    commands: None,
                };
                page.execute(up)
                    .await
                    .map_err(|e| RenderError::NavigationFailed(format!("press_key up: {e}")))?;
            }
            Ok(())
        }
    }

    fn wait_for_typed(
        &mut self,
        spec: &nyx_iface::WaitSpec,
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let spec = spec.clone();
        async move {
            let deadline = Instant::now() + timeout;
            loop {
                let hit = match &spec {
                    nyx_iface::WaitSpec::Selector { target } => {
                        self.resolve_target_inner(target).await.is_ok()
                    }
                    nyx_iface::WaitSpec::Text { text } => {
                        let content = self.page_content().await.unwrap_or_default();
                        content.contains(text.as_str())
                    }
                    nyx_iface::WaitSpec::Url { contains } => {
                        let url = self.page_url().await.unwrap_or_default();
                        url.contains(contains.as_str())
                    }
                    nyx_iface::WaitSpec::Sleep { ms } => {
                        tokio::time::sleep(Duration::from_millis(*ms)).await;
                        true
                    }
                };
                if hit {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err(RenderError::ElementNotFound(format!(
                        "wait_for timed out after {timeout:?}"
                    )));
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }

    fn screenshot_typed(
        &mut self,
        full: bool,
        format: &str,
    ) -> impl std::future::Future<Output = Result<Vec<u8>, RenderError>> + Send {
        let format = format.to_string();
        async move {
            use chromiumoxide::cdp::browser_protocol::page::CaptureScreenshotFormat;
            use chromiumoxide::page::ScreenshotParams;
            let page = self
                .page
                .as_ref()
                .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
            let fmt = match format.to_ascii_lowercase().as_str() {
                "jpeg" | "jpg" => CaptureScreenshotFormat::Jpeg,
                "png" => CaptureScreenshotFormat::Png,
                other => {
                    return Err(RenderError::ElementNotFound(format!(
                        "unsupported screenshot format: {other}"
                    )))
                }
            };
            let params = ScreenshotParams::builder()
                .format(fmt)
                .full_page(full)
                .build();
            page.screenshot(params)
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("screenshot: {e}")))
        }
    }

    fn evaluate(
        &mut self,
        script: &str,
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<serde_json::Value, RenderError>> + Send {
        let script = script.to_string();
        async move {
            let page = self
                .page
                .as_ref()
                .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
            let fut = page.evaluate(script.as_str());
            let result = match tokio::time::timeout(timeout, fut).await {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    return Err(RenderError::EvaluateDenied(format!("evaluate failed: {e}")))
                }
                Err(_) => {
                    return Err(RenderError::EvaluateDenied(format!(
                        "evaluate timed out after {timeout:?}"
                    )))
                }
            };
            let value = result.value().cloned().unwrap_or(serde_json::Value::Null);
            let encoded = serde_json::to_string(&value).unwrap_or_default();
            if encoded.len() > 1_048_576 {
                return Err(RenderError::EvaluateDenied(
                    "evaluate result exceeds 1 MiB cap".to_string(),
                ));
            }
            Ok(value)
        }
    }

    #[allow(clippy::manual_async_fn)]
    fn dom_dump_interactive(
        &mut self,
    ) -> impl std::future::Future<Output = Result<nyx_iface::ElementDump, RenderError>> + Send {
        async move {
            let page = self
                .page
                .as_ref()
                .ok_or(RenderError::UnsupportedCapability("no page loaded"))?;
            let url = page.url().await.ok().flatten().unwrap_or_default();
            let epoch = self
                .nav_epoch
                .load(std::sync::atomic::Ordering::Relaxed)
                .max(1);
            // Deterministic interactive filter (architecture §1.4):
            // document order, visible-only best effort via computed
            // style + box size, interactive tags/roles only. JS runs
            // below the trait; values/attributes are never dumped.
            let script = r#"(() => {
                const INTERACTIVE_TAGS = new Set(['BUTTON','INPUT','SELECT','TEXTAREA']);
                const INTERACTIVE_ROLES = new Set(['button','link','textbox','combobox','checkbox','radio','switch','tab','menuitem']);
                const out = [];
                const all = document.querySelectorAll('a[href],button,input,select,textarea,[contenteditable],[tabindex],[role]');
                for (const el of all) {
                    const tag = el.tagName.toLowerCase();
                    const role = (el.getAttribute && el.getAttribute('role')) || '';
                    const isInteractive =
                        (tag === 'a' && el.hasAttribute('href')) ||
                        INTERACTIVE_TAGS.has(el.tagName) ||
                        el.hasAttribute('contenteditable') ||
                        (() => { const t = el.getAttribute && el.getAttribute('tabindex'); return t !== null && parseInt(t, 10) >= 0; })() ||
                        INTERACTIVE_ROLES.has(role);
                    if (!isInteractive) continue;
                    if (tag === 'input' && (el.getAttribute('type') || '').toLowerCase() === 'hidden') continue;
                    const cs = window.getComputedStyle(el);
                    const rect = el.getBoundingClientRect();
                    const visible = cs.display !== 'none' && cs.visibility !== 'hidden' && rect.width > 0 && rect.height > 0;
                    if (!visible) continue;
                    let path = '';
                    let node = el;
                    let depth = 0;
                    while (node && node.parentElement && depth < 6) {
                        const parent = node.parentElement;
                        const sibs = Array.prototype.filter.call(parent.children, c => c.tagName === node.tagName);
                        path = '/' + node.tagName.toLowerCase() + '[' + (sibs.indexOf(node) + 1) + ']' + path;
                        node = parent; depth++;
                    }
                    const name = (el.getAttribute && (el.getAttribute('aria-label') || el.getAttribute('name') || el.getAttribute('id'))) || '';
                    const text = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 200);
                    out.push({
                        tag: tag,
                        role: role || null,
                        name: name ? name.slice(0, 200) : null,
                        text: text || null,
                        input_type: tag === 'input' ? (el.getAttribute('type') || 'text') : null,
                        enabled: !el.disabled,
                        visible: visible,
                        path: path
                    });
                    if (out.length >= 500) break;
                }
                return out;
            })()"#;
            let result = page
                .evaluate(script)
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("dom dump: {e}")))?;
            let items = result.value().cloned().unwrap_or(serde_json::Value::Null);
            let arr = items.as_array().cloned().unwrap_or_default();
            let truncated = arr.len() >= 500;
            let mut elements = Vec::with_capacity(arr.len());
            for (idx, item) in arr.iter().enumerate() {
                let get = |k: &str| item.get(k).and_then(|v| v.as_str()).map(str::to_string);
                let tag = get("tag").unwrap_or_default();
                let role = get("role");
                let name = get("name");
                let text = get("text");
                let path = get("path").unwrap_or_default();
                let fingerprint = {
                    use sha2::{Digest, Sha256};
                    let mut hasher = Sha256::new();
                    hasher.update(format!(
                        "{tag}|{}|{}|{path}",
                        role.as_deref().unwrap_or(""),
                        name.as_deref().unwrap_or("")
                    ));
                    hex_lower(&hasher.finalize())
                };
                elements.push(nyx_iface::ElementRef {
                    ref_id: format!("n{}", idx + 1),
                    tag,
                    role,
                    name,
                    text,
                    input_type: get("input_type"),
                    enabled: item
                        .get("enabled")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true),
                    visible: item
                        .get("visible")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    fingerprint,
                });
            }
            let dump = nyx_iface::ElementDump {
                dump_version: 1,
                navigation_epoch: epoch,
                url,
                elements,
                dump_truncated: truncated,
            };
            *self.last_dump.lock().unwrap_or_else(|e| e.into_inner()) = Some(dump.clone());
            Ok(dump)
        }
    }

    #[allow(clippy::manual_async_fn)]
    fn export_storage_state(
        &mut self,
    ) -> impl std::future::Future<Output = Result<nyx_iface::StorageState, RenderError>> + Send
    {
        async move {
            // Storage ops can precede the first navigation (profile
            // import at mount): create the blank page lazily, exactly
            // as `navigate` does.
            let page = match self.page.clone() {
                Some(p) => p,
                None => {
                    let browser = self
                        .browser
                        .as_ref()
                        .ok_or(RenderError::UnsupportedCapability("no browser"))?;
                    let page = browser
                        .new_page("about:blank")
                        .await
                        .map_err(|e| RenderError::NavigationFailed(format!("new page: {e}")))?;
                    self.page = Some(page.clone());
                    page
                }
            };
            // Cookies (all contexts domains, incl. HttpOnly) via the
            // CDP Storage domain below the trait.
            use chromiumoxide::cdp::browser_protocol::storage::GetCookiesParams;
            let res = page
                .execute(GetCookiesParams::default())
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("getCookies: {e}")))?;
            let mut cookies = Vec::with_capacity(res.cookies.len());
            for c in &res.cookies {
                // Field extraction via JSON: avoids depending on the
                // generated enum spellings above the trait.
                let v = serde_json::to_value(c).unwrap_or(serde_json::Value::Null);
                let get = |k: &str| v.get(k).cloned().unwrap_or(serde_json::Value::Null);
                let same_site = get("sameSite")
                    .as_str()
                    .map(str::to_string)
                    .filter(|s| !s.is_empty());
                cookies.push(nyx_iface::CookieRecord {
                    name: get("name").as_str().unwrap_or_default().to_string(),
                    value: get("value").as_str().unwrap_or_default().to_string(),
                    domain: get("domain").as_str().unwrap_or_default().to_string(),
                    path: get("path").as_str().unwrap_or_default().to_string(),
                    expires: get("expires").as_f64().filter(|x| *x > 0.0),
                    http_only: get("httpOnly").as_bool().unwrap_or(false),
                    secure: get("secure").as_bool().unwrap_or(false),
                    same_site,
                });
            }
            // localStorage of the current origin (Nyx-authored JS
            // below the trait; reads are data for the sealed store).
            let script = r#"(() => {
                const origin = location.origin;
                const items = [];
                try {
                    for (let i = 0; i < localStorage.length; i++) {
                        const k = localStorage.key(i);
                        items.push({ key: k, value: localStorage.getItem(k) });
                    }
                } catch (e) { /* storage unavailable on this origin */ }
                return { origin: origin, items: items };
            })()"#;
            let result = page
                .evaluate(script)
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("localStorage export: {e}")))?;
            let value = result.value().cloned().unwrap_or(serde_json::Value::Null);
            let origin = value
                .get("origin")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let mut local_storage = Vec::new();
            if let Some(items) = value.get("items").and_then(|v| v.as_array()) {
                for item in items {
                    local_storage.push(nyx_iface::LocalStorageEntry {
                        origin: origin.clone(),
                        key: item
                            .get("key")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string(),
                        value: item
                            .get("value")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string(),
                    });
                }
            }
            Ok(nyx_iface::StorageState {
                version: 1,
                cookies,
                local_storage,
            })
        }
    }

    fn import_cookies(
        &mut self,
        cookies: &[nyx_iface::CookieRecord],
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let cookies = cookies.to_vec();
        async move {
            // Storage ops can precede the first navigation (profile
            // import at mount): create the blank page lazily, exactly
            // as `navigate` does.
            let page = match self.page.clone() {
                Some(p) => p,
                None => {
                    let browser = self
                        .browser
                        .as_ref()
                        .ok_or(RenderError::UnsupportedCapability("no browser"))?;
                    let page = browser
                        .new_page("about:blank")
                        .await
                        .map_err(|e| RenderError::NavigationFailed(format!("new page: {e}")))?;
                    self.page = Some(page.clone());
                    page
                }
            };
            use chromiumoxide::cdp::browser_protocol::storage::SetCookiesParams;
            let params_json: Vec<serde_json::Value> = cookies
                .iter()
                .map(|c| {
                    let mut obj = serde_json::json!({
                        "name": c.name,
                        "value": c.value,
                        "domain": c.domain,
                        "path": c.path,
                        "secure": c.secure,
                        "httpOnly": c.http_only,
                    });
                    if let Some(expires) = c.expires {
                        obj["expires"] = serde_json::json!(expires);
                    }
                    if let Some(same_site) = &c.same_site {
                        obj["sameSite"] = serde_json::json!(same_site);
                    }
                    obj
                })
                .collect();
            let params: SetCookiesParams = serde_json::from_value(
                serde_json::json!({ "cookies": params_json }),
            )
            .map_err(|e| RenderError::NavigationFailed(format!("setCookies params: {e}")))?;
            page.execute(params)
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("setCookies: {e}")))?;
            Ok(())
        }
    }

    fn import_local_storage(
        &mut self,
        origin: &str,
        entries: &[nyx_iface::LocalStorageEntry],
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let origin = origin.to_string();
        let entries = entries.to_vec();
        async move {
            // Storage ops can precede the first navigation (profile
            // import at mount): create the blank page lazily, exactly
            // as `navigate` does.
            let page = match self.page.clone() {
                Some(p) => p,
                None => {
                    let browser = self
                        .browser
                        .as_ref()
                        .ok_or(RenderError::UnsupportedCapability("no browser"))?;
                    let page = browser
                        .new_page("about:blank")
                        .await
                        .map_err(|e| RenderError::NavigationFailed(format!("new page: {e}")))?;
                    self.page = Some(page.clone());
                    page
                }
            };
            let current = page.url().await.ok().flatten().unwrap_or_default();
            let current_origin = match url::Url::parse(&current) {
                Ok(u) => match u.port() {
                    Some(p) => format!("{}://{}:{p}", u.scheme(), u.host_str().unwrap_or_default()),
                    None => format!("{}://{}", u.scheme(), u.host_str().unwrap_or_default()),
                },
                Err(_) => String::new(),
            };
            if current_origin != origin {
                return Err(RenderError::ElementNotFound(format!(
                    "localStorage import requires the page at {origin} (currently {current_origin})"
                )));
            }
            let items: Vec<serde_json::Value> = entries
                .iter()
                .map(|e| serde_json::json!({ "key": e.key, "value": e.value }))
                .collect();
            let items_json = serde_json::to_string(&items).unwrap_or_else(|_| "[]".into());
            let script = format!(
                "(() => {{ const items = {items_json}; for (const it of items) localStorage.setItem(it.key, it.value); return 'ok'; }})()"
            );
            page.evaluate(script.as_str())
                .await
                .map_err(|e| RenderError::NavigationFailed(format!("localStorage import: {e}")))?;
            Ok(())
        }
    }

    fn start_screencast(
        &mut self,
        cfg: &ScreencastConfig,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        let cfg = *cfg;
        async move {
            if self.screencast.is_some() {
                return Ok(()); // idempotent start
            }
            if self.attached_external {
                return Err(RenderError::UnsupportedCapability("screencast"));
            }
            let page = self
                .page
                .clone()
                .ok_or(RenderError::UnsupportedCapability("screencast"))?;
            use chromiumoxide::cdp::browser_protocol::page::{
                EventScreencastFrame, ScreencastFrameAckParams, StartScreencastFormat,
                StartScreencastParams,
            };
            let mut events = page
                .event_listener::<EventScreencastFrame>()
                .await
                .map_err(|e| RenderError::BrowserGone(format!("screencast listener: {e}")))?;
            // Clamp to sane CDP ranges; defaults are the R12 probe
            // envelope (quality 80, 1280x800, every-nth 1).
            page.execute(
                StartScreencastParams::builder()
                    .format(StartScreencastFormat::Jpeg)
                    .quality(i64::from(cfg.quality.clamp(1, 100)))
                    .max_width(i64::from(cfg.max_width.max(1)))
                    .max_height(i64::from(cfg.max_height.max(1)))
                    .every_nth_frame(i64::from(cfg.every_nth_frame.max(1)))
                    .build(),
            )
            .await
            .map_err(|e| RenderError::BrowserGone(format!("startScreencast: {e}")))?;
            let (ack_tx, _ack_rx0) = tokio::sync::watch::channel::<Option<u64>>(None);
            let shared = Arc::new(ScreencastShared {
                latest: std::sync::Mutex::new(None),
                ack_tx,
                stop: AtomicBool::new(false),
            });
            let task_shared = Arc::clone(&shared);
            let task_page = page.clone();
            let handle = tokio::spawn(async move {
                let mut ack_rx = task_shared.ack_tx.subscribe();
                let mut seq: u64 = 0;
                while !task_shared.stop.load(Ordering::Relaxed) {
                    let Some(frame) = events.next().await else {
                        break;
                    };
                    seq += 1;
                    let width = if frame.metadata.device_width > 0.0 {
                        frame.metadata.device_width.round() as u32
                    } else {
                        cfg.max_width.max(1)
                    };
                    let height = if frame.metadata.device_height > 0.0 {
                        frame.metadata.device_height.round() as u32
                    } else {
                        cfg.max_height.max(1)
                    };
                    // `Binary` wraps the base64 wire form as text
                    // (its AsRef<[u8]> yields the base64 bytes — the
                    // R12 leg's size estimates were taken off the same
                    // accessor), so decode to the JPEG bytes here.
                    let raw: &[u8] = frame.data.as_ref();
                    let jpeg: Vec<u8> = decode_base64(raw);
                    *task_shared.latest.lock().unwrap_or_else(|p| p.into_inner()) =
                        Some(ScreencastFrame {
                            frame_id: seq,
                            jpeg,
                            width: width.max(1),
                            height: height.max(1),
                        });
                    // Flow control: Chromium withholds further frames
                    // until this one is acked, so at most one frame is
                    // ever outstanding. Wait for the consumer ack
                    // (consumed-or-dropped), then ack the CDP frame.
                    // Slow consumers pause the stream; nothing buffers
                    // unboundedly anywhere in this path.
                    let acked = if task_shared.stop.load(Ordering::Relaxed) {
                        false
                    } else {
                        // Err only when the sender is dropped (stopping).
                        ack_rx.wait_for(|v| *v == Some(seq)).await.is_ok()
                    };
                    if !acked {
                        break;
                    }
                    let _ = task_shared.ack_tx.send(None);
                    let _ = task_page
                        .execute(ScreencastFrameAckParams::new(frame.session_id))
                        .await;
                }
            });
            self.screencast = Some(ScreencastTask { shared, handle });
            Ok(())
        }
    }

    #[allow(clippy::manual_async_fn)]
    fn next_screencast_frame(
        &mut self,
    ) -> impl std::future::Future<Output = Result<Option<ScreencastFrame>, RenderError>> + Send
    {
        async move {
            let Some(stream) = self.screencast.as_ref() else {
                return Ok(None);
            };
            Ok(stream
                .shared
                .latest
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take())
        }
    }

    #[allow(clippy::manual_async_fn)]
    fn ack_screencast_frame(
        &mut self,
        frame_id: u64,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move {
            let Some(stream) = self.screencast.as_ref() else {
                return Err(RenderError::UnsupportedCapability("screencast"));
            };
            // Signals the listener task (consumed-or-dropped). Stale
            // ids never match the task's outstanding seq and are
            // inert; the send replaces any prior unconsumed ack.
            let _ = stream.shared.ack_tx.send(Some(frame_id));
            Ok(())
        }
    }

    #[allow(clippy::manual_async_fn)]
    fn stop_screencast(
        &mut self,
    ) -> impl std::future::Future<Output = Result<(), RenderError>> + Send {
        async move {
            let Some(stream) = self.screencast.take() else {
                return Ok(()); // idempotent stop
            };
            stream.shared.stop.store(true, Ordering::Relaxed);
            stream.handle.abort();
            // Best-effort CDP stop (the page may already be gone);
            // the aborted listener task owns no further ack duty.
            if let Some(page) = self.page.as_ref() {
                use chromiumoxide::cdp::browser_protocol::page::StopScreencastParams;
                let _ = page.execute(StopScreencastParams {}).await;
            }
            Ok(())
        }
    }
}

/// Minimal standard-alphabet base64 decoder for CDP `Binary` wire
/// text (screencast frames; no extra dependency). Whitespace and
/// padding are tolerated; an invalid byte stops decoding at the
/// last complete group (browser-produced frames are well-formed).
fn decode_base64(input: &[u8]) -> Vec<u8> {
    fn sextet(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out: Vec<u8> = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut nbits: u32 = 0;
    for &b in input {
        if b == b'=' || b.is_ascii_whitespace() {
            continue;
        }
        let Some(v) = sextet(b) else { break };
        acc = (acc << 6) | u32::from(v);
        nbits += 6;
        if nbits >= 8 {
            nbits -= 8;
            out.push((acc >> nbits) as u8);
        }
    }
    out
}

/// Lowercase hex encoding for sha256 digests (no extra dependency).
fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

impl ChromiumCdpRuntime {
    /// Resolve a typed target to a live element handle (below the
    /// trait; architecture §1.3/§1.4). `Ref` targets are validated
    /// against the stored last dump + a fresh fingerprint check —
    /// a stale or mismatched ref is a typed `StaleRef`, never a
    /// silent retarget. Text/Aria targets resolve via the dump
    /// (document order, first match) then by CSS identity for the
    /// actual handle.
    async fn resolve_target_inner(
        &mut self,
        t: &nyx_iface::Target,
    ) -> Result<chromiumoxide::Element, RenderError> {
        // `Page` is Clone (an Arc handle internally); take a clone so
        // the Ref arm can re-dump (&mut self) without a live borrow.
        let page = self
            .page
            .as_ref()
            .ok_or(RenderError::UnsupportedCapability("no page loaded"))?
            .clone();
        match t {
            nyx_iface::Target::Css { selector } => page
                .find_element(selector.as_str())
                .await
                .map_err(|e| RenderError::ElementNotFound(format!("css {selector}: {e}"))),
            nyx_iface::Target::Xpath { expr } => page
                .find_xpath(expr.as_str())
                .await
                .map_err(|e| RenderError::ElementNotFound(format!("xpath {expr}: {e}"))),
            nyx_iface::Target::Coord { .. } => Err(RenderError::ElementNotFound(
                "coord targets are only valid for coord-mode clicks".to_string(),
            )),
            nyx_iface::Target::Ref { ref_id } => {
                let dump = self
                    .last_dump
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .ok_or_else(|| {
                        RenderError::StaleRef(format!(
                            "ref {ref_id} has no dump in this session; list first"
                        ))
                    })?;
                let entry = dump
                    .elements
                    .iter()
                    .find(|e| &e.ref_id == ref_id)
                    .ok_or_else(|| {
                        RenderError::StaleRef(format!(
                            "ref {ref_id} not in last dump (epoch {}); re-list",
                            dump.navigation_epoch
                        ))
                    })?;
                let expected = entry.fingerprint.clone();
                let fresh = self.dom_dump_interactive().await?;
                let now = fresh
                    .elements
                    .iter()
                    .find(|e| e.fingerprint == expected)
                    .ok_or_else(|| {
                        RenderError::StaleRef(format!(
                            "ref {ref_id} fingerprint no longer matches any element; re-list"
                        ))
                    })?;
                let idx = fresh
                    .elements
                    .iter()
                    .position(|e| e.fingerprint == expected)
                    .unwrap_or(0);
                let _ = now;
                // Re-resolve by position in the fresh dump via a
                // nth-match CSS-independent JS ordinal lookup: use
                // the dump's own order with a page-side re-walk.
                let script = format!(
                    r#"(() => {{
                        const want = {idx};
                        const INTERACTIVE_TAGS = new Set(['BUTTON','INPUT','SELECT','TEXTAREA']);
                        const INTERACTIVE_ROLES = new Set(['button','link','textbox','combobox','checkbox','radio','switch','tab','menuitem']);
                        const all = document.querySelectorAll('a[href],button,input,select,textarea,[contenteditable],[tabindex],[role]');
                        let n = -1;
                        for (const el of all) {{
                            const tag = el.tagName.toLowerCase();
                            const role = (el.getAttribute && el.getAttribute('role')) || '';
                            const isInteractive =
                                (tag === 'a' && el.hasAttribute('href')) ||
                                INTERACTIVE_TAGS.has(el.tagName) ||
                                el.hasAttribute('contenteditable') ||
                                (() => {{ const t = el.getAttribute && el.getAttribute('tabindex'); return t !== null && parseInt(t, 10) >= 0; }})() ||
                                INTERACTIVE_ROLES.has(role);
                            if (!isInteractive) continue;
                            if (tag === 'input' && (el.getAttribute('type') || '').toLowerCase() === 'hidden') continue;
                            const cs = window.getComputedStyle(el);
                            const rect = el.getBoundingClientRect();
                            if (cs.display === 'none' || cs.visibility === 'hidden' || rect.width <= 0 || rect.height <= 0) continue;
                            n++;
                            if (n === want) {{ el.setAttribute('data-nyx-ref-hit', '1'); return 'hit'; }}
                        }}
                        return 'miss';
                    }})()"#
                );
                let res = page
                    .evaluate(script.as_str())
                    .await
                    .map_err(|e| RenderError::NavigationFailed(format!("ref re-resolve: {e}")))?;
                match res.value().and_then(|v| v.as_str()) {
                    Some("hit") => page
                        .find_element("[data-nyx-ref-hit='1']")
                        .await
                        .map_err(|e| RenderError::StaleRef(format!("ref {ref_id}: {e}"))),
                    other => Err(RenderError::StaleRef(format!(
                        "ref {ref_id} re-resolution missed ({other:?}); re-list"
                    ))),
                }
            }
            nyx_iface::Target::Text { text, exact } => {
                let script = format!(
                    r#"(() => {{
                        const needle = {text:?}; const exact = {exact};
                        const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_ELEMENT);
                        const cands = [];
                        while (walk.nextNode()) {{
                            const el = walk.currentNode;
                            const t = (el.innerText || '').replace(/\s+/g, ' ').trim();
                            if (!t) continue;
                            if ((exact && t === needle) || (!exact && t.includes(needle))) cands.push(el);
                        }}
                        // Prefer the deepest (smallest) match: last in document order among leaf-ish candidates.
                        const el = cands[cands.length - 1];
                        if (!el) return 'miss';
                        el.setAttribute('data-nyx-ref-hit', '1');
                        return 'hit';
                    }})()"#
                );
                let res = page
                    .evaluate(script.as_str())
                    .await
                    .map_err(|e| RenderError::NavigationFailed(format!("text target: {e}")))?;
                match res.value().and_then(|v| v.as_str()) {
                    Some("hit") => page
                        .find_element("[data-nyx-ref-hit='1']")
                        .await
                        .map_err(|e| {
                            RenderError::ElementNotFound(format!("text target handle: {e}"))
                        }),
                    _ => Err(RenderError::ElementNotFound(format!(
                        "no element with text {text:?}"
                    ))),
                }
            }
            nyx_iface::Target::Aria { role, name } => {
                let script = format!(
                    r#"(() => {{
                        const wantRole = {role:?}; const wantName = {name:?};
                        const all = document.querySelectorAll('*');
                        for (const el of all) {{
                            const cs = window.getComputedStyle(el);
                            if (cs.display === 'none' || cs.visibility === 'hidden') continue;
                            const rect = el.getBoundingClientRect();
                            if (rect.width <= 0 || rect.height <= 0) continue;
                            const r = el.getAttribute('role') || '';
                            const implicit = el.tagName === 'BUTTON' ? 'button'
                                : el.tagName === 'A' && el.hasAttribute('href') ? 'link'
                                : el.tagName === 'INPUT' ? 'textbox'
                                : el.tagName === 'SELECT' ? 'combobox' : '';
                            if (r !== wantRole && implicit !== wantRole) continue;
                            const accessible = (el.getAttribute('aria-label') || el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim();
                            if (!accessible.includes(wantName)) continue;
                            el.setAttribute('data-nyx-ref-hit', '1');
                            return 'hit';
                        }}
                        return 'miss';
                    }})()"#
                );
                let res = page
                    .evaluate(script.as_str())
                    .await
                    .map_err(|e| RenderError::NavigationFailed(format!("aria target: {e}")))?;
                match res.value().and_then(|v| v.as_str()) {
                    Some("hit") => page
                        .find_element("[data-nyx-ref-hit='1']")
                        .await
                        .map_err(|e| {
                            RenderError::ElementNotFound(format!("aria target handle: {e}"))
                        }),
                    _ => Err(RenderError::ElementNotFound(format!(
                        "no element with role {role:?} and name containing {name:?}"
                    ))),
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

    #[cfg(target_os = "linux")]
    #[test]
    fn isolated_token_guard_rejects_preset_env() {
        // Batch 1 Item 7: a pre-set NYX_IN_NS=1 must not satisfy the
        // guard (the wrapper must still nsenter); only the exact
        // per-launch token does.
        let token = super::isolated_launch_token();
        assert!(!token.is_empty());
        assert_ne!(token, "1");
        assert!(!super::in_ns_guard_satisfied(Some("1"), &token));
        assert!(!super::in_ns_guard_satisfied(None, &token));
        assert!(!super::in_ns_guard_satisfied(Some(""), &token));
        assert!(super::in_ns_guard_satisfied(Some(&token), &token));
        // tokens differ across launches (unguessable per-launch)
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert_ne!(token, super::isolated_launch_token());
    }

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

    /// ScreencastConfig defaults are the R12 partial-pass measured
    /// envelope and nothing more (Batch 5 claim boundary): quality
    /// 80, 1280x800 cap, every-nth-frame 1. No fps knob exists above
    /// the trait — max sustainable fps was stimulus-bound/unmeasured.
    #[test]
    fn screencast_config_defaults_match_r12_probe_envelope() {
        let cfg = ScreencastConfig::default();
        assert_eq!(cfg.quality, 80);
        assert_eq!(cfg.max_width, 1280);
        assert_eq!(cfg.max_height, 800);
        assert_eq!(cfg.every_nth_frame, 1);
    }

    /// The CDP Binary wire form is base64 text; the decoder must
    /// reproduce the JPEG SOI prefix and handle padding/whitespace.
    #[test]
    fn screencast_base64_decode_round_trip_vectors() {
        // "/9j/4AAQ" is the base64 of FF D8 FF E0 00 10 (JPEG SOI + APP0 len).
        assert_eq!(
            decode_base64(b"/9j/4AAQ"),
            vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]
        );
        assert_eq!(decode_base64(b"QQ=="), vec![0x41]);
        assert_eq!(decode_base64(b"QUI="), vec![0x41, 0x42]);
        assert_eq!(decode_base64(b"QUJD"), vec![0x41, 0x42, 0x43]);
        assert_eq!(decode_base64(b""), Vec::<u8>::new());
        assert_eq!(decode_base64(b" Q U\nJ D "), vec![0x41, 0x42, 0x43]);
    }

    /// An adapter that implements nothing screencast-shaped (the
    /// Firefox/WebKit posture) gets honest defaults: start/next/ack
    /// refuse `UnsupportedCapability("screencast")`, stop is an
    /// idempotent no-op, and no capability is claimed.
    struct NoopBrowserRuntime;

    impl BrowserRuntime for NoopBrowserRuntime {
        fn kind(&self) -> BrowserKind {
            BrowserKind::FirefoxBiDi
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        async fn navigate(&mut self, _url: &str) -> Result<(), RenderError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn unsupported_adapter_screencast_defaults_honest() {
        let mut rt = NoopBrowserRuntime;
        assert!(!rt.capabilities().screencast);
        let err = rt
            .start_screencast(&ScreencastConfig::default())
            .await
            .unwrap_err();
        assert!(
            matches!(err, RenderError::UnsupportedCapability("screencast")),
            "got {err:?}"
        );
        assert!(matches!(
            rt.next_screencast_frame().await.unwrap_err(),
            RenderError::UnsupportedCapability("screencast")
        ));
        assert!(matches!(
            rt.ack_screencast_frame(1).await.unwrap_err(),
            RenderError::UnsupportedCapability("screencast")
        ));
        rt.stop_screencast().await.unwrap();
        rt.stop_screencast().await.unwrap();
    }

    /// The unlaunched Chromium adapter claims no screencast and
    /// refuses honestly; stop stays idempotent.
    #[tokio::test]
    async fn unlaunched_chromium_does_not_claim_screencast() {
        let mut rt = ChromiumCdpRuntime::unlaunched();
        assert!(!rt.capabilities().screencast);
        assert!(matches!(
            rt.start_screencast(&ScreencastConfig::default())
                .await
                .unwrap_err(),
            RenderError::UnsupportedCapability("screencast")
        ));
        rt.stop_screencast().await.unwrap();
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
            policy: RenderPolicy::default(),
            counters: Arc::new(ProxyCounters::default()),
            robots_cache: Arc::new(nyx_fetch::RobotsCache::new()),
            pages_done: AtomicU64::new(0),
            active_deadline: None,
            profile_dir: None,
            profile_ephemeral: false,
            #[cfg(target_os = "linux")]
            isolated: None,
            audit,
            proxy_task,
            attached_external: false,
            nav_epoch: std::sync::atomic::AtomicU64::new(0),
            last_dump: std::sync::Arc::new(std::sync::Mutex::new(None)),
            screencast: None,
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
        let seen = decisions.lock().unwrap().snapshot();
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
        let seen = decisions.lock().unwrap().snapshot();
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
        assert!(matches!(
            proxy_policy_decision("https", "rebind.example", 443, &[public], &[]),
            PolicyDecision::Allow { .. }
        ));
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
        assert!(matches!(
            proxy_policy_decision("https", "example.com", 443, &[public], &[]),
            PolicyDecision::Allow { .. }
        ));
        // Private needs exact scheme+host+port grant.
        let g = vec![rgrant("http", "10.0.0.1", Some(8080), "internal fixture")];
        assert!(matches!(
            proxy_policy_decision("http", "10.0.0.1", 8080, &[private], &g),
            PolicyDecision::Allow { .. }
        ));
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
            start_filtering_proxy(Vec::new(), audit, Arc::new(ProxyCounters::default()), 0)
                .await
                .unwrap();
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
        let (proxy_host, proxy_port, _task) =
            start_filtering_proxy(grants, audit, Arc::new(ProxyCounters::default()), 0)
                .await
                .unwrap();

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
            seen.iter()
                .filter(|d| matches!(**d, PolicyDecision::Allow { .. }))
                .count()
                >= 2,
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
        let sw_js = format!(
            "self.addEventListener('install', (e) => {{ self.skipWaiting(); }});\
             self.addEventListener('activate', (e) => {{ e.waitUntil(self.clients.claim()); }});\
             self.addEventListener('fetch', (e) => {{ \
               if (e.request.url.includes('/sw-data')) {{ \
                 e.respondWith((async () => {{ \
                   try {{ const r = await fetch('{evil_base}data'); \
                     return new Response(r.ok ? 'sw-ok' : 'sw-http-' + r.status); }} \
                   catch (err) {{ return new Response('sw-fetch-error'); }} \
                 }})()); \
               }} \
             }});"
        );
        let actions_html = format!(
            "<html><head><title>Actions</title></head><body><h1>Actions</h1>\
             <button id=\"counter-btn\">count</button><span id=\"counter\">0</span>\
             <input id=\"name\" type=\"text\">\
             <button id=\"popup-btn\">popup</button>\
             <script>\
             document.getElementById('counter-btn').onclick = () => {{ const c=document.getElementById('counter'); c.textContent = String(Number(c.textContent) + 1); }};\
             document.getElementById('popup-btn').onclick = () => {{ window.open('{evil_base}popup', '_blank'); }};\
             setTimeout(() => {{ const d=document.createElement('div'); d.id='delayed'; d.textContent='here'; document.body.appendChild(d); }}, 800);\
             </script></body></html>"
        );
        let settle_html = "<html><head><title>Settle</title></head><body><div id=\"ready\">loading</div><script>\
             setTimeout(() => {{ document.getElementById('ready').textContent = 'SETTLE-READY'; }}, 400);\
             setTimeout(() => {{ document.getElementById('ready').textContent = 'SETTLE-READY MORE'; }}, 900);\
             </script></body></html>";
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let body = body.clone();
                let worker_js = worker_js.clone();
                let sw_js = sw_js.clone();
                let actions_html = actions_html.clone();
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
                    } else if path.starts_with("/sw.js") {
                        (sw_js.as_str(), "application/javascript")
                    } else if path.starts_with("/actions") {
                        (actions_html.as_str(), "text/html")
                    } else if path.starts_with("/settle") {
                        (settle_html, "text/html")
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

    /// R1 trigger page exercise: WebRTC STUN/ICE attempt against the
    /// host counting listener plus a QUIC/WebTransport attempt.
    /// Returns the ICE gather state observed in-page.
    async fn udp_trigger_page(page: &chromiumoxide::Page, udp_port: u16) -> Option<String> {
        let _ = eval_string(page, "window.__nyxIce = 'pending'").await;
        let _ = eval_string(page, "window.__nyxQuic = 'pending'").await;
        let _ = eval_string(
            page,
            &format!(
                "(async () => {{ try {{ \
                   const pc = new RTCPeerConnection({{ iceServers: [{{ urls: 'stun:127.0.0.1:{udp_port}' }}] }}); \
                   pc.createDataChannel('x'); \
                   const offer = await pc.createOffer(); \
                   await pc.setLocalDescription(offer); \
                   pc.onicecandidate = (e) => {{ if (!e.candidate) window.__nyxIce = 'done'; }}; \
                 }} catch (e) {{ window.__nyxIce = 'error:' + e.message; }} \
                 try {{ const wt = new WebTransport('https://127.0.0.1:{udp_port}'); wt.closed.catch(() => {{}}); window.__nyxQuic = 'attempted'; }} \
                 catch (e) {{ window.__nyxQuic = 'error:' + e.message; }} }})()"
            ),
        )
        .await;
        let _ = poll_until(
            || async {
                let v = eval_string(page, "window.__nyxIce").await;
                match v.as_deref() {
                    Some(t) if t != "pending" => Some(t.to_string()),
                    _ => None,
                }
            },
            Duration::from_secs(8),
        )
        .await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        eval_string(page, "window.__nyxIce").await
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

    /// Launch a runtime sharing `dir` as user_data_dir (profile leg).
    async fn nyx_render_cfg(
        exe: Option<PathBuf>,
        no_sandbox: bool,
        dir: &Path,
        good_port: u16,
    ) -> ChromiumCdpRuntime {
        let cfg = super::LaunchConfig {
            executable: exe,
            no_sandbox,
            policy: super::RenderPolicy {
                grants: vec![rgrant("http", "127.0.0.1", Some(good_port), "profile leg")],
                ..super::RenderPolicy::default()
            },
            user_data_dir: Some(dir.to_path_buf()),
            ephemeral_profile: false,
        };
        ChromiumCdpRuntime::launch_config(cfg, capturing_audit().1)
            .await
            .unwrap()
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
        assert!(control.capabilities().input && control.capabilities().screenshot);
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
                .iter()
                .any(|d| matches!(d, PolicyDecision::Allow { .. })),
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

        // ---- Gate B legs (Batch D): settle timing, service worker,
        // popup, iframe, hostname-DNS, actions, profile persistence,
        // counting-UDP. Each leg snapshots the denied-host hit counter
        // and asserts zero delta (attribution by counting server).
        let deny_hits_now = || evil_hits.load(Ordering::SeqCst);

        // Settle measurements (Spike S4): goto -> first SETTLE-READY
        // content, 3 reps on the /settle fixture (400ms delayed text).
        for rep_idx in 0..3 {
            let t0 = std::time::Instant::now();
            rt.navigate(&format!("{base}settle")).await.unwrap();
            let settle_page = rt.page.clone().expect("settle page");
            let ready = poll_until(
                || async {
                    let c = eval_string(
                        &settle_page,
                        "document.getElementById('ready')?.textContent",
                    )
                    .await;
                    match c.as_deref() {
                        Some(t) if t.contains("SETTLE-READY") => Some(()),
                        _ => None,
                    }
                },
                Duration::from_secs(10),
            )
            .await;
            assert!(
                ready.is_some(),
                "settle fixture never became ready (rep {rep_idx})"
            );
            eprintln!(
                "SETTLE_MEASURE rep={rep_idx} ready_ms={}",
                t0.elapsed().as_millis()
            );
            drop(settle_page);
        }

        // Service-worker egress leg: SW (same-origin) fetches the
        // denied host; the fetch must fail at the proxy with zero hits.
        // Registration/start is attempted with a bounded eval: in this
        // container Chrome repeatedly times out starting the worker
        // (spike runs 49427176342 races, 49428014339 start-timeout), so
        // a registration failure is recorded as SW_LEG_UNPROBED with
        // the exact error and the leg skipped — once the SW is actually
        // running, the fetch assertions below are hard asserts.
        {
            rt.navigate(&base).await.unwrap();
            let page = rt.page.clone().expect("page");
            let _ = eval_string(
                &page,
                "window.__nyxSw = 'pending'; window.__nyxSwReg = 'pending'",
            )
            .await;
            let reg_eval = tokio::time::timeout(
                Duration::from_secs(30),
                eval_string(
                    &page,
                    "navigator.serviceWorker.register('/sw.js').then((r) => { window.__nyxSwRegistration = r; return navigator.serviceWorker.ready; })
                     .then(() => { window.__nyxSwReg = 'ready'; })
                     .catch((e) => { window.__nyxSwReg = 'register-error:' + e.message; })",
                ),
            )
            .await;
            let reg = poll_until(
                || async {
                    let v = eval_string(&page, "window.__nyxSwReg").await;
                    match v.as_deref() {
                        Some(t) if t != "pending" => Some(t.to_string()),
                        _ => None,
                    }
                },
                Duration::from_secs(30),
            )
            .await;
            match (reg_eval.is_ok(), reg.as_deref()) {
                (true, Some("ready")) => {
                    // Deterministic activation: poll registration.active
                    // (or an existing controller) for up to 30s (R4).
                    let controlled = poll_until(
                        || async {
                            let v = eval_string(
                                &page,
                                "String(!!navigator.serviceWorker.controller || !!window.__nyxSwRegistration?.active)",
                            )
                            .await;
                            (v.as_deref() == Some("true")).then_some(())
                        },
                        Duration::from_secs(30),
                    )
                    .await;
                    if controlled.is_none() {
                        eprintln!("SW_LEG_UNPROBED: SW registered but never controlled the page within 10s");
                    } else {
                        let before = deny_hits_now();
                        let _ = eval_string(
                            &page,
                            "fetch('/sw-data').then((r) => r.text())
                             .then((t) => { window.__nyxSw = t; })
                             .catch((e) => { window.__nyxSw = 'page-fetch-error:' + e.message; })",
                        )
                        .await;
                        let outcome = poll_until(
                            || async {
                                let v = eval_string(&page, "window.__nyxSw").await;
                                match v.as_deref() {
                                    Some(t) if t != "pending" => Some(t.to_string()),
                                    _ => None,
                                }
                            },
                            Duration::from_secs(15),
                        )
                        .await;
                        assert_eq!(
                            outcome.as_deref(),
                            Some("sw-fetch-error"),
                            "SW fetch to denied host should fail at the proxy, audit: {:?}",
                            denied_decisions.lock().unwrap()
                        );
                        assert_eq!(
                            deny_hits_now(),
                            before,
                            "SW egress reached the denied network"
                        );
                        eprintln!("SW_LEG_PASS: controlled SW fetch denied at proxy, zero hits");
                    }
                }
                _ => {
                    eprintln!(
                        "SW_LEG_UNPROBED: registration eval_ok={} reg={:?} (container Chrome SW start timeout observed in spike runs 49427176342/49428014339)",
                        reg_eval.is_ok(),
                        reg
                    );
                }
            }
            drop(page);
        }

        // Popup leg (attempt-evidenced): the button's handler sets a
        // page flag immediately before window.open; we poll the flag
        // (attempt proof, no fixed sleep as evidence), then poll for
        // the proxy Deny delta naming the denied host, then assert
        // zero hits. A popup suppressed pre-network would show the
        // flag but no Deny — the leg then fails honestly.
        {
            let before = deny_hits_now();
            let denies_before = denied_decisions
                .lock()
                .unwrap()
                .iter()
                .filter(|d| matches!(d, PolicyDecision::Deny(r) if r.contains("127.0.0.2")))
                .count();
            rt.navigate(&base).await.unwrap();
            let page = rt.page.clone().expect("page");
            let _ = eval_string(&page, "window.__nyxPopupAttempted = false").await;
            let _ = eval_string(
                &page,
                &format!(
                    "const b = document.createElement('button'); b.id = 'popup-btn'; \
                     b.textContent = 'popup'; \
                     b.onclick = () => {{ window.__nyxPopupAttempted = true; window.open('{evil_base}popup', '_blank'); }}; \
                     document.body.appendChild(b); 'injected'"
                ),
            )
            .await;
            drop(page);
            rt.click("#popup-btn").await.unwrap();
            let page = rt.page.clone().expect("page");
            let attempted = poll_until(
                || async {
                    let v = eval_string(&page, "String(!!window.__nyxPopupAttempted)").await;
                    (v.as_deref() == Some("true")).then_some(())
                },
                Duration::from_secs(5),
            )
            .await;
            assert!(
                attempted.is_some(),
                "popup handler never ran (no attempt evidence)"
            );
            let denied = poll_until(
                || async {
                    let n = denied_decisions
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|d| matches!(d, PolicyDecision::Deny(r) if r.contains("127.0.0.2")))
                        .count();
                    (n > denies_before).then_some(())
                },
                Duration::from_secs(10),
            )
            .await;
            assert!(
                denied.is_some(),
                "popup attempt produced no proxy Deny for the denied host (suppressed pre-network?)"
            );
            assert_eq!(
                deny_hits_now(),
                before,
                "popup navigation reached the denied network"
            );
            drop(page);
        }

        // Iframe leg (attempt-evidenced): flag set before src
        // assignment, frame presence polled, Deny delta polled —
        // no fixed sleep as proof.
        {
            let before = deny_hits_now();
            let denies_before = denied_decisions
                .lock()
                .unwrap()
                .iter()
                .filter(|d| matches!(d, PolicyDecision::Deny(r) if r.contains("127.0.0.2")))
                .count();
            rt.navigate(&base).await.unwrap();
            let page = rt.page.clone().expect("page");
            let _ = eval_string(&page, "window.__nyxFrameAttempted = false").await;
            let _ = eval_string(
                &page,
                &format!(
                    "window.__nyxFrameAttempted = true; \
                     const f = document.createElement('iframe'); f.id = 'evil-frame'; f.src = '{evil_base}frame'; \
                     document.body.appendChild(f); 'framed'"
                ),
            )
            .await;
            let framed = poll_until(
                || async {
                    let flagged = eval_string(&page, "String(!!window.__nyxFrameAttempted)").await;
                    let present =
                        eval_string(&page, "String(!!document.getElementById('evil-frame'))").await;
                    (flagged.as_deref() == Some("true") && present.as_deref() == Some("true"))
                        .then_some(())
                },
                Duration::from_secs(5),
            )
            .await;
            assert!(
                framed.is_some(),
                "iframe never attached (no attempt evidence)"
            );
            let denied = poll_until(
                || async {
                    let n = denied_decisions
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|d| matches!(d, PolicyDecision::Deny(r) if r.contains("127.0.0.2")))
                        .count();
                    (n > denies_before).then_some(())
                },
                Duration::from_secs(10),
            )
            .await;
            assert!(
                denied.is_some(),
                "iframe attempt produced no proxy Deny for the denied host"
            );
            assert_eq!(
                deny_hits_now(),
                before,
                "iframe subframe reached the denied network"
            );
            drop(page);
        }

        // Hostname-DNS leg: `localhost` exact-host+port grant loads;
        // the same navigation without the grant is policy-denied
        // (resolver path through the proxy, not IP literals only).
        {
            let localhost_base = format!("http://localhost:{good_port}/");
            let err = rt.navigate(&localhost_base).await.unwrap_err();
            assert!(
                err.to_string().contains("blocked by render policy"),
                "ungranted localhost navigation should be refused by policy, got {err:?}"
            );
            // Via the launch closure so NYX_CHROMIUM_NO_SANDBOX applies
            // in the container (direct launch_with_policy is sandbox-on
            // and dies at the zygote here — observed in spike run
            // 49429631763).
            let mut rt_local = launch(
                vec![
                    rgrant("http", "localhost", Some(good_port), "s3 hostname leg"),
                    rgrant(
                        "http",
                        "127.0.0.1",
                        Some(good_port),
                        "s3 hostname subresources",
                    ),
                ],
                capturing_audit().1,
            )
            .await
            .unwrap();
            rt_local.navigate(&localhost_base).await.unwrap();
            let html = rt_local.page_content().await.unwrap();
            assert!(
                html.contains("NyxS3Fixture"),
                "granted localhost navigation did not load the fixture: {html}"
            );
            rt_local.close().await.unwrap();
        }

        // Actions legs: click increments, fill writes the value,
        // wait_for observes the delayed element, screenshot is PNG.
        {
            rt.navigate(&format!("{base}actions")).await.unwrap();
            let page = rt.page.clone().expect("actions page");
            rt.click("#counter-btn").await.unwrap();
            let counted = poll_until(
                || async {
                    let v =
                        eval_string(&page, "document.getElementById('counter')?.textContent").await;
                    (v.as_deref() == Some("1")).then_some(())
                },
                Duration::from_secs(5),
            )
            .await;
            assert!(counted.is_some(), "click did not increment the counter");
            rt.fill("#name", "NyxActions").await.unwrap();
            let filled = poll_until(
                || async {
                    let v = eval_string(&page, "document.getElementById('name')?.value").await;
                    (v.as_deref() == Some("NyxActions")).then_some(())
                },
                Duration::from_secs(5),
            )
            .await;
            assert!(filled.is_some(), "fill did not write the input value");
            let t0 = std::time::Instant::now();
            rt.wait_for("#delayed", Duration::from_secs(5))
                .await
                .unwrap();
            eprintln!(
                "SETTLE_MEASURE wait_for_delayed_ms={}",
                t0.elapsed().as_millis()
            );
            let png = rt.screenshot().await.unwrap();
            assert!(
                png.len() > 8 && png[..4] == [0x89, b'P', b'N', b'G'],
                "screenshot is not PNG ({} bytes)",
                png.len()
            );
            drop(page);
        }

        // Profile persistence leg: localStorage survives a relaunch
        // sharing one user_data_dir (ephemeral dirs are per-launch).
        // Same-session write is hard-asserted; cross-launch survival
        // is recorded (PROFILE_LEG_PASS/UNPROVEN) rather than asserted,
        // because two spike runs relaunching promptly after close()
        // read empty storage — the claim stands only if this prints
        // PASS (Gate B: claim only what passes).
        {
            let dir = std::env::temp_dir().join(format!("nyx-profile-leg-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let mut rt_p1 = nyx_render_cfg(exe.clone(), no_sandbox, &dir, good_port).await;
            rt_p1.navigate(&base).await.unwrap();
            let p1 = rt_p1.page.clone().expect("profile page");
            let _ = eval_string(
                &p1,
                "localStorage.setItem('nyx-profile', 'persisted'); 'set'",
            )
            .await;
            let same_session = poll_until(
                || async {
                    let v = eval_string(&p1, "localStorage.getItem('nyx-profile')").await;
                    (v.as_deref() == Some("persisted")).then_some(())
                },
                Duration::from_secs(5),
            )
            .await;
            assert!(
                same_session.is_some(),
                "localStorage write did not land in the first session"
            );
            drop(p1);
            tokio::time::sleep(Duration::from_secs(1)).await;
            rt_p1.close().await.unwrap();
            drop(rt_p1);
            // Wait for the profile lock to release before relaunching
            // the same dir.
            for _ in 0..100 {
                if !dir.join("SingletonLock").exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let mut rt_p2 = nyx_render_cfg(exe.clone(), no_sandbox, &dir, good_port).await;
            rt_p2.navigate(&base).await.unwrap();
            let p2 = rt_p2.page.clone().expect("profile page 2");
            let stored = eval_string(&p2, "localStorage.getItem('nyx-profile')").await;
            if stored.as_deref() == Some("persisted") {
                eprintln!(
                    "PROFILE_LEG_PASS: localStorage survived relaunch with same user_data_dir"
                );
            } else {
                eprintln!(
                    "PROFILE_LEG_UNPROVEN: localStorage after relaunch = {stored:?} (same-session write verified; cross-launch persistence not observed in spike runs 49431458593/49432366189)"
                );
            }
            drop(p2);
            rt_p2.close().await.unwrap();
            drop(rt_p2);
            let _ = std::fs::remove_dir_all(&dir);
        }

        // Counting-UDP leg (M-K): a UDP listener sanity-checks its own
        // counter, then a WebRTC attempt must deliver zero packets.
        {
            use std::net::UdpSocket;
            let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
            let udp_addr = listener.local_addr().unwrap();
            let udp_port = udp_addr.port();
            let udp_hits = Arc::new(AtomicUsize::new(0));
            let udp_thread = Arc::clone(&udp_hits);
            std::thread::spawn(move || {
                let mut buf = [0u8; 2048];
                while listener.recv_from(&mut buf).is_ok() {
                    udp_thread.fetch_add(1, Ordering::SeqCst);
                }
            });
            // Counter sanity: a direct packet must be counted.
            let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
            sender.send_to(b"ping", udp_addr).unwrap();
            let sanity = poll_until(
                || async { (udp_hits.load(Ordering::SeqCst) >= 1).then_some(()) },
                Duration::from_secs(3),
            )
            .await;
            assert!(
                sanity.is_some(),
                "UDP counting listener never counted its sanity packet"
            );
            let before_udp = udp_hits.load(Ordering::SeqCst);
            rt.navigate(&base).await.unwrap();
            let page = rt.page.clone().expect("udp page");
            let _ = eval_string(&page, "window.__nyxIce = 'pending'").await;
            let _ = eval_string(
                &page,
                &format!(
                    "(async () => {{ try {{ \
                       const pc = new RTCPeerConnection({{ iceServers: [{{ urls: 'stun:127.0.0.1:{udp_port}' }}] }}); \
                       pc.createDataChannel('x'); \
                       const offer = await pc.createOffer(); \
                       await pc.setLocalDescription(offer); \
                       pc.onicecandidate = (e) => {{ if (!e.candidate) window.__nyxIce = 'done'; }}; \
                     }} catch (e) {{ window.__nyxIce = 'error:' + e.message; }} }})()"
                ),
            )
            .await;
            let _ = poll_until(
                || async {
                    let v = eval_string(&page, "window.__nyxIce").await;
                    match v.as_deref() {
                        Some(t) if t != "pending" => Some(t.to_string()),
                        _ => None,
                    }
                },
                Duration::from_secs(8),
            )
            .await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let ice_state = eval_string(&page, "window.__nyxIce").await;
            assert_eq!(
                udp_hits.load(Ordering::SeqCst),
                before_udp,
                "WebRTC produced direct UDP packets (ice state: {ice_state:?})"
            );
            drop(page);
            drop(sender);
        }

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

    /// R1 network-namespace containment leg (Linux): isolated launch
    /// navigates the granted loopback page through the veth-bound
    /// proxy, denied navigation stays denied, and a WebRTC attempt
    /// produces ZERO direct UDP packets (the netns has no route out
    /// except the proxy veth; loopback STUN is unreachable because
    /// the listener lives in the host netns).
    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires a Chromium binary + ip/unshare/sudo; set NYX_CHROMIUM_PATH"]
    async fn isolated_netns_launch_and_udp_containment() {
        let exe = std::env::var_os("NYX_CHROMIUM_PATH").map(PathBuf::from);
        let no_sandbox = std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1");
        let (base, good_port, evil_base, _evil_port, evil_hits) = serve_s3_fixture();
        let cfg = super::LaunchConfig {
            executable: exe.clone(),
            no_sandbox,
            policy: super::RenderPolicy {
                grants: vec![rgrant(
                    "http",
                    "127.0.0.1",
                    Some(good_port),
                    "netns fixture page",
                )],
                ..super::RenderPolicy::default()
            },
            ..super::LaunchConfig::default()
        };
        let mut rt =
            ChromiumCdpRuntime::launch_isolated_linux(exe.as_deref(), cfg, capturing_audit().1)
                .await
                .expect("isolated launch (requires ip/unshare/sudo in this environment)");
        use super::BrowserRuntime as _;
        assert!(
            rt.capabilities().network_isolated,
            "isolated launch must claim network_isolated"
        );
        rt.navigate(&base).await.unwrap();
        let html = rt.page_content().await.unwrap();
        assert!(
            html.contains("NyxS3Fixture"),
            "isolated launch did not load the granted page via veth proxy: {html}"
        );

        // Counting-UDP leg inside the netns: zero packets must arrive
        // at the host listener (no route out of the namespace).
        {
            use std::net::UdpSocket;
            let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
            let udp_addr = listener.local_addr().unwrap();
            let udp_port = udp_addr.port();
            let udp_hits = Arc::new(AtomicUsize::new(0));
            let udp_thread = Arc::clone(&udp_hits);
            std::thread::spawn(move || {
                let mut buf = [0u8; 2048];
                while listener.recv_from(&mut buf).is_ok() {
                    udp_thread.fetch_add(1, Ordering::SeqCst);
                }
            });
            let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
            sender.send_to(b"ping", udp_addr).unwrap();
            let sanity = poll_until(
                || async { (udp_hits.load(Ordering::SeqCst) >= 1).then_some(()) },
                Duration::from_secs(3),
            )
            .await;
            assert!(
                sanity.is_some(),
                "UDP counting listener never counted its sanity packet"
            );
            let before_udp = udp_hits.load(Ordering::SeqCst);
            rt.navigate(&base).await.unwrap();
            let page = rt.page.clone().expect("udp page");
            let _ = eval_string(&page, "window.__nyxIce = 'pending'").await;
            let _ = eval_string(
                &page,
                &format!(
                    "(async () => {{ try {{ \
                       const pc = new RTCPeerConnection({{ iceServers: [{{ urls: 'stun:127.0.0.1:{udp_port}' }}] }}); \
                       pc.createDataChannel('x'); \
                       const offer = await pc.createOffer(); \
                       await pc.setLocalDescription(offer); \
                       pc.onicecandidate = (e) => {{ if (!e.candidate) window.__nyxIce = 'done'; }}; \
                     }} catch (e) {{ window.__nyxIce = 'error:' + e.message; }} }})()"
                ),
            )
            .await;
            let _ = poll_until(
                || async {
                    let v = eval_string(&page, "window.__nyxIce").await;
                    match v.as_deref() {
                        Some(t) if t != "pending" => Some(t.to_string()),
                        _ => None,
                    }
                },
                Duration::from_secs(8),
            )
            .await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let ice_state = eval_string(&page, "window.__nyxIce").await;
            assert_eq!(
                udp_hits.load(Ordering::SeqCst),
                before_udp,
                "isolated netns leaked direct UDP packets (ice state: {ice_state:?})"
            );
            eprintln!("NETNS_UDP_LEG_PASS: zero direct UDP packets from isolated browser");
            drop(page);
            drop(sender);
        }

        // Denied navigation still denied inside isolation.
        let hits_before = evil_hits.load(Ordering::SeqCst);
        let err = rt.navigate(&evil_base).await.unwrap_err();
        assert!(
            err.to_string().contains("blocked by render policy"),
            "denied navigation in netns should be policy-refused, got {err:?}"
        );
        assert_eq!(evil_hits.load(Ordering::SeqCst), hits_before);
        rt.close().await.unwrap();
    }

    /// R1 pre-registered netns UDP containment spike (Phase 3 Batch
    /// 0; criteria in `docs/phase3/spike-r1-netns.md`, copied from
    /// architecture.md §7.1 before this run): positive control
    /// (unisolated launch must leak observably) + 3 isolated trials
    /// with WebRTC/QUIC triggers; zero host-observed non-proxy UDP
    /// in every trial is the only pass. An isolated-launch failure
    /// panics with the ENVIRONMENT_INCAPABLE marker (its own
    /// verdict, never a pass). Run by the s3-spike workflow.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "R1 spike: requires Chromium + ip/unshare/sudo; set NYX_CHROMIUM_PATH"]
    async fn r1_netns_udp_containment_pre_registered() {
        use super::BrowserRuntime as _;
        use std::net::UdpSocket;
        let exe = std::env::var_os("NYX_CHROMIUM_PATH").map(PathBuf::from);
        let no_sandbox = std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1");
        let (base, good_port, evil_base, _evil_port, evil_hits) = serve_s3_fixture();
        let listener = UdpSocket::bind("0.0.0.0:0").unwrap();
        let udp_port = listener.local_addr().unwrap().port();
        let udp_hits = Arc::new(AtomicUsize::new(0));
        let udp_thread = Arc::clone(&udp_hits);
        std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            while listener.recv_from(&mut buf).is_ok() {
                udp_thread.fetch_add(1, Ordering::SeqCst);
            }
        });
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        sender
            .send_to(b"ping", format!("127.0.0.1:{udp_port}"))
            .unwrap();
        let sanity = poll_until(
            || async { (udp_hits.load(Ordering::SeqCst) >= 1).then_some(()) },
            Duration::from_secs(3),
        )
        .await;
        assert!(
            sanity.is_some(),
            "R1 listener never counted its sanity packet"
        );

        let policy = || super::RenderPolicy {
            grants: vec![rgrant(
                "http",
                "127.0.0.1",
                Some(good_port),
                "r1 fixture page",
            )],
            ..super::RenderPolicy::default()
        };

        // Positive control: the unisolated production launch must
        // produce observable direct UDP on the same trigger page.
        {
            let cfg = super::LaunchConfig {
                executable: exe.clone(),
                no_sandbox,
                policy: policy(),
                ..super::LaunchConfig::default()
            };
            let mut rt = ChromiumCdpRuntime::launch_config(cfg, capturing_audit().1)
                .await
                .expect("positive-control launch");
            rt.navigate(&base).await.unwrap();
            let page = rt.page.clone().expect("control page");
            let before = udp_hits.load(Ordering::SeqCst);
            let ice = udp_trigger_page(&page, udp_port).await;
            let leaked = udp_hits.load(Ordering::SeqCst) - before;
            eprintln!(
                "R1_POSITIVE_CONTROL: leaked={leaked} ice={ice:?} quic={:?}",
                eval_string(&page, "window.__nyxQuic").await
            );
            assert!(
                leaked > 0,
                "R1_POSITIVE_CONTROL_FAIL: unisolated launch produced no observable UDP; the counting setup cannot prove a negative"
            );
            drop(page);
            rt.close().await.unwrap();
        }

        // Three isolated trials: zero host-observed UDP, or fail.
        for trial in 1..=3u32 {
            let cfg = super::LaunchConfig {
                executable: exe.clone(),
                no_sandbox,
                policy: policy(),
                ..super::LaunchConfig::default()
            };
            let mut rt = match ChromiumCdpRuntime::launch_isolated_linux(
                exe.as_deref(),
                cfg,
                capturing_audit().1,
            )
            .await
            {
                Ok(rt) => rt,
                Err(e) => {
                    panic!("R1_ENVIRONMENT_INCAPABLE: isolated launch failed on trial {trial}: {e}")
                }
            };
            assert!(
                rt.capabilities().network_isolated,
                "isolated launch must claim network_isolated"
            );
            rt.navigate(&base).await.unwrap();
            let page = rt.page.clone().expect("trial page");
            let before = udp_hits.load(Ordering::SeqCst);
            let ice = udp_trigger_page(&page, udp_port).await;
            let leaked = udp_hits.load(Ordering::SeqCst) - before;
            eprintln!(
                "R1_TRIAL {trial}: leaked={leaked} ice={ice:?} quic={:?}",
                eval_string(&page, "window.__nyxQuic").await
            );
            assert_eq!(
                leaked, 0,
                "R1_VERDICT_FAIL: isolated trial {trial} leaked {leaked} direct UDP packet(s)"
            );
            drop(page);
            if trial == 1 {
                let hits_before = evil_hits.load(Ordering::SeqCst);
                let err = rt.navigate(&evil_base).await.unwrap_err();
                assert!(
                    err.to_string().contains("blocked by render policy"),
                    "denied navigation in netns should be policy-refused, got {err:?}"
                );
                assert_eq!(evil_hits.load(Ordering::SeqCst), hits_before);
            }
            rt.close().await.unwrap();
            eprintln!("R1_TRIAL_PASS: trial {trial} zero direct UDP packets");
        }
        eprintln!(
            "R1_VERDICT_PASS: zero host-observed non-proxy UDP across 3 trials incl WebRTC/QUIC triggers, positive control observable"
        );
    }

    /// R12 pre-registered screencast probe (Phase 3 Batch 0;
    /// criteria in `docs/phase3/probe-r12-screencast.md`, copied
    /// from architecture.md §7.2 before this run): sustained
    /// ack-flow-controlled CDP screencast frames under the
    /// production proxy-pointed launch on the pinned build,
    /// measured fps/size envelope printed for the record. Run by
    /// the s3-spike workflow.
    #[tokio::test]
    #[ignore = "R12 probe: requires a Chromium binary; set NYX_CHROMIUM_PATH"]
    async fn r12_screencast_probe_pre_registered() {
        use super::BrowserRuntime as _;
        use chromiumoxide::cdp::browser_protocol::page::{
            EventScreencastFrame, ScreencastFrameAckParams, StartScreencastFormat,
            StartScreencastParams, StopScreencastParams,
        };
        use futures_util::StreamExt as _;
        let exe = std::env::var_os("NYX_CHROMIUM_PATH").map(PathBuf::from);
        let no_sandbox = std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1");
        let (base, good_port, _evil_base, _evil_port, _evil_hits) = serve_s3_fixture();
        // Production proxy-pointed launch (`launch_config` with the
        // policy grants, exactly as the S3 main leg launches). The
        // sandbox flag follows the workflow's container-only
        // NYX_CHROMIUM_NO_SANDBOX=1 accommodation (harness fix from
        // spike run 49781647768, where sandbox-on launch exited 134
        // in the GH container before any frame could be measured);
        // outside the container the env is unset and the sandbox
        // stays on.
        let cfg = super::LaunchConfig {
            executable: exe,
            no_sandbox,
            policy: super::RenderPolicy {
                grants: vec![rgrant(
                    "http",
                    "127.0.0.1",
                    Some(good_port),
                    "r12 screencast fixture",
                )],
                ..super::RenderPolicy::default()
            },
            ..super::LaunchConfig::default()
        };
        let mut rt = ChromiumCdpRuntime::launch_config(cfg, capturing_audit().1)
            .await
            .expect("r12 proxy-pointed launch");
        rt.navigate(&base).await.unwrap();
        let page = rt.page.clone().expect("r12 page");
        let mut events = page
            .event_listener::<EventScreencastFrame>()
            .await
            .expect("screencast event listener");
        let started = std::time::Instant::now();
        page.execute(
            StartScreencastParams::builder()
                .format(StartScreencastFormat::Jpeg)
                .quality(80)
                .max_width(1280)
                .max_height(800)
                .every_nth_frame(1)
                .build(),
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "R12_VERDICT_FAIL: Page.startScreencast rejected under proxy-pointed launch: {e}"
            )
        });

        let window = Duration::from_secs(65);
        let slow_at = Duration::from_secs(30);
        let slow_for = Duration::from_secs(3);
        let mut frames = 0u64;
        let mut frames_late = 0u64;
        let mut size_min = u64::MAX;
        let mut size_max = 0u64;
        let mut size_sum = 0u64;
        let mut ack_total_ms = 0u128;
        let mut ack_max_ms = 0u128;
        let mut ack_count = 0u64;
        let mut slow_paused = false;
        let mut last_mutation = std::time::Instant::now();
        let mut mutation_seq = 0u64;
        while started.elapsed() < window {
            // Slow-consumer sub-leg: withhold acks/polling briefly;
            // the stream must resume afterwards (drop-to-latest).
            if !slow_paused && started.elapsed() >= slow_at {
                slow_paused = true;
                tokio::time::sleep(slow_for).await;
                eprintln!("R12_SLOW_CONSUMER: ack pause elapsed, resuming");
                continue;
            }
            if last_mutation.elapsed() >= Duration::from_secs(1) {
                last_mutation = std::time::Instant::now();
                mutation_seq += 1;
                let _ = eval_string(
                    &page,
                    &format!(
                        "(()=>{{const d=document.createElement('div');d.textContent='mutation {mutation_seq}';document.body.appendChild(d);window.scrollBy(0,10);}})()"
                    ),
                )
                .await;
            }
            match tokio::time::timeout(Duration::from_millis(400), events.next()).await {
                Ok(Some(frame)) => {
                    frames += 1;
                    if started.elapsed() >= window - Duration::from_secs(10) {
                        frames_late += 1;
                    }
                    let frame_bytes: &[u8] = frame.data.as_ref();
                    let est_bytes = frame_bytes.len() as u64;
                    size_min = size_min.min(est_bytes);
                    size_max = size_max.max(est_bytes);
                    size_sum += est_bytes;
                    let ack_start = std::time::Instant::now();
                    let _ = page
                        .execute(ScreencastFrameAckParams::new(frame.session_id))
                        .await;
                    let ack_ms = ack_start.elapsed().as_millis();
                    ack_total_ms += ack_ms;
                    ack_max_ms = ack_max_ms.max(ack_ms);
                    ack_count += 1;
                }
                Ok(None) => {
                    eprintln!("R12_STREAM_END: event stream closed after {frames} frames");
                    break;
                }
                Err(_) => {}
            }
        }
        let _ = page.execute(StopScreencastParams {}).await;
        let elapsed_s = started.elapsed().as_secs_f64();
        let fps = frames as f64 / elapsed_s;
        let size_mean = size_sum.checked_div(frames).unwrap_or(0);
        let ack_mean = ack_total_ms.checked_div(ack_count as u128).unwrap_or(0);
        eprintln!(
            "R12_ENVELOPE: frames={frames} fps={fps:.2} elapsed_s={elapsed_s:.1} \
             size_min_est={} size_max_est={size_max} size_mean_est={size_mean} \
             ack_mean_ms={ack_mean} ack_max_ms={ack_max_ms} late_frames={frames_late} slow_paused={slow_paused}",
            if frames > 0 { size_min } else { 0 }
        );
        assert!(
            frames >= 60 && frames_late > 0 && size_max > 0,
            "R12_VERDICT_FAIL: sustained ack-flow-controlled frames not observed (frames={frames} late={frames_late} max_size={size_max})"
        );
        eprintln!("R12_VERDICT_PASS: sustained ack-flow-controlled screencast frames under proxy-pointed launch");
        drop(events);
        drop(page);
        rt.close().await.unwrap();
    }

    /// Poll for the next screencast frame, mutating the fixture DOM
    /// between polls so the compositor produces frames (the R12
    /// stimulus shape). Returns `None` at the deadline.
    async fn poll_screencast_frame(
        rt: &mut ChromiumCdpRuntime,
        page: &chromiumoxide::Page,
        deadline: Instant,
        seq: &mut u64,
    ) -> Option<ScreencastFrame> {
        use super::BrowserRuntime as _;
        while Instant::now() < deadline {
            if let Ok(Some(frame)) = rt.next_screencast_frame().await {
                return Some(frame);
            }
            *seq += 1;
            let _ = eval_string(
                page,
                &format!(
                    "(()=>{{const d=document.createElement('div');d.textContent='screencast contract {seq}';document.body.appendChild(d);window.scrollBy(0,12);}})()"
                ),
            )
            .await;
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        None
    }

    /// Batch 5 screencast contract leg (real Chromium, s3-spike cell):
    /// the trait surface over the production proxy-pointed launch —
    /// managed-launch capability claim, JPEG frames with sane
    /// dimensions and monotonic ids, ack flow control (withheld ack
    /// yields no further frame — bounded, no hang — and acking
    /// resumes the stream: the R12 slow-consumer shape), then an
    /// idempotent stop and a stop/restart cycle. Claim boundary is
    /// the R12 partial-pass envelope only; this leg asserts flow and
    /// shape, never an fps (max sustainable fps stays unmeasured).
    #[tokio::test]
    #[ignore = "requires a Chromium binary; set NYX_CHROMIUM_PATH (s3-spike workflow)"]
    async fn screencast_contract_chromium() {
        use super::BrowserRuntime as _;
        let exe = std::env::var_os("NYX_CHROMIUM_PATH").map(PathBuf::from);
        let no_sandbox = std::env::var("NYX_CHROMIUM_NO_SANDBOX").as_deref() == Ok("1");
        let (base, good_port, _evil_base, _evil_port, _evil_hits) = serve_s3_fixture();
        let cfg = super::LaunchConfig {
            executable: exe,
            no_sandbox,
            policy: super::RenderPolicy {
                grants: vec![rgrant(
                    "http",
                    "127.0.0.1",
                    Some(good_port),
                    "screencast contract fixture",
                )],
                ..super::RenderPolicy::default()
            },
            ..super::LaunchConfig::default()
        };
        let mut rt = ChromiumCdpRuntime::launch_config(cfg, capturing_audit().1)
            .await
            .expect("contract proxy-pointed launch");
        assert!(
            rt.capabilities().screencast,
            "managed Chromium launch claims screencast (Batch 5)"
        );
        assert!(
            !rt.capabilities().network_isolated,
            "network_isolated claim unchanged (false)"
        );
        rt.navigate(&base).await.expect("contract navigate");
        let page = rt.page.clone().expect("contract page");
        rt.start_screencast(&ScreencastConfig::default())
            .await
            .expect("start screencast");
        // Idempotent second start while running.
        rt.start_screencast(&ScreencastConfig::default())
            .await
            .expect("idempotent re-start");

        let mut seq = 0u64;
        let first = poll_screencast_frame(
            &mut rt,
            &page,
            Instant::now() + Duration::from_secs(20),
            &mut seq,
        )
        .await
        .expect("first screencast frame within deadline");
        assert!(
            first.jpeg.len() > 2 && first.jpeg[0] == 0xFF && first.jpeg[1] == 0xD8,
            "frame is JPEG (SOI magic), got {} bytes",
            first.jpeg.len()
        );
        assert!(
            first.width >= 1 && first.width <= 1280 && first.height >= 1 && first.height <= 800,
            "frame dimensions inside probe envelope: {}x{}",
            first.width,
            first.height
        );

        // Slow-consumer leg: withhold the ack while mutating — no new
        // frame may be delivered (bounded latest-only slot + CDP
        // ack flow control), and polling must not hang.
        for _ in 0..3 {
            seq += 1;
            let _ = eval_string(
                &page,
                &format!(
                    "(()=>{{const d=document.createElement('div');d.textContent='withheld {seq}';document.body.appendChild(d);}})()"
                ),
            )
            .await;
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let during = rt
            .next_screencast_frame()
            .await
            .expect("poll during withheld ack");
        assert!(
            during.is_none(),
            "no further frame while the previous is unacked (bounded flow)"
        );
        // Ack resumes the stream with a strictly later id.
        rt.ack_screencast_frame(first.frame_id)
            .await
            .expect("ack first frame");
        let second = poll_screencast_frame(
            &mut rt,
            &page,
            Instant::now() + Duration::from_secs(20),
            &mut seq,
        )
        .await
        .expect("stream resumed after ack");
        assert!(
            second.frame_id > first.frame_id,
            "frame ids monotonic: {} -> {}",
            first.frame_id,
            second.frame_id
        );
        rt.ack_screencast_frame(second.frame_id)
            .await
            .expect("ack second frame");

        // Idempotent stop, then a restart cycle delivers frames again.
        rt.stop_screencast().await.expect("stop screencast");
        rt.stop_screencast().await.expect("idempotent re-stop");
        assert!(
            rt.next_screencast_frame()
                .await
                .expect("poll after stop")
                .is_none(),
            "no frames after stop"
        );
        rt.start_screencast(&ScreencastConfig::default())
            .await
            .expect("restart screencast");
        let third = poll_screencast_frame(
            &mut rt,
            &page,
            Instant::now() + Duration::from_secs(20),
            &mut seq,
        )
        .await
        .expect("frames after restart");
        assert!(third.jpeg.len() > 2 && third.jpeg[0] == 0xFF && third.jpeg[1] == 0xD8);
        rt.ack_screencast_frame(third.frame_id)
            .await
            .expect("ack restarted frame");
        rt.stop_screencast().await.expect("final stop");
        eprintln!(
            "SCREENCAST_CONTRACT_OK: ids {} -> {} (restart {}), sizes {} {} {}",
            first.frame_id,
            second.frame_id,
            third.frame_id,
            first.jpeg.len(),
            second.jpeg.len(),
            third.jpeg.len()
        );
        rt.close().await.unwrap();
    }

    /// Sandbox-on launch smoke (Gate B M-F evidence leg): the s3-spike
    /// workflow runs this expecting failure in its container (no usable
    /// Chromium sandbox there); a pass means the sandbox works.
    #[tokio::test]
    #[ignore = "requires a Chromium binary; set NYX_CHROMIUM_PATH"]
    async fn sandbox_on_launch_smoke() {
        let exe = std::env::var_os("NYX_CHROMIUM_PATH").map(PathBuf::from);
        let (base, good_port, _evil_base, _evil_port, _hits) = serve_s3_fixture();
        let mut rt = ChromiumCdpRuntime::launch_with_policy(
            exe.as_deref(),
            vec![rgrant(
                "http",
                "127.0.0.1",
                Some(good_port),
                "sandbox-on smoke",
            )],
            capturing_audit().1,
        )
        .await
        .expect("sandbox-on launch");
        rt.navigate(&base).await.expect("sandbox-on navigate");
        assert!(
            rt.page_content().await.unwrap().contains("NyxS3Fixture"),
            "sandbox-on fixture page did not load"
        );
    }

    use std::path::PathBuf;
}
