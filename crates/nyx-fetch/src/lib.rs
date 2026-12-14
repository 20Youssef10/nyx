//! `nyx-fetch` — HTTP fetcher (Phase 1 core slice).
//!
//! Responsibilities (architecture §2): connection setup with the SSRF
//! guard (resolve-once, reject mixed answers, pinned-IP connect with SNI
//! verification, per-redirect revalidation — `security-and-compliance.md`),
//! robots.txt (fetched once per host, cached 6h, honoured unless the
//! caller overrides), conditional GET (ETag / Last-Modified), size guards,
//! and redirect handling bounded by `max_redirects`.
//!
//! Phase 1 slice note: a fresh reqwest client is built per request so the
//! resolved addresses can be pinned via `resolve_to_addrs`, and the
//! connected peer address is verified against the validated set after
//! every send (`remote_addr`), so a pin miss can never silently fall back
//! to an unvalidated resolution (security review M4). Connection pooling
//! lands with the production resolver (hickory) in the Phase 1 hardening
//! pass; the guard semantics here are the contract that pass must
//! preserve.
//!
//! Private/loopback targets are reachable only under a per-host
//! [`PrivateHostGrant`] (non-blank reason, re-authorised per redirect
//! hop — security §10 `net:private`); always-denied special-use ranges
//! are rejected even under a grant. One overall deadline
//! (`FetchOptions::timeout`) spans DNS, robots and every redirect hop.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

/// Default User-Agent identifying Nyx honestly (polite by default).
pub const DEFAULT_USER_AGENT: &str = "nyx/0.1 (+https://github.com/20Youssef10/nyx)";

/// Default maximum response body size (10 MiB, architecture §5 memory guards).
pub const DEFAULT_MAX_BYTES: usize = 10 * 1024 * 1024;

/// robots.txt cache TTL (data-model §6: fetched once per host, cached 6h).
pub const ROBOTS_TTL: Duration = Duration::from_secs(6 * 60 * 60);

/// Short cache TTL for transient robots failures (5xx/429/transport,
/// security review F-10): never the 6h allow-all caching of a failure.
pub const ROBOTS_NEGATIVE_TTL: Duration = Duration::from_secs(5 * 60);

/// Hard cap on robots.txt body size (512KiB; F-11). Overflow is treated
/// as a transient robots failure, never read unbounded.
pub const ROBOTS_MAX_BYTES: usize = 512 * 1024;

/// Maximum redirects followed for robots.txt itself (RFC 9309: 5).
pub const ROBOTS_MAX_REDIRECTS: usize = 5;

/// Per-host grant to fetch private/loopback/link-local targets
/// (security §10: `net:private` + reason, audit-stamped pre-execution
/// at the surface). A grant authorises only its named hosts and only
/// when its reason is non-blank; it is re-checked on every redirect
/// hop, so a granted host redirecting to a different private host is
/// still blocked. Always-denied ranges ([`is_always_denied_ip`]) are
/// rejected even under a grant.
#[derive(Debug, Clone)]
pub struct PrivateHostGrant {
    /// Exact hosts this grant covers (case-insensitive; trailing dot
    /// and IPv6 brackets normalised away).
    pub hosts: Vec<String>,
    /// Recorded reason (required, non-blank).
    pub reason: String,
}

impl PrivateHostGrant {
    /// Whether this grant covers `host` (reason-carrying: a blank
    /// reason authorises nothing).
    pub fn allows_host(&self, host: &str) -> bool {
        !self.reason.trim().is_empty()
            && self
                .hosts
                .iter()
                .any(|h| normalise_host(h) == normalise_host(host))
    }
}

/// Robots bypass grant (security §10: `robots:override` + reason +
/// target-authorisation attestation, pre-execution). Both fields must
/// be non-blank for the override to apply.
#[derive(Debug, Clone)]
pub struct RobotsOverride {
    /// Recorded reason for bypassing robots.txt.
    pub reason: String,
    /// Target-authorisation attestation (operator-owned/authorised).
    pub attestation: String,
}

impl RobotsOverride {
    /// Whether this override is complete (reason + attestation present).
    pub fn allows_bypass(&self) -> bool {
        !self.reason.trim().is_empty() && !self.attestation.trim().is_empty()
    }
}

fn normalise_host(host: &str) -> String {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    let lowered = trimmed.to_lowercase();
    lowered.strip_suffix('.').unwrap_or(&lowered).to_string()
}

/// Options for one fetch.
#[derive(Debug, Clone)]
pub struct FetchOptions {
    /// User-Agent header.
    pub user_agent: String,
    /// Overall deadline for the whole fetch (DNS + robots + redirects
    /// + body), computed once at entry — never reset per hop.
    pub timeout: Duration,
    /// Maximum response body size in bytes.
    pub max_bytes: usize,
    /// Per-host private-target grants (empty by default: the shipped
    /// binary refuses private targets unless the operator supplies
    /// `--allow-private-host` + `--allow-private-reason`).
    pub private_grants: Vec<PrivateHostGrant>,
    /// Robots bypass grant; `None` (default) honours robots.txt.
    pub robots_override: Option<RobotsOverride>,
    /// Maximum redirects to follow manually (each revalidated).
    pub max_redirects: usize,
    /// Conditional-GET validators from a previous fetch of this URL.
    /// Sent on the first request only (never leaked cross-hop, F-18).
    pub if_none_match: Option<String>,
    /// Conditional-GET validator (`Last-Modified`).
    pub if_modified_since: Option<String>,
}

impl Default for FetchOptions {
    fn default() -> Self {
        FetchOptions {
            user_agent: DEFAULT_USER_AGENT.to_string(),
            timeout: Duration::from_secs(20),
            max_bytes: DEFAULT_MAX_BYTES,
            private_grants: Vec::new(),
            robots_override: None,
            max_redirects: 10,
            if_none_match: None,
            if_modified_since: None,
        }
    }
}

/// Fetch errors (mapped to api-spec §8 codes by the surfaces).
#[derive(Debug)]
pub enum FetchError {
    /// URL does not parse or uses an unsupported scheme.
    InvalidUrl(String),
    /// SSRF guard rejected the resolved addresses.
    SsrfBlocked(String),
    /// robots.txt disallows this path for Nyx.
    RobotsDisallowed(String),
    /// Response body would exceed the size guard.
    TooLarge {
        /// Configured limit that was exceeded.
        limit: usize,
    },
    /// Redirect chain exceeded `max_redirects`.
    TooManyRedirects,
    /// The one overall fetch deadline expired (DNS, robots, a hop, or
    /// the body) — api-spec §8 `timeout`.
    Timeout,
    /// Transport/TLS/HTTP failure.
    Http(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::InvalidUrl(u) => write!(f, "invalid or unsupported URL: {u}"),
            FetchError::SsrfBlocked(why) => write!(f, "ssrf blocked: {why}"),
            FetchError::RobotsDisallowed(p) => write!(f, "robots.txt disallows: {p}"),
            FetchError::TooLarge { limit } => {
                write!(f, "response exceeds size limit ({limit} bytes)")
            }
            FetchError::TooManyRedirects => write!(f, "too many redirects"),
            FetchError::Timeout => write!(f, "fetch deadline exceeded (timeout)"),
            FetchError::Http(e) => write!(f, "http error: {e}"),
        }
    }
}

