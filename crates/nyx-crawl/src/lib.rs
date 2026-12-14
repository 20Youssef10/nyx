//! `nyx-crawl` — crawl orchestration core (Phase 1 slice).
//!
//! Implemented here (pure, deterministic, unit-tested):
//! - URL canonicalisation for dedup keys (data-model §6.5: scheme/host
//!   lower-cased, default ports and fragments dropped, tracking
//!   parameters removed; the original URL is preserved on the Page row
//!   by the store, this canonical form is the dedup key only).
//! - SimHash-64 over normalised extracted text (never raw HTML), with
//!   Hamming distance for dedup/monitor thresholds (default > 3 fires).
//! - An in-memory frontier with per-host politeness delays (the durable
//!   frontier in `nyx-store` lands with the Phase 1 store v0; this is the
//!   scheduling core it will persist).
//!
//! The sequential crawl driver lives in [`driver`] (durable frontier
//! in `nyx-store`, fetching via `nyx-fetch`, extraction via
//! `nyx-extract`); the in-memory frontier above remains the scheduling
//! core for the future parallel driver.

pub mod driver;

use std::collections::{HashMap, HashSet, VecDeque};

use url::Url;

/// Tracking query parameters stripped for dedup keys (in addition to any
/// `utm_*` key). Shared with markdown link-cleanup (extraction-spec).
pub const TRACKING_PARAMS: &[&str] = &[
    "fbclid", "gclid", "dclid", "msclkid", "mc_cid", "mc_eid", "igshid", "yclid", "_ga",
];

/// Whether a query key is a tracking parameter (`utm_*` or listed).
pub fn is_tracking_param(key: &str) -> bool {
    key.starts_with("utm_") || TRACKING_PARAMS.contains(&key)
}

/// Canonicalise a URL for dedup/frontier keys. Returns `None` for
/// unparseable input or non-http(s) schemes.
///
/// Rules (data-model §6.5): scheme/host lower-cased (the `url` crate
/// normalises both, and drops default ports), fragment dropped, tracking
/// parameters removed, remaining query pairs sorted by (key, value) so
/// parameter order cannot fork the dedup key. Path is left as parsed
/// (dot-segments normalised by the parser; trailing slash preserved —
/// `/a` and `/a/` are different resources until a server says otherwise).
pub fn canonicalize_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_fragment(None);
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| !is_tracking_param(k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    pairs.sort();
    pairs.dedup();
    url.set_query(None);
    if !pairs.is_empty() {
        url.query_pairs_mut()
            .extend_pairs(pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    }
    Some(url.to_string())
}

/// Normalise extracted text for SimHash input: lowercase, alphanumeric
/// and whitespace only, whitespace collapsed (data-model §6.5: SimHash
/// is computed over normalised extracted text, never raw HTML).
pub fn normalized_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_was_space = true; // trims leading space
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            last_was_space = false;
        } else if !last_was_space {
            out.push(' ');
            last_was_space = true;
        }
    }
    out.trim_end().to_string()
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// SimHash-64 fingerprint of a token multiset (Charikar): each token is
/// FNV-1a hashed; per-bit weighted votes decide the fingerprint bits.
pub fn simhash64(text: &str) -> u64 {
    let mut counts: HashMap<&str, i64> = HashMap::new();
    for token in text.split_whitespace() {
        if token.is_empty() {
            continue;
        }
        *counts.entry(token).or_insert(0) += 1;
    }
    let mut bits = [0i64; 64];
    for (token, weight) in counts {
        let hash = fnv1a64(token.as_bytes());
        for (i, bit) in bits.iter_mut().enumerate() {
            if (hash >> i) & 1 == 1 {
                *bit += weight;
            } else {
                *bit -= weight;
            }
        }
    }
    let mut fingerprint: u64 = 0;
    for (i, value) in bits.iter().enumerate() {
        if *value > 0 {
            fingerprint |= 1u64 << i;
        }
    }
    fingerprint
}

/// SimHash of normalised extracted text (the form monitors/store).
pub fn simhash_of_text(text: &str) -> u64 {
    simhash64(&normalized_text(text))
}

/// Hamming distance between two SimHash fingerprints (monitor change
/// fires when distance > threshold, default 3).
pub fn hamming_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// In-memory politeness-aware frontier. URLs are canonicalised on push;
/// duplicates (by canonical form) are rejected. `pop_ready` returns the
/// oldest queued URL whose host delay has elapsed, so one slow host never
/// blocks other hosts (per-host token buckets govern in the full engine;
/// this is the deterministic core the durable frontier persists).
#[derive(Debug, Clone)]
pub struct Frontier {
    queue: VecDeque<String>,
    seen: HashSet<String>,
    last_fetch_by_host: HashMap<String, i64>,
    delay_floor_by_host: HashMap<String, i64>,
    default_delay_secs: i64,
}

