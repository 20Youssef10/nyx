//! `nyx-bench` library: NyxBench v0 harness (bench/harness).
//!
//! Scope: corpus manifest/rights-ledger validation, fidelity scorer
//! v1, failure taxonomy, results/methodology writers, and the suites
//! `fidelity-replay`, `scrape-smoke`, `crawl100k`, `throughput`,
//! `soak`, `compete` (bench-v0-plan §3–§4; the last four landed in
//! Batch C1, 14 Dec 2026 — see `bench_suites`).

pub mod bench_suites;
pub mod experiment;
pub mod f1suite;
pub mod golden;
pub mod manifest;
pub mod results;
pub mod score;
pub mod session_soak;
pub mod suites;
pub mod taxonomy;

/// Current unix time in seconds (0 on clock failure).
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
