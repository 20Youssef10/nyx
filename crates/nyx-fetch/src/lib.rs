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
//! resolved addresses can be pinned via `resolve_to_addrs`. Connection
//! pooling lands with the production resolver (hickory) in the Phase 1
//! hardening pass; the guard semantics here are the contract that pass
//! must preserve.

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

/// Options for one fetch.
#[derive(Debug, Clone)]
pub struct FetchOptions {
    /// User-Agent header.
    pub user_agent: String,
    /// Total request timeout.
    pub timeout: Duration,
    /// Maximum response body size in bytes.
    pub max_bytes: usize,
    /// Honour robots.txt unless the caller has an explicit override grant.
    pub respect_robots: bool,
    /// Permit private/loopback/link-local resolved addresses (internal
    /// crawls only; every use must be grant-scoped at the surface).
    pub allow_private_hosts: bool,
    /// Maximum redirects to follow manually (each revalidated).
    pub max_redirects: usize,
    /// Conditional-GET validators from a previous fetch of this URL.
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
            respect_robots: true,
            allow_private_hosts: false,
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
    pub snapshot_id: String,
    /// `ETag` response header, when present (conditional-GET bookkeeping).
    pub etag: Option<String>,
    /// `Last-Modified` response header, when present.
    pub last_modified: Option<String>,
    /// Network requests made (1 + redirects followed).
    pub requests: u64,
}

/// Whether an IP is in a range the SSRF guard denies by default:
/// loopback, private RFC1918, link-local, unique-local, multicast,
/// unspecified, and IPv4-mapped forms of the above.
pub fn is_private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_v4(*v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_private_v4(v4),
            None => {
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || is_unique_local_v6(v6)
                    || is_link_local_v6(v6)
            }
        },
    }
}

fn is_private_v4(ip: std::net::Ipv4Addr) -> bool {
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || (ip.octets()[0] == 100 && (ip.octets()[1] & 0xC0) == 0x40) // 100.64.0.0/10 CGNAT
        || ip.octets()[0] == 192 && ip.octets()[1] == 0 && ip.octets()[2] == 0 // 192.0.0.0/24
}

fn is_unique_local_v6(ip: &std::net::Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xFE00) == 0xFC00 // fc00::/7
}

fn is_link_local_v6(ip: &std::net::Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xFFC0) == 0xFE80 // fe80::/10
}

