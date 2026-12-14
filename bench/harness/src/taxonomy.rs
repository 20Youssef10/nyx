//! Failure taxonomy (bench-v0-plan §1.5): execution outcomes are
//! classified deterministically before any scoring.

use nyx_fetch::FetchError;

/// Per-page outcome classification stamped into every results file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Taxonomy {
    /// Scored at or above the quality threshold.
    Ok,
    /// Scored, but composite below 0.90 (quality outcome, not an
    /// execution failure).
    ScoreBelowThreshold,
    /// Transport/DNS failure during fetch.
    Network,
    /// robots.txt disallows the path.
    RobotsBlock,
    /// Auth wall / target-side block (fixture expectation).
    TargetBlock,
    /// Page needs rendering; HTTP slice honestly reports it.
    RenderRequired,
    /// Fetch succeeded, extraction empty against a non-empty golden.
    ParseFailure,
    /// Overall fetch deadline expired.
    Timeout,
    /// SSRF guard rejected the target.
    SsrfBlocked,
    /// HTTP error status (≥400) not otherwise classified.
    HttpError,
    /// Response exceeded the size guard.
    TooLarge,
    /// Redirect chain exceeded the budget.
    TooManyRedirects,
    /// URL does not parse / unsupported scheme.
    InvalidUrl,
    /// Bench-side failure (corpus mismatch, harness bug): invalid run.
    HarnessError,
}

impl Taxonomy {
    /// Stable string key used in `results.json` / `per-page.jsonl`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Taxonomy::Ok => "ok",
            Taxonomy::ScoreBelowThreshold => "score_below_threshold",
            Taxonomy::Network => "network",
            Taxonomy::RobotsBlock => "robots_block",
            Taxonomy::TargetBlock => "target_block",
            Taxonomy::RenderRequired => "render_required",
            Taxonomy::ParseFailure => "parse_failure",
            Taxonomy::Timeout => "timeout",
            Taxonomy::SsrfBlocked => "ssrf_blocked",
            Taxonomy::HttpError => "http_error",
            Taxonomy::TooLarge => "too_large",
            Taxonomy::TooManyRedirects => "too_many_redirects",
            Taxonomy::InvalidUrl => "invalid_url",
            Taxonomy::HarnessError => "harness_error",
        }
    }

    /// Map a fetch-layer execution failure (precedence per §1.5).
    pub fn from_fetch_error(error: &FetchError) -> Self {
        match error {
            FetchError::InvalidUrl(_) => Taxonomy::InvalidUrl,
            FetchError::SsrfBlocked(_) => Taxonomy::SsrfBlocked,
            FetchError::RobotsDisallowed(_) => Taxonomy::RobotsBlock,
            FetchError::Timeout => Taxonomy::Timeout,
            FetchError::TooLarge { .. } => Taxonomy::TooLarge,
            FetchError::TooManyRedirects => Taxonomy::TooManyRedirects,
            FetchError::Http(_) => Taxonomy::Network,
        }
    }

    /// Map a store `pages.error_kind` / driver failure kind
    /// (`timeout`, `transport`, `http_503`, …) to the taxonomy.
    pub fn from_error_kind(kind: &str) -> Self {
        match kind {
            "timeout" => Taxonomy::Timeout,
            "transport" | "network" => Taxonomy::Network,
            "ssrf_blocked" => Taxonomy::SsrfBlocked,
            "robots_disallowed" | "robots_block" => Taxonomy::RobotsBlock,
            "too_large" => Taxonomy::TooLarge,
            "too_many_redirects" => Taxonomy::TooManyRedirects,
            "invalid_url" => Taxonomy::InvalidUrl,
            _ if kind.starts_with("http_") => Taxonomy::HttpError,
            _ => Taxonomy::HttpError,
        }
    }

    /// Map an api-spec §8 code (as printed by the CLI in `[code]`
    /// brackets on failure) to the taxonomy.
    pub fn from_scrape_code(code: &str) -> Self {
        match code {
            "ssrf_blocked" => Taxonomy::SsrfBlocked,
            "robots_disallow" => Taxonomy::RobotsBlock,
            "timeout" => Taxonomy::Timeout,
            "too_large" => Taxonomy::TooLarge,
            "too_many_redirects" => Taxonomy::TooManyRedirects,
            "invalid_url" => Taxonomy::InvalidUrl,
            _ => Taxonomy::HttpError,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_errors_map_to_taxonomy() {
        assert_eq!(
            Taxonomy::from_fetch_error(&FetchError::InvalidUrl("x".into())),
            Taxonomy::InvalidUrl
        );
        assert_eq!(
            Taxonomy::from_fetch_error(&FetchError::SsrfBlocked("x".into())),
            Taxonomy::SsrfBlocked
        );
        assert_eq!(
            Taxonomy::from_fetch_error(&FetchError::RobotsDisallowed("/x".into())),
            Taxonomy::RobotsBlock
        );
        assert_eq!(
            Taxonomy::from_fetch_error(&FetchError::Timeout),
            Taxonomy::Timeout
        );
        assert_eq!(
            Taxonomy::from_fetch_error(&FetchError::TooLarge { limit: 1 }),
            Taxonomy::TooLarge
        );
        assert_eq!(
            Taxonomy::from_fetch_error(&FetchError::TooManyRedirects),
            Taxonomy::TooManyRedirects
        );
        assert_eq!(
            Taxonomy::from_fetch_error(&FetchError::Http("dns".into())),
            Taxonomy::Network
        );
        assert_eq!(
            Taxonomy::from_scrape_code("ssrf_blocked"),
            Taxonomy::SsrfBlocked
        );
        assert_eq!(
            Taxonomy::from_scrape_code("robots_disallow"),
            Taxonomy::RobotsBlock
        );
        assert_eq!(Taxonomy::from_scrape_code("timeout"), Taxonomy::Timeout);
    }
}