impl Frontier {
    /// Create a frontier with a default per-host delay in seconds.
    pub fn new(default_delay_secs: i64) -> Self {
        Frontier {
            queue: VecDeque::new(),
            seen: HashSet::new(),
            last_fetch_by_host: HashMap::new(),
            delay_floor_by_host: HashMap::new(),
            default_delay_secs,
        }
    }

    /// Raise a host's delay floor (e.g. from robots `Crawl-delay`):
    /// the floor is max(existing, requested), never lowered by robots.
    pub fn raise_host_delay_floor(&mut self, host: &str, delay_secs: i64) {
        let entry = self
            .delay_floor_by_host
            .entry(host.to_lowercase())
            .or_insert(0);
        *entry = (*entry).max(delay_secs);
    }

    /// Canonicalise and enqueue; `true` if newly queued.
    pub fn push(&mut self, url: &str) -> bool {
        let Some(canonical) = canonicalize_url(url) else {
            return false;
        };
        if !self.seen.insert(canonical.clone()) {
            return false;
        }
        self.queue.push_back(canonical);
        true
    }

    /// Number of queued URLs.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// Whether the queue is empty.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    fn host_of(url: &str) -> String {
        Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_lowercase))
            .unwrap_or_default()
    }

    fn ready_at(&self, host: &str) -> i64 {
        let delay = self
            .delay_floor_by_host
            .get(host)
            .copied()
            .unwrap_or(0)
            .max(self.default_delay_secs);
        match self.last_fetch_by_host.get(host) {
            Some(last) => last + delay,
            None => i64::MIN,
        }
    }

    /// Pop the oldest URL whose host is ready at `now_secs`, recording the
    /// fetch time for that host. `None` when nothing is ready yet.
    pub fn pop_ready(&mut self, now_secs: i64) -> Option<String> {
        let idx = self.queue.iter().position(|u| {
            Self::host_of(u).is_empty() || self.ready_at(&Self::host_of(u)) <= now_secs
        })?;
        let url = self.queue.remove(idx)?;
        self.last_fetch_by_host
            .insert(Self::host_of(&url), now_secs);
        Some(url)
    }
}

impl Default for Frontier {
    fn default() -> Self {
        Frontier::new(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalize_applies_spec_rules() {
        assert_eq!(
            canonicalize_url("HTTPS://Example.COM:443/Path?utm_source=x&b=2&a=1#frag").as_deref(),
            Some("https://example.com/Path?a=1&b=2")
        );
        assert_eq!(
            canonicalize_url("http://example.com:80/a?fbclid=zzz"),
            canonicalize_url("http://example.com/a")
        );
        assert_eq!(canonicalize_url("ftp://example.com/a"), None);
        assert_eq!(canonicalize_url("not a url"), None);
        // Non-tracking params preserved (sorted), original case in path kept.
        assert_eq!(
            canonicalize_url("https://example.com/A?z=1&gclid=9").as_deref(),
            Some("https://example.com/A?z=1")
        );
    }

    #[test]
    fn simhash_properties() {
        let base = "the quick brown fox jumps over the lazy dog near the river bank ".repeat(10);
        let same = simhash_of_text(&base);
        assert_eq!(same, simhash_of_text(&base.to_uppercase()));
        assert_eq!(hamming_distance(same, same), 0);
        // One token changed in a 130-token text stays within distance 3.
        let tweaked = format!("{} zebra", base.trim_end());
        let d = hamming_distance(same, simhash_of_text(&tweaked));
        assert!(d <= 3, "one-token change moved distance {d}");
        // Completely different vocabulary diverges.
        let other =
            simhash_of_text("quantum chromodynamics lattice gauge theory renormalization group");
        assert!(hamming_distance(same, other) > 0);
    }

    #[test]
    fn frontier_dedups_and_respects_politeness() {
        let mut f = Frontier::new(10);
        assert!(f.push("https://a.example.com/1?utm_campaign=x"));
        assert!(!f.push("https://a.example.com/1")); // canonical dup
        assert!(f.push("https://a.example.com/2"));
        assert!(f.push("https://b.example.com/1"));

        // t=100: first a.example, then b.example (a's second URL is held).
        assert_eq!(f.pop_ready(100).as_deref(), Some("https://a.example.com/1"));
        assert_eq!(f.pop_ready(100).as_deref(), Some("https://b.example.com/1"));
        assert_eq!(f.pop_ready(100), None);
        assert_eq!(f.pop_ready(109), None);
        assert_eq!(f.pop_ready(110).as_deref(), Some("https://a.example.com/2"));
        assert!(f.is_empty());
    }

    #[test]
    fn frontier_delay_floor_from_robots() {
        let mut f = Frontier::new(1);
        f.raise_host_delay_floor("slow.example.com", 60);
        assert!(f.push("https://slow.example.com/a"));
        assert!(f.push("https://slow.example.com/b"));
        assert!(f.pop_ready(0).is_some());
        assert_eq!(f.pop_ready(30), None);
        assert!(f.pop_ready(60).is_some());
    }
}