impl std::error::Error for FetchError {}

impl From<reqwest::Error> for FetchError {
    fn from(e: reqwest::Error) -> Self {
        FetchError::Http(e.to_string())
    }
}

/// Successful fetch outcome (body held in memory under the size guard;
/// oversized pages stream to blobs in the Phase 1 hardening pass).
#[derive(Debug, Clone)]
pub struct FetchOutcome {
    /// HTTP status code.
    pub status: u16,
    /// URL after redirects.
    pub final_url: String,
    /// Response headers, names lowercased, in arrival order.
    pub headers: Vec<(String, String)>,
    /// Response body bytes (empty on 304).
    pub body: Vec<u8>,
    /// Content-addressed snapshot reference: `sha256:<hex of body>`.
    /// Empty on a 304: no new snapshot was received, and minting the
    /// hash of empty bytes would fabricate a content address (F-18).
    pub snapshot_id: String,
    /// `ETag` response header, when present (conditional-GET bookkeeping).
    pub etag: Option<String>,
    /// `Last-Modified` response header, when present.
    pub last_modified: Option<String>,
    /// All network requests made: robots.txt fetches (incl. their
    /// redirects) + main requests (1 + redirects followed). No hidden
    /// second bill (api-spec §10, F-20).
    pub requests: u64,
    /// Subset of `requests` spent on robots.txt.
    pub robots_requests: u64,
    /// `Crawl-delay` (seconds) declared by the final hop's host in its
    /// robots.txt group for this agent, when respected. Callers plumb
    /// this into the crawl frontier delay floor
    /// (`Frontier::raise_host_delay_floor`, data-model §6, F-13).
    pub crawl_delay_secs: Option<u64>,
}

/// SSRF address classes (security review M2/M3): `Public` is fetchable,
/// `GrantableDenied` needs a matching [`PrivateHostGrant`] for the host,
/// `AlwaysDenied` is rejected under all circumstances (IANA
/// special-purpose ranges that are never legitimate fetch targets).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IpClass {
    Public,
    GrantableDenied,
    AlwaysDenied,
}

fn classify_v4(ip: std::net::Ipv4Addr) -> IpClass {
    let o = ip.octets();
    // Always-denied: "this network" 0.0.0.0/8, multicast 224.0.0.0/4,
    // reserved 240.0.0.0/4 (incl. 255.255.255.255 broadcast),
    // documentation TEST-NET ranges, benchmarking 198.18.0.0/15, and
    // the IETF protocol-assignments block 192.0.0.0/24.
    if o[0] == 0
        || ip.is_multicast()
        || o[0] >= 240
        || (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || (o[0] == 198 && (o[1] & 0xFE) == 18)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
    {
        return IpClass::AlwaysDenied;
    }
    // Grantable: loopback, RFC1918, link-local, CGNAT 100.64.0.0/10.
    if ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || (o[0] == 100 && (o[1] & 0xC0) == 0x40)
    {
        return IpClass::GrantableDenied;
    }
    IpClass::Public
}

fn v4_from_segments(hi: u16, lo: u16) -> std::net::Ipv4Addr {
    std::net::Ipv4Addr::new(
        (hi >> 8) as u8,
        (hi & 0xFF) as u8,
        (lo >> 8) as u8,
        (lo & 0xFF) as u8,
    )
}

fn classify_v6(ip: &std::net::Ipv6Addr) -> IpClass {
    let s = ip.segments();
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return classify_v4(mapped);
    }
    if ip.is_multicast() || ip.is_unspecified() {
        return IpClass::AlwaysDenied;
    }
    // Documentation 2001:db8::/32, deprecated site-local fec0::/10,
    // Teredo 2001::/32 (transition mechanism, never a plain web target).
    if (s[0] == 0x2001 && s[1] == 0xdb8)
        || ((s[0] & 0xFFC0) == 0xFEC0)
        || (s[0] == 0x2001 && s[1] == 0)
    {
        return IpClass::AlwaysDenied;
    }
    // NAT64 (well-known 64:ff9b::/96 and local-use 64:ff9b:1::/48):
    // classify by the embedded IPv4 address.
    if s[0] == 0x0064 && s[1] == 0xFF9B {
        return classify_v4(v4_from_segments(s[6], s[7]));
    }
    // 6to4 2002::/16 embeds an IPv4 in hextets 2–3.
    if s[0] == 0x2002 {
        let class = classify_v4(v4_from_segments(s[1], s[2]));
        if class != IpClass::Public {
            return class;
        }
        return IpClass::Public;
    }
    if ip.is_loopback() || is_unique_local_v6(ip) || is_link_local_v6(ip) {
        return IpClass::GrantableDenied;
    }
    // Deprecated IPv4-compatible ::a.b.c.d (first 80 bits zero, and not
    // ::1 handled above): classify by the embedded IPv4.
    if s[..6].iter().all(|seg| *seg == 0) {
        return classify_v4(v4_from_segments(s[6], s[7]));
    }
    IpClass::Public
}

fn classify_ip(ip: &IpAddr) -> IpClass {
    match ip {
        IpAddr::V4(v4) => classify_v4(*v4),
        IpAddr::V6(v6) => classify_v6(v6),
    }
}

/// Whether an IP is non-public under the SSRF guard (grantable-denied
/// or always-denied): loopback, private RFC1918, link-local,
/// unique-local, CGNAT, multicast, unspecified, documentation,
/// benchmarking, reserved, transition-mechanism embeddings of the
/// above, and IPv4-mapped/compatible forms.
pub fn is_private_ip(ip: &IpAddr) -> bool {
    classify_ip(ip) != IpClass::Public
}

/// Whether an IP is rejected even under a [`PrivateHostGrant`]:
/// `0.0.0.0/8`, multicast, unspecified, reserved `240.0.0.0/4`,
/// documentation and benchmarking ranges, `192.0.0.0/24`,
/// `2001:db8::/32`, `fec0::/10`, Teredo, and embeddings of the same.
pub fn is_always_denied_ip(ip: &IpAddr) -> bool {
    classify_ip(ip) == IpClass::AlwaysDenied
}

fn is_unique_local_v6(ip: &std::net::Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xFE00) == 0xFC00 // fc00::/7
}

fn is_link_local_v6(ip: &std::net::Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xFFC0) == 0xFE80 // fe80::/10
}