/// SSRF decision over one DNS answer set: with `allow_private` false, a
/// single private address (mixed answer) rejects the whole set — the
/// resolve-once rule from security-and-compliance.md. Pure function for
/// hermetic tests.
pub fn check_resolved_ips(
    host: &str,
    ips: &[IpAddr],
    allow_private: bool,
) -> Result<(), FetchError> {
    if ips.is_empty() {
        return Err(FetchError::SsrfBlocked(format!(
            "no addresses resolved for {host}"
        )));
    }
    if !allow_private {
        if let Some(bad) = ips.iter().find(|ip| is_private_ip(ip)) {
            return Err(FetchError::SsrfBlocked(format!(
                "{host} resolves to non-public address {bad}"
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
                "allow" if !agents.is_empty() => rules.push((value.to_string(), true)),
                "disallow" if !agents.is_empty() => rules.push((value.to_string(), false)),
                "crawl-delay" if !agents.is_empty() => {
                    delay = value.parse::<u64>().ok();
                }
                _ => {}
            }
        }
        flush(&mut agents, &mut rules, &mut delay);

        // Most specific group wins; exact token beats wildcard.
        let pick = groups
            .iter()
            .filter(|(agents, _, _)| agents.iter().any(|a| a == &token))
            .chain(
                groups
                    .iter()
                    .filter(|(agents, _, _)| agents.iter().any(|a| a == "*")),
            )
            .next();
        match pick {
            Some((_, rules, delay)) => RobotsRules {
                rules: rules.clone(),
                crawl_delay_secs: *delay,
            },
            None => RobotsRules::default(),
        }
    }

    /// Whether `path` (URL path + query) is allowed for this agent:
    /// longest matching prefix wins; no match means allowed.
    pub fn is_allowed(&self, path: &str) -> bool {
        let mut best: Option<(usize, bool)> = None;
        for (prefix, allow) in &self.rules {
            if path.starts_with(prefix.as_str()) {
                let replace = match best {
                    Some((len, _)) => prefix.len() > len,
                    None => true,
                };
                if replace {
                    best = Some((prefix.len(), *allow));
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
}

/// Per-host robots cache (6h TTL, data-model §6).
#[derive(Debug, Default)]
pub struct RobotsCache {
    entries: HashMap<String, (RobotsRules, Instant)>,
}

impl RobotsCache {
    /// Create an empty cache.
    pub fn new() -> Self {
        RobotsCache::default()
    }

    fn fresh(&self, origin: &str) -> Option<&RobotsRules> {
        self.entries
            .get(origin)
            .filter(|(_, at)| at.elapsed() < ROBOTS_TTL)
            .map(|(rules, _)| rules)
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

async fn resolve_host(host: &str, port: u16) -> Result<Vec<SocketAddr>, FetchError> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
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
    opts: &FetchOptions,
) -> Result<reqwest::Client, FetchError> {
    let pinned: Vec<SocketAddr> = addrs.iter().map(|a| SocketAddr::new(a.ip(), 0)).collect();
    Ok(reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(opts.timeout)
        .user_agent(opts.user_agent.clone())
        .resolve_to_addrs(host, &pinned)
        .no_proxy()
        .build()?)
}

async fn fetch_robots(
    cache: &mut RobotsCache,
    origin: &str,
    host: &str,
    addrs: &[SocketAddr],
    opts: &FetchOptions,
) -> HttpRobots {
    if let Some(rules) = cache.fresh(origin) {
        return HttpRobots::Cached(rules.clone());
    }
    let url = format!("{origin}/robots.txt");
    let rules = match pinned_client(host, addrs, opts) {
        Ok(client) => match client.get(&url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.text().await {
                Ok(text) => RobotsRules::parse(&text, &opts.user_agent),
                Err(_) => RobotsRules::default(),
            },
            _ => RobotsRules::default(),
        },
        Err(_) => RobotsRules::default(),
    };
    cache
        .entries
        .insert(origin.to_string(), (rules.clone(), Instant::now()));
    HttpRobots::Cached(rules)
}

enum HttpRobots {
    Cached(RobotsRules),
}

/// Fetch one URL with SSRF guard, robots, conditional GET, redirect
/// revalidation, and the size guard. Thin wrapper over
/// [`fetch_url_with_cache`] with a throwaway robots cache.
pub async fn fetch_url(url: &str, opts: &FetchOptions) -> Result<FetchOutcome, FetchError> {
    let mut cache = RobotsCache::new();
    fetch_url_with_cache(url, opts, &mut cache).await
}

/// Fetch one URL, reusing `cache` for robots.txt across calls (one fetch
/// per host per job, data-model §6).
pub async fn fetch_url_with_cache(
    url: &str,
    opts: &FetchOptions,
    cache: &mut RobotsCache,
) -> Result<FetchOutcome, FetchError> {
    let mut current =
        reqwest::Url::parse(url).map_err(|e| FetchError::InvalidUrl(format!("{url}: {e}")))?;
    if !matches!(current.scheme(), "http" | "https") {
        return Err(FetchError::InvalidUrl(format!(
            "unsupported scheme in {url}"
        )));
    }

    let mut requests: u64 = 0;
    loop {
        let host = current
            .host_str()
            .ok_or_else(|| FetchError::InvalidUrl(format!("no host in {url}")))?
            .to_string();
        let port = current.port_or_known_default().unwrap_or(80);

        // Resolve-once + SSRF decision for this hop (repeats per redirect).
        let addrs = resolve_host(&host, port).await?;
        let ips: Vec<IpAddr> = addrs.iter().map(|a| a.ip()).collect();
        check_resolved_ips(&host, &ips, opts.allow_private_hosts)?;

        if opts.respect_robots {
            let origin = format!(
                "{}://{}:{}",
                current.scheme(),
                host,
                current.port().unwrap_or(port)
            );
            let (rules, _origin) = {
                let r = fetch_robots(cache, &origin, &host, &addrs, opts).await;
                match r {
                    HttpRobots::Cached(rules) => (rules, origin),
                }
            };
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
        }

        let client = pinned_client(&host, &addrs, opts)?;
        let mut request = client.get(current.clone());
        if let Some(etag) = &opts.if_none_match {
            request = request.header(reqwest::header::IF_NONE_MATCH, etag.clone());
        }
        if let Some(since) = &opts.if_modified_since {
            request = request.header(reqwest::header::IF_MODIFIED_SINCE, since.clone());
        }
        requests += 1;
        let mut resp = request.send().await?;
        let status = resp.status().as_u16();

        if (300..400).contains(&status) && status != 304 {
            if requests > opts.max_redirects as u64 {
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
                snapshot_id: snapshot_id_for(&[]),
                etag,
                last_modified,
                requests,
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
        while let Some(chunk) = resp.chunk().await? {
            if body.len() + chunk.len() > opts.max_bytes {
                return Err(FetchError::TooLarge {
                    limit: opts.max_bytes,
                });
            }
            body.extend_from_slice(&chunk);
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
            requests,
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
            "0.0.0.0",
        ] {
            assert!(is_private_ip(&s.parse().unwrap()), "{s} should be private");
        }
        for s in [
            "93.184.216.34",
            "8.8.8.8",
            "172.32.0.1",
            "2606:4700:4700::1111",
        ] {
            assert!(!is_private_ip(&s.parse().unwrap()), "{s} should be public");
        }
    }

    #[test]
    fn mixed_answers_rejected() {
        let ips: Vec<IpAddr> = vec!["8.8.8.8".parse().unwrap(), "10.0.0.1".parse().unwrap()];
        assert!(matches!(
            check_resolved_ips("example.com", &ips, false),
            Err(FetchError::SsrfBlocked(_))
        ));
        assert!(check_resolved_ips("example.com", &ips, true).is_ok());
        assert!(check_resolved_ips("example.com", &[], true).is_err());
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
}
