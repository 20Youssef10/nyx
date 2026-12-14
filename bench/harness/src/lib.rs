//! `nyx-bench` library: NyxBench v0 harness (bench/harness).
//!
//! Slice 1 scope (bench-v0-plan §4.1 + Batch 2 brief): corpus
//! manifest/rights-ledger validation, fidelity scorer v1, failure
//! taxonomy, results/methodology writers, and the `fidelity-replay` +
//! `scrape-smoke` suites. Throughput/crawl/soak/competitor suites are
//! later slices (§4.4 of the plan) and deliberately absent.

pub mod bench_suites;
pub mod manifest;
pub mod results;
pub mod score;
pub mod suites;
pub mod taxonomy;

/// Current unix time in seconds (0 on clock failure).
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