/// SSRF decision over one DNS answer set: a single always-denied
/// address rejects the set unconditionally; a single grantable-denied
/// (private) address rejects the whole set (mixed answers included —
/// the resolve-once rule) unless a reason-carrying grant covers this
/// exact host. Pure function for hermetic tests.
pub fn check_resolved_ips(
    host: &str,
    ips: &[IpAddr],
    private_grants: &[PrivateHostGrant],
) -> Result<(), FetchError> {
    if ips.is_empty() {
        return Err(FetchError::SsrfBlocked(format!(
            "no addresses resolved for {host}"
        )));
    }
    if let Some(bad) = ips.iter().find(|ip| is_always_denied_ip(ip)) {
        return Err(FetchError::SsrfBlocked(format!(
            "{host} resolves to always-denied non-public address {bad}"
        )));
    }
    let granted = private_grants.iter().any(|g| g.allows_host(host));
    if !granted {
        if let Some(bad) = ips.iter().find(|ip| is_private_ip(ip)) {
            return Err(FetchError::SsrfBlocked(format!(
                "{host} resolves to non-public address {bad} (no net:private grant for this host)"
            )));
        }
    }
    Ok(())
}

/// Parsed robots.txt rules for one user-agent group selection.
#[derive(Debug, Clone, Default)]
pub struct RobotsRules {
    rules: Vec<(String, bool)>, // (path prefix, allow)
    crawl_delay_secs: Option<u64>,
}

impl RobotsRules {
    /// Parse robots.txt text, selecting the group for `user_agent`
    /// (product-token match, falling back to `*`).
    pub fn parse(text: &str, user_agent: &str) -> Self {
        let token = user_agent
            .split(['/', ' ', '('])
            .next()
            .unwrap_or("*")
            .to_lowercase();
        type RobotsGroup = (Vec<String>, Vec<(String, bool)>, Option<u64>);
        let mut groups: Vec<RobotsGroup> = Vec::new();
        let mut agents: Vec<String> = Vec::new();
        let mut rules: Vec<(String, bool)> = Vec::new();
        let mut delay: Option<u64> = None;
        let mut flush =
            |agents: &mut Vec<String>, rules: &mut Vec<(String, bool)>, delay: &mut Option<u64>| {
                if !agents.is_empty() {
                    groups.push((std::mem::take(agents), std::mem::take(rules), *delay));
                    *delay = None;
                }
            };
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                flush(&mut agents, &mut rules, &mut delay);
                continue;
            }
            let Some((field, value)) = line.split_once(':') else {
                continue;
            };
            let (field, value) = (field.trim().to_lowercase(), value.trim());
            match field.as_str() {
                "user-agent" => {
                    if !rules.is_empty() || delay.is_some() {
                        flush(&mut agents, &mut rules, &mut delay);
                    }
                    agents.push(value.to_lowercase());
                }
                // RFC 9309: empty Disallow (or Allow) matches nothing and
                // must not block everything — skip empty patterns.
                "allow" if !agents.is_empty() && !value.is_empty() => {
                    rules.push((value.to_string(), true))
                }
                "disallow" if !agents.is_empty() && !value.is_empty() => {
                    rules.push((value.to_string(), false))
                }
                "crawl-delay" if !agents.is_empty() => {
                    // Fractional values occur in the wild ("7.5"); round
                    // up — delay floors only ever err polite.
                    delay = value
                        .parse::<f64>()
                        .ok()
                        .filter(|v| *v >= 0.0)
                        .map(|v| v.ceil() as u64);
                }
                _ => {}
            }
        }
        flush(&mut agents, &mut rules, &mut delay);

        // Most specific group wins; exact token beats wildcard. All
        // groups for the chosen agent are merged (RFC 9309 groups for
        // one agent accumulate, they do not shadow each other).
        let chosen: Vec<&RobotsGroup> = groups
            .iter()
            .filter(|(agents, _, _)| agents.iter().any(|a| a == &token))
            .collect();
        let chosen = if chosen.is_empty() {
            groups
                .iter()
                .filter(|(agents, _, _)| agents.iter().any(|a| a == "*"))
                .collect()
        } else {
            chosen
        };
        RobotsRules {
            rules: chosen
                .iter()
                .flat_map(|(_, rules, _)| rules.iter().cloned())
                .collect(),
            crawl_delay_secs: chosen.iter().filter_map(|(_, _, delay)| *delay).max(),
        }
    }

    /// Whether `path` (URL path + query) is allowed for this agent:
    /// longest matching pattern wins (ties go to Allow); no match means
    /// allowed. Patterns support RFC 9309 `*` wildcards and a trailing
    /// `$` end-anchor, and are tested against both the raw path and its
    /// percent-decoded form.
    pub fn is_allowed(&self, path: &str) -> bool {
        let decoded = percent_decode_lossy(path);
        let mut best: Option<(usize, bool)> = None;
        for (pattern, allow) in &self.rules {
            let rank = pattern.strip_suffix('$').unwrap_or(pattern).len();
            for candidate in [path, decoded.as_str()] {
                if wildcard_match(pattern, candidate) {
                    let better = match best {
                        None => true,
                        Some((len, best_allow)) => {
                            rank > len || (rank == len && *allow && !best_allow)
                        }
                    };
                    if better {
                        best = Some((rank, *allow));
                    }
                }
            }
        }
        best.map(|(_, allow)| allow).unwrap_or(true)
    }

    /// `Crawl-delay` seconds when the selected group declares one. Per
    /// data-model §6 this raises the per-host delay floor.
    pub fn crawl_delay_secs(&self) -> Option<u64> {
        self.crawl_delay_secs
    }

    /// Complete-disallow rules (RFC 9309 semantics for HTTP 401/403 on
    /// robots.txt).
    fn disallow_all() -> Self {
        RobotsRules {
            rules: vec![("/".to_string(), false)],
            crawl_delay_secs: None,
        }
    }
}

/// RFC 9309 pattern match: `*` matches any sequence; a trailing `$`
/// anchors the match to the end of the path.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let (pat, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let segs: Vec<&str> = pat.split('*').collect();
    if segs.len() == 1 {
        return if anchored {
            text == segs[0]
        } else {
            text.starts_with(segs[0])
        };
    }
    if !text.starts_with(segs[0]) {
        return false;
    }
    let mut pos = segs[0].len();
    let last_idx = segs.len() - 1;
    for seg in &segs[1..last_idx] {
        if seg.is_empty() {
            continue;
        }
        match text[pos..].find(seg) {
            Some(i) => pos += i + seg.len(),
            None => return false,
        }
    }
    let last = segs[last_idx];
    if anchored {
        text.ends_with(last) && text.len() - last.len() >= pos
    } else if last.is_empty() {
        true
    } else {
        text[pos..].find(last).is_some()
    }
}

/// Percent-decode a URL path lossily (for robots patterns written with
/// literal non-ASCII characters against encoded request paths).
fn percent_decode_lossy(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn ua_token(user_agent: &str) -> String {
    user_agent
        .split(['/', ' ', '('])
        .next()
        .unwrap_or("*")
        .to_lowercase()
}

/// Per-host robots cache (6h TTL for definitive answers, short
/// negative TTL for transient failures — data-model §6, F-10/F-14).
/// Keys are origin + user-agent token: rules parsed for one agent are
/// never reused for another.
///
/// Internally synchronised (`std::sync::Mutex`): safe to share across
/// concurrent fetch tasks via `Arc`. The lock is held only for brief
/// lookup/insert critical sections — never across the robots network
/// fetch — so concurrent duplicate robots fetches for one host are
/// benign (last insert wins) and semantics are unchanged.
#[derive(Debug, Default)]
pub struct RobotsCache {
    entries: std::sync::Mutex<HashMap<String, (RobotsRules, Instant, Duration)>>,
}

impl RobotsCache {
    /// Create an empty cache.
    pub fn new() -> Self {
        RobotsCache::default()
    }

    fn key(origin: &str, user_agent: &str) -> String {
        format!("{origin}\n{}", ua_token(user_agent))
    }

    fn lock_entries(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, (RobotsRules, Instant, Duration)>> {
        // Poison-tolerant: a panicked holder must not wedge the cache.
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn fresh(&self, key: &str) -> Option<RobotsRules> {
        let entries = self.lock_entries();
        entries
            .get(key)
            .filter(|(_, at, ttl)| at.elapsed() < *ttl)
            .map(|(rules, _, _)| rules.clone())
    }

    fn insert(&self, key: String, rules: RobotsRules, ttl: Duration) {
        let mut entries = self.lock_entries();
        // Evict expired entries on insert so attacker-chosen unique
        // origins cannot grow the map without bound (F-14).
        entries.retain(|_, (_, at, ttl)| at.elapsed() < *ttl);
        entries.insert(key, (rules, Instant::now(), ttl));
    }

    /// Cached `Crawl-delay` for `origin` + agent, when a fresh entry
    /// declares one. This is the accessor crawl drivers use to raise
    /// the frontier delay floor (F-13).
    pub fn crawl_delay_secs(&self, origin: &str, user_agent: &str) -> Option<u64> {
        self.fresh(&Self::key(origin, user_agent))
            .and_then(|rules| rules.crawl_delay_secs())
    }
}

/// `sha256:<hex>` content address for a snapshot body.
pub fn snapshot_id_for(body: &[u8]) -> String {
    let digest = Sha256::digest(body);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    format!("sha256:{hex}")
}

/// Remaining budget until `deadline`; `Timeout` once it has passed.
/// One deadline spans the whole fetch (F-15) — never reset per hop.
fn remaining(deadline: Instant) -> Result<Duration, FetchError> {
    let now = Instant::now();
    if now >= deadline {
        Err(FetchError::Timeout)
    } else {
        Ok(deadline - now)
    }
}

/// Canonical host identity for a URL (F-04): numeric hosts become
/// typed `IpAddr`s rendered canonically (the `url` crate has already
/// normalised decimal/octal/hex/short forms to dotted quads, and this
/// conversion makes the check operate on the typed address, never on
/// a re-parsed string); domains are lower-cased punycode as parsed.
/// Zone identifiers (`%eth0`) are rejected outright.
fn typed_host(url: &reqwest::Url) -> Result<String, FetchError> {
    let raw = url
        .host_str()
        .ok_or_else(|| FetchError::InvalidUrl(format!("no host in {url}")))?;
    if raw.contains('%') {
        return Err(FetchError::InvalidUrl(format!(
            "zone identifiers are not supported in hosts: {raw}"
        )));
    }
    // host_str serialises IPv6 hosts bracketed ("[::1]"); strip the
    // brackets so the typed parse sees the bare address.
    let bare = raw
        .strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .unwrap_or(raw);
    Ok(bare
        .parse::<IpAddr>()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|_| bare.to_lowercase()))
}

async fn resolve_host(
    host: &str,
    port: u16,
    deadline: Instant,
) -> Result<Vec<SocketAddr>, FetchError> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let budget = remaining(deadline)?;
    let addrs: Vec<SocketAddr> =
        tokio::time::timeout(budget, tokio::net::lookup_host((host, port)))
            .await
            .map_err(|_| FetchError::Timeout)?
            .map_err(|e| FetchError::Http(format!("dns lookup for {host}: {e}")))?
            .collect();
    if addrs.is_empty() {
        return Err(FetchError::SsrfBlocked(format!(
            "no addresses resolved for {host}"
        )));
    }
    Ok(addrs)
}

fn pinned_client(
    host: &str,
    addrs: &[SocketAddr],
    timeout: Duration,
    user_agent: &str,
) -> Result<reqwest::Client, FetchError> {
    let pinned: Vec<SocketAddr> = addrs.iter().map(|a| SocketAddr::new(a.ip(), 0)).collect();
    Ok(reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .user_agent(user_agent.to_string())
        .resolve_to_addrs(host, &pinned)
        .no_proxy()
        .build()?)
}

/// Fail-closed pin verification (F-02): the actually-connected peer
/// must be one of the validated addresses for this hop. A pin miss
/// that silently re-resolved inside reqwest is caught here instead of
/// connecting unvalidated, and an unavailable peer address fails too.
fn verify_peer(resp: &reqwest::Response, ips: &[IpAddr], host: &str) -> Result<(), FetchError> {
    match resp.remote_addr() {
        Some(addr) if ips.contains(&addr.ip()) => Ok(()),
        Some(addr) => Err(FetchError::SsrfBlocked(format!(
            "{host}: connected peer {} was not among the validated addresses {ips:?}",
            addr.ip()
        ))),
        None => Err(FetchError::SsrfBlocked(format!(
            "{host}: connected peer address unavailable, cannot verify pin"
        ))),
    }
}

/// Fetch robots.txt for `origin` (a parsed URL at the origin root)
/// with RFC 9309 failure semantics (F-10/F-11/F-12): 2xx parsed under
/// a hard size cap; 401/403 disallow-all; other 4xx allow-all; 5xx,
/// 429 and transport failures allow-all only under the short negative
/// TTL — a failure is never cached as allow-all for 6h. Redirects
/// (≤ [`ROBOTS_MAX_REDIRECTS`]) are followed with the same
/// resolve-once/check/pin/peer-verify discipline as the main fetch.
/// The only error propagated is `Timeout` (the shared deadline).
async fn fetch_robots(
    cache: &RobotsCache,
    origin: &reqwest::Url,
    opts: &FetchOptions,
    deadline: Instant,
    robots_requests: &mut u64,
) -> Result<RobotsRules, FetchError> {
    let key = RobotsCache::key(origin.as_str(), &opts.user_agent);
    if let Some(rules) = cache.fresh(&key) {
        return Ok(rules.clone());
    }
    let negative_key = key.clone();
    let negative = move |cache: &RobotsCache| {
        let rules = RobotsRules::default();
        cache.insert(negative_key.clone(), rules.clone(), ROBOTS_NEGATIVE_TTL);
        rules
    };
    let mut current = origin.clone();
    current.set_path("/robots.txt");
    current.set_query(None);
    current.set_fragment(None);
    let mut hops = 0usize;
    loop {
        let host = match typed_host(&current) {
            Ok(h) => h,
            Err(_) => return Ok(negative(cache)),
        };
        let port = current.port_or_known_default().unwrap_or(80);
        let addrs = match resolve_host(&host, port, deadline).await {
            Ok(a) => a,
            Err(FetchError::Timeout) => return Err(FetchError::Timeout),
            Err(_) => return Ok(negative(cache)),
        };
        let ips: Vec<IpAddr> = addrs.iter().map(|a| a.ip()).collect();
        if check_resolved_ips(&host, &ips, &opts.private_grants).is_err() {
            return Ok(negative(cache));
        }
        let client = match pinned_client(&host, &addrs, remaining(deadline)?, &opts.user_agent) {
            Ok(c) => c,
            Err(_) => return Ok(negative(cache)),
        };
        *robots_requests += 1;
        let mut resp = match client.get(current.clone()).send().await {
            Ok(r) => r,
            Err(_) => {
                if Instant::now() >= deadline {
                    return Err(FetchError::Timeout);
                }
                return Ok(negative(cache));
            }
        };
        if verify_peer(&resp, &ips, &host).is_err() {
            return Ok(negative(cache));
        }
        let status = resp.status().as_u16();
        if (300..400).contains(&status) && status != 304 {
            if hops >= ROBOTS_MAX_REDIRECTS {
                return Ok(negative(cache));
            }
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            return match location {
                Some(loc) => match current.join(&loc) {
                    Ok(next) if matches!(next.scheme(), "http" | "https") => {
                        current = next;
                        hops += 1;
                        continue;
                    }
                    _ => Ok(negative(cache)),
                },
                None => Ok(negative(cache)),
            };
        }
        if (200..300).contains(&status) {
            // Streamed read under the hard cap (never resp.text()).
            let mut body: Vec<u8> = Vec::new();
            loop {
                if Instant::now() >= deadline {
                    return Err(FetchError::Timeout);
                }
                match resp.chunk().await {
                    Ok(Some(chunk)) => {
                        if body.len() + chunk.len() > ROBOTS_MAX_BYTES {
                            return Ok(negative(cache));
                        }
                        body.extend_from_slice(&chunk);
                    }
                    Ok(None) => break,
                    Err(_) => return Ok(negative(cache)),
                }
            }
            let text = String::from_utf8_lossy(&body);
            let rules = RobotsRules::parse(&text, &opts.user_agent);
            cache.insert(key, rules.clone(), ROBOTS_TTL);
            return Ok(rules);
        }
        if status == 401 || status == 403 {
            let rules = RobotsRules::disallow_all();
            cache.insert(key, rules.clone(), ROBOTS_TTL);
            return Ok(rules);
        }
        if (400..500).contains(&status) && status != 429 {
            let rules = RobotsRules::default();
            cache.insert(key, rules.clone(), ROBOTS_TTL);
            return Ok(rules);
        }
        // 429 / 5xx / anything else: transient, short negative cache.
        return Ok(negative(cache));
    }
}

/// Robots pre-check for one URL without fetching it (Gate B wiring):
/// resolves the origin's robots.txt through the shared cache (same
/// TTL/failure semantics as the fetch path) and reports whether this
/// agent may fetch `url`'s path. A complete [`RobotsOverride`] in
/// `opts` allows unconditionally (callers audit the bypass; this fn
/// itself never fetches the page). Only `Timeout`/`InvalidUrl` (and
/// nothing else) surface as errors — transient robots failures follow
/// the fetch path's short-negative-cache allow-all semantics.
pub async fn check_robots(
    url: &str,
    opts: &FetchOptions,
    cache: &RobotsCache,
) -> Result<(), FetchError> {
    let mut current =
        reqwest::Url::parse(url).map_err(|e| FetchError::InvalidUrl(format!("{url}: {e}")))?;
    if !matches!(current.scheme(), "http" | "https") {
        return Err(FetchError::InvalidUrl(format!(
            "unsupported scheme in {url}"
        )));
    }
    if opts
        .robots_override
        .as_ref()
        .map(RobotsOverride::allows_bypass)
        .unwrap_or(false)
    {
        return Ok(());
    }
    // One overall deadline for the robots lookup (same discipline as
    // the fetch path's shared deadline).
    let deadline = Instant::now() + opts.timeout;
    let mut origin = current.clone();
    origin.set_path("/");
    origin.set_query(None);
    origin.set_fragment(None);
    let _ = origin.set_username("").is_ok();
    let _ = origin.set_password(None).is_ok();
    let mut robots_requests = 0u64;
    let rules = fetch_robots(cache, &origin, opts, deadline, &mut robots_requests).await?;
    let path_and_query = format!(
        "{}{}",
        current.path(),
        current.query().map(|q| format!("?{q}")).unwrap_or_default()
    );
    if rules.is_allowed(&path_and_query) {
        Ok(())
    } else {
        let host = typed_host(&current).unwrap_or_default();
        Err(FetchError::RobotsDisallowed(format!(
            "{host}{path_and_query}"
        )))
    }
}

/// Fetch one URL with SSRF guard, robots, conditional GET, redirect
/// revalidation, and the size guard. Thin wrapper over
/// [`fetch_url_with_cache`] with a throwaway robots cache.
pub async fn fetch_url(url: &str, opts: &FetchOptions) -> Result<FetchOutcome, FetchError> {
    let cache = RobotsCache::new();
    fetch_url_with_cache(url, opts, &cache).await
}

/// Fetch one URL, reusing `cache` for robots.txt across calls (one fetch
/// per host per job, data-model §6).
pub async fn fetch_url_with_cache(
    url: &str,
    opts: &FetchOptions,
    cache: &RobotsCache,
) -> Result<FetchOutcome, FetchError> {
    let mut current =
        reqwest::Url::parse(url).map_err(|e| FetchError::InvalidUrl(format!("{url}: {e}")))?;
    if !matches!(current.scheme(), "http" | "https") {
        return Err(FetchError::InvalidUrl(format!(
            "unsupported scheme in {url}"
        )));
    }

    // One overall deadline for the entire fetch (F-15): DNS, robots,
    // every redirect hop and the body all draw from this budget.
    let deadline = Instant::now() + opts.timeout;
    let mut main_requests: u64 = 0;
    let mut robots_requests: u64 = 0;
    let mut crawl_delay_secs: Option<u64>;
    loop {
        let host = typed_host(&current)?;
        let port = current.port_or_known_default().unwrap_or(80);

        // Resolve-once + SSRF decision for this hop (repeats per redirect,
        // with grants re-authorised for the new host — never inherited).
        let addrs = resolve_host(&host, port, deadline).await?;
        let ips: Vec<IpAddr> = addrs.iter().map(|a| a.ip()).collect();
        check_resolved_ips(&host, &ips, &opts.private_grants)?;

        let robots_overridden = opts
            .robots_override
            .as_ref()
            .map(RobotsOverride::allows_bypass)
            .unwrap_or(false);
        if !robots_overridden {
            // Origin built via the Url API (correct IPv6 bracketing,
            // F-12) — never string-formatted.
            let mut origin = current.clone();
            origin.set_path("/");
            origin.set_query(None);
            origin.set_fragment(None);
            let _ = origin.set_username("").is_ok();
            let _ = origin.set_password(None).is_ok();
            let rules = fetch_robots(cache, &origin, opts, deadline, &mut robots_requests).await?;
            crawl_delay_secs = rules.crawl_delay_secs();
            let path_and_query = format!(
                "{}{}",
                current.path(),
                current.query().map(|q| format!("?{q}")).unwrap_or_default()
            );
            if !rules.is_allowed(&path_and_query) {
                return Err(FetchError::RobotsDisallowed(format!(
                    "{host}{path_and_query}"
                )));
            }
        } else {
            crawl_delay_secs = None;
        }

        let client = pinned_client(&host, &addrs, remaining(deadline)?, &opts.user_agent)?;
        let mut request = client.get(current.clone());
        // Conditional validators go out on the first request only:
        // replaying the origin's ETag to a cross-host redirect target
        // leaks it and can fabricate a foreign 304 (F-18).
        if main_requests == 0 {
            if let Some(etag) = &opts.if_none_match {
                request = request.header(reqwest::header::IF_NONE_MATCH, etag.clone());
            }
            if let Some(since) = &opts.if_modified_since {
                request = request.header(reqwest::header::IF_MODIFIED_SINCE, since.clone());
            }
        }
        main_requests += 1;
        let resp = match request.send().await {
            Ok(r) => r,
            Err(e) => {
                return Err(if Instant::now() >= deadline {
                    FetchError::Timeout
                } else {
                    FetchError::from(e)
                });
            }
        };
        verify_peer(&resp, &ips, &host)?;
        let mut resp = resp;
        let status = resp.status().as_u16();

        if (300..400).contains(&status) && status != 304 {
            if main_requests > opts.max_redirects as u64 {
                return Err(FetchError::TooManyRedirects);
            }
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            match location {
                Some(loc) => {
                    current = current
                        .join(&loc)
                        .map_err(|e| FetchError::InvalidUrl(format!("redirect: {e}")))?;
                    if !matches!(current.scheme(), "http" | "https") {
                        return Err(FetchError::InvalidUrl(format!(
                            "redirect to unsupported scheme in {loc}"
                        )));
                    }
                    continue;
                }
                None => {
                    // Redirect status without Location: treat as final.
                }
            }
        }

        let headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_lowercase(),
                    v.to_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        let etag = header_value(&headers, "etag");
        let last_modified = header_value(&headers, "last-modified");

        if status == 304 {
            return Ok(FetchOutcome {
                status,
                final_url: current.to_string(),
                headers,
                body: Vec::new(),
                // No new snapshot arrived; never mint the empty hash.
                snapshot_id: String::new(),
                etag,
                last_modified,
                requests: main_requests + robots_requests,
                robots_requests,
                crawl_delay_secs,
            });
        }

        if let Some(len) = resp.content_length() {
            if len > opts.max_bytes as u64 {
                return Err(FetchError::TooLarge {
                    limit: opts.max_bytes,
                });
            }
        }
        let mut body: Vec<u8> = Vec::new();
        loop {
            if Instant::now() >= deadline {
                return Err(FetchError::Timeout);
            }
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    if body.len() + chunk.len() > opts.max_bytes {
                        return Err(FetchError::TooLarge {
                            limit: opts.max_bytes,
                        });
                    }
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(e) => {
                    return Err(if Instant::now() >= deadline {
                        FetchError::Timeout
                    } else {
                        FetchError::from(e)
                    });
                }
            }
        }
        let snapshot_id = snapshot_id_for(&body);
        return Ok(FetchOutcome {
            status,
            final_url: current.to_string(),
            headers,
            body,
            snapshot_id,
            etag,
            last_modified,
            requests: main_requests + robots_requests,
            robots_requests,
            crawl_delay_secs,
        });
    }
}

fn header_value(headers: &[(String, String)], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_ranges() {
        for s in [
            // Grantable-denied classes.
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.1.1",
            "100.64.0.1",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "::ffff:7f00:1",
            "2002:7f00:1::1",           // 6to4 embedding 127.0.0.1
            "64:ff9b::169.254.169.254", // NAT64 embedding link-local
            "::127.0.0.1",              // IPv4-compatible embedding loopback
            // Always-denied classes.
            "0.0.0.0",
            "0.0.0.1",
            "0.255.255.255",
            "240.0.0.1",
            "255.255.255.255",
            "224.0.0.1",
            "198.18.0.1",
            "198.19.255.255",
            "192.0.2.1",
            "198.51.100.1",
            "203.0.113.1",
            "192.0.0.1",
            "fec0::1",
            "2001:db8::1",
            "2001::1",
        ] {
            assert!(is_private_ip(&s.parse().unwrap()), "{s} should be private");
        }
        for s in [
            "93.184.216.34",
            "8.8.8.8",
            "172.32.0.1",
            "2606:4700:4700::1111",
            "198.17.0.1",
            "198.20.0.1",
            "223.255.255.1",
            "100.128.0.1",
            "100.63.0.1",
            "192.0.3.1",
            "2001:db7::1",
            "2002:808:808::1",  // 6to4 embedding 8.8.8.8
            "64:ff9b::808:808", // NAT64 embedding 8.8.8.8
        ] {
            assert!(!is_private_ip(&s.parse().unwrap()), "{s} should be public");
        }
    }

    #[test]
    fn grant_classes() {
        let grant = vec![PrivateHostGrant {
            hosts: vec!["svc.internal".to_string()],
            reason: "internal crawl".to_string(),
        }];
        // Grantable classes: allowed only under a matching grant.
        for s in ["127.0.0.1", "10.0.0.1", "169.254.169.254", "fd00::1", "::1"] {
            let ip: IpAddr = s.parse().unwrap();
            assert!(
                check_resolved_ips("svc.internal", &[ip], &grant).is_ok(),
                "{s}"
            );
            assert!(
                check_resolved_ips("svc.internal", &[ip], &[]).is_err(),
                "{s}"
            );
            assert!(!is_always_denied_ip(&ip), "{s}");
        }
        // Always-denied classes: rejected even under a grant.
        for s in [
            "0.0.0.1",
            "240.0.0.1",
            "198.18.0.1",
            "192.0.2.1",
            "2001:db8::1",
            "224.0.0.1",
        ] {
            let ip: IpAddr = s.parse().unwrap();
            assert!(is_always_denied_ip(&ip), "{s}");
            assert!(
                check_resolved_ips("svc.internal", &[ip], &grant).is_err(),
                "{s} must be rejected even with a grant"
            );
        }
        // A blank reason authorises nothing.
        let blank = vec![PrivateHostGrant {
            hosts: vec!["svc.internal".to_string()],
            reason: "  ".to_string(),
        }];
        assert!(
            check_resolved_ips("svc.internal", &["127.0.0.1".parse().unwrap()], &blank).is_err()
        );
    }

    #[test]
    fn mixed_answers_rejected() {
        let ips: Vec<IpAddr> = vec!["8.8.8.8".parse().unwrap(), "10.0.0.1".parse().unwrap()];
        let grant = vec![PrivateHostGrant {
            hosts: vec!["example.com".to_string()],
            reason: "mixed-answer fixture".to_string(),
        }];
        assert!(matches!(
            check_resolved_ips("example.com", &ips, &[]),
            Err(FetchError::SsrfBlocked(_))
        ));
        assert!(check_resolved_ips("example.com", &ips, &grant).is_ok());
        assert!(check_resolved_ips("example.com", &[], &grant).is_err());
        // Grant is per-host: the same answers for another host fail.
        assert!(check_resolved_ips("other.example.com", &ips, &grant).is_err());
    }

    #[test]
    fn robots_longest_match_and_delay() {
        let text = "\
User-agent: *
Disallow: /private/
Allow: /private/public.html
Crawl-delay: 7

User-agent: otherbot
Disallow: /
";
        let rules = RobotsRules::parse(text, "nyx/0.1");
        assert!(!rules.is_allowed("/private/secret"));
        assert!(rules.is_allowed("/private/public.html"));
        assert!(rules.is_allowed("/index.html"));
        assert_eq!(rules.crawl_delay_secs(), Some(7));

        let other = RobotsRules::parse(text, "otherbot/1.0");
        assert!(!other.is_allowed("/anything"));
    }

    #[test]
    fn snapshot_ids_are_content_addressed() {
        assert_eq!(
            snapshot_id_for(b"hello"),
            "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert_ne!(snapshot_id_for(b"a"), snapshot_id_for(b"b"));
    }

    #[tokio::test]
    async fn loopback_literal_blocked_without_network() {
        let opts = FetchOptions::default();
        let err = fetch_url("http://127.0.0.1:9/x", &opts).await.unwrap_err();
        assert!(matches!(err, FetchError::SsrfBlocked(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn non_http_scheme_rejected() {
        let opts = FetchOptions::default();
        let err = fetch_url("file:///etc/passwd", &opts).await.unwrap_err();
        assert!(matches!(err, FetchError::InvalidUrl(_)), "got {err:?}");
    }

    #[test]
    fn robots_parser_fixes() {
        // Empty Disallow means allow-all (RFC 9309), never block-all.
        let rules = RobotsRules::parse("User-agent: *\nDisallow:\n", "nyx/0.1");
        assert!(rules.is_allowed("/anything"));
        // Wildcards and end anchor.
        let rules = RobotsRules::parse(
            "User-agent: *\nDisallow: /tmp/*\nDisallow: /*.pdf$\n",
            "nyx/0.1",
        );
        assert!(!rules.is_allowed("/tmp/x"));
        assert!(rules.is_allowed("/other"));
        assert!(!rules.is_allowed("/a/b.pdf"));
        assert!(rules.is_allowed("/a/b.pdfx"));
        assert!(rules.is_allowed("/a/b.txt"));
        // Equal-length tie goes to Allow.
        let rules = RobotsRules::parse("User-agent: *\nDisallow: /x\nAllow: /x\n", "nyx/0.1");
        assert!(rules.is_allowed("/x"));
        // Repeated groups for one agent merge.
        let rules = RobotsRules::parse(
            "User-agent: *\nDisallow: /a\n\nUser-agent: *\nDisallow: /b\n",
            "nyx/0.1",
        );
        assert!(!rules.is_allowed("/a"));
        assert!(!rules.is_allowed("/b"));
        // Fractional Crawl-delay rounds up; percent-encoded paths match
        // literal non-ASCII patterns after decoding.
        let rules = RobotsRules::parse(
            "User-agent: *\nCrawl-delay: 7.5\nDisallow: /café\n",
            "nyx/0.1",
        );
        assert_eq!(rules.crawl_delay_secs(), Some(8));
        assert!(!rules.is_allowed("/caf%C3%A9"));
    }

    // --- Loopback fixture server (hermetic; no external network) ---

    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    type Seen = Arc<Mutex<Vec<(String, String)>>>;

    fn serve_fixture<F>(handler: F) -> (String, Seen)
    where
        F: Fn(&str, &str) -> (u16, Option<String>, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let handler = Arc::new(handler);
        let seen_thread = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let handler = Arc::clone(&handler);
                let seen = Arc::clone(&seen_thread);
                std::thread::spawn(move || {
                    let mut buf = [0u8; 8192];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                    seen.lock().unwrap().push((path.clone(), req.clone()));
                    let (status, location, body) = handler(&path, &req);
                    let reason = match status {
                        200 => "OK",
                        302 => "Found",
                        304 => "Not Modified",
                        403 => "Forbidden",
                        404 => "Not Found",
                        500 => "Internal Server Error",
                        _ => "X",
                    };
                    let mut head = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    if let Some(loc) = &location {
                        head.push_str(&format!("Location: {loc}\r\n"));
                    }
                    head.push_str("\r\n");
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                    let _ = stream.flush();
                });
            }
        });
        (format!("http://127.0.0.1:{port}"), seen)
    }

    fn loopback_grant() -> Vec<PrivateHostGrant> {
        vec![PrivateHostGrant {
            hosts: vec!["127.0.0.1".to_string()],
            reason: "hermetic loopback fixture".to_string(),
        }]
    }

    fn count_seen(seen: &Seen, prefix: &str) -> usize {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p.starts_with(prefix))
            .count()
    }

    fn fixture_opts() -> FetchOptions {
        FetchOptions {
            private_grants: loopback_grant(),
            ..FetchOptions::default()
        }
    }

    #[tokio::test]
    async fn robots_403_disallows_page() {
        let (base, seen) = serve_fixture(|path, _| {
            if path == "/robots.txt" {
                (403, None, String::new())
            } else {
                (200, None, "secret".to_string())
            }
        });
        let err = fetch_url(&format!("{base}/page"), &fixture_opts())
            .await
            .unwrap_err();
        assert!(
            matches!(err, FetchError::RobotsDisallowed(_)),
            "got {err:?}"
        );
        assert_eq!(count_seen(&seen, "/page"), 0, "page must not be fetched");
    }

    #[tokio::test]
    async fn robots_500_is_transient_negative_cache() {
        let (base, seen) = serve_fixture(|path, _| {
            if path == "/robots.txt" {
                (500, None, String::new())
            } else {
                (200, None, "page".to_string())
            }
        });
        let cache = RobotsCache::new();
        for _ in 0..2 {
            let out = fetch_url_with_cache(&format!("{base}/page"), &fixture_opts(), &cache)
                .await
                .unwrap();
            assert_eq!(out.status, 200);
        }
        // One (failed) robots fetch, negatively cached; never allow-all 6h.
        assert_eq!(count_seen(&seen, "/robots.txt"), 1);
        assert_eq!(count_seen(&seen, "/page"), 2);
    }

    #[tokio::test]
    async fn concurrent_fetches_share_robots_cache() {
        // Batch B step 1: RobotsCache is internally synchronised;
        // concurrent duplicate robots fetches are benign (last insert
        // wins), and afterwards the shared cache serves hits.
        let (base, seen) = serve_fixture(|path, _| {
            if path == "/robots.txt" {
                (200, None, "User-agent: *\nAllow: /\n".to_string())
            } else {
                (200, None, "page".to_string())
            }
        });
        let cache = std::sync::Arc::new(RobotsCache::new());
        let mut handles = Vec::new();
        for _ in 0..4 {
            let cache = std::sync::Arc::clone(&cache);
            let url = format!("{base}/page");
            handles.push(tokio::spawn(async move {
                fetch_url_with_cache(&url, &fixture_opts(), &cache).await
            }));
        }
        for handle in handles {
            let out = handle.await.unwrap().unwrap();
            assert_eq!(out.status, 200);
        }
        let robots_before = count_seen(&seen, "/robots.txt");
        assert!(
            robots_before >= 1,
            "robots must have been fetched at least once"
        );
        let out = fetch_url_with_cache(&format!("{base}/page"), &fixture_opts(), &cache)
            .await
            .unwrap();
        assert_eq!(out.status, 200);
        assert_eq!(
            count_seen(&seen, "/robots.txt"),
            robots_before,
            "settled cache must serve the follow-up fetch without refetching robots"
        );
    }

    #[tokio::test]
    async fn crawl_delay_reaches_outcome_and_cache() {
        let (base, _seen) = serve_fixture(|path, _| {
            if path == "/robots.txt" {
                (
                    200,
                    None,
                    "User-agent: *\nAllow: /\nCrawl-delay: 7\n".to_string(),
                )
            } else {
                (200, None, "page".to_string())
            }
        });
        let cache = RobotsCache::new();
        let out = fetch_url_with_cache(&format!("{base}/page"), &fixture_opts(), &cache)
            .await
            .unwrap();
        assert_eq!(out.crawl_delay_secs, Some(7));
        assert_eq!(
            cache.crawl_delay_secs(&format!("{base}/"), DEFAULT_USER_AGENT),
            Some(7)
        );
        // Robots requests are accounted, not hidden (F-20).
        assert_eq!(out.robots_requests, 1);
        assert_eq!(out.requests, 2);
    }

    #[tokio::test]
    async fn redirect_to_link_local_blocked() {
        let (base, _seen) = serve_fixture(|path, _| match path {
            "/robots.txt" => (200, None, "User-agent: *\nAllow: /\n".to_string()),
            "/start" => (
                302,
                Some("http://169.254.169.254/latest/meta-data/".to_string()),
                String::new(),
            ),
            _ => (200, None, "x".to_string()),
        });
        let err = fetch_url(&format!("{base}/start"), &fixture_opts())
            .await
            .unwrap_err();
        assert!(matches!(err, FetchError::SsrfBlocked(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn redirect_grant_not_inherited_cross_host() {
        let (base, _seen) = serve_fixture(|path, _| match path {
            "/robots.txt" => (200, None, "User-agent: *\nAllow: /\n".to_string()),
            "/start" => (
                302,
                Some("http://10.0.0.1/admin".to_string()),
                String::new(),
            ),
            _ => (200, None, "x".to_string()),
        });
        // Grant covers only 127.0.0.1; the redirect target host differs.
        let err = fetch_url(&format!("{base}/start"), &fixture_opts())
            .await
            .unwrap_err();
        assert!(matches!(err, FetchError::SsrfBlocked(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn redirect_loop_bounded() {
        let (base, seen) = serve_fixture(|path, _| match path {
            "/robots.txt" => (200, None, "User-agent: *\nAllow: /\n".to_string()),
            _ => (302, Some("/loop".to_string()), String::new()),
        });
        let opts = FetchOptions {
            max_redirects: 2,
            ..fixture_opts()
        };
        let err = fetch_url(&format!("{base}/loop"), &opts).await.unwrap_err();
        assert!(matches!(err, FetchError::TooManyRedirects), "got {err:?}");
        assert_eq!(count_seen(&seen, "/loop"), 3);
    }

    #[tokio::test]
    async fn deadline_spans_robots_and_hops() {
        let (base, _seen) = serve_fixture(|path, _| {
            if path == "/robots.txt" {
                (200, None, "User-agent: *\nAllow: /\n".to_string())
            } else {
                std::thread::sleep(Duration::from_millis(1_500));
                (200, None, "late".to_string())
            }
        });
        let opts = FetchOptions {
            timeout: Duration::from_millis(100),
            ..fixture_opts()
        };
        let err = fetch_url(&format!("{base}/page"), &opts).await.unwrap_err();
        assert!(matches!(err, FetchError::Timeout), "got {err:?}");
    }

    #[tokio::test]
    async fn validators_first_hop_only_and_304_no_fabricated_snapshot() {
        let (base, seen) = serve_fixture(|path, _| match path {
            "/robots.txt" => (200, None, "User-agent: *\nAllow: /\n".to_string()),
            "/start" => (302, Some("/final".to_string()), String::new()),
            "/final" => (304, None, String::new()),
            _ => (404, None, String::new()),
        });
        let opts = FetchOptions {
            if_none_match: Some("\"abc123\"".to_string()),
            ..fixture_opts()
        };
        let out = fetch_url(&format!("{base}/start"), &opts).await.unwrap();
        assert_eq!(out.status, 304);
        assert!(
            out.snapshot_id.is_empty(),
            "304 must not mint a snapshot id"
        );
        let seen = seen.lock().unwrap();
        let start_req = seen
            .iter()
            .find(|(p, _)| p == "/start")
            .map(|(_, r)| r.to_lowercase())
            .unwrap_or_default();
        let final_req = seen
            .iter()
            .find(|(p, _)| p == "/final")
            .map(|(_, r)| r.to_lowercase())
            .unwrap_or_default();
        assert!(
            start_req.contains("if-none-match"),
            "first hop: {start_req}"
        );
        assert!(
            !final_req.contains("if-none-match"),
            "validator leaked cross-hop: {final_req}"
        );
    }

    #[tokio::test]
    async fn grant_requires_reason() {
        let opts = FetchOptions {
            private_grants: vec![PrivateHostGrant {
                hosts: vec!["127.0.0.1".to_string()],
                reason: " ".to_string(),
            }],
            ..FetchOptions::default()
        };
        let err = fetch_url("http://127.0.0.1:9/x", &opts).await.unwrap_err();
        assert!(matches!(err, FetchError::SsrfBlocked(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn noncanonical_ip_literals_blocked() {
        for url in [
            "http://2130706433/x",       // decimal 127.0.0.1
            "http://0x7f000001/x",       // hex 127.0.0.1
            "http://0177.0.0.1/x",       // octal 127.0.0.1
            "http://127.1/x",            // short form
            "http://127.0.1/x",          // short form
            "http://2852039166/latest/", // decimal 169.254.169.254
            "http://0xa9fea9fe/x",       // hex 169.254.169.254
            "http://[::ffff:7f00:1]/x",  // mapped, hex hextets
            "http://[0:0:0:0:0:ffff:127.0.0.1]/x",
            "http://0/x", // 0.0.0.0, always-denied
        ] {
            let err = fetch_url(url, &FetchOptions::default()).await.unwrap_err();
            assert!(
                matches!(err, FetchError::SsrfBlocked(_)),
                "{url}: got {err:?}"
            );
        }
    }
}
