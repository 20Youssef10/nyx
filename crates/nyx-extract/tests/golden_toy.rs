//! Phase 0 golden harness proof (roadmap Phase 0 exit criterion:
//! "golden harness proves byte-determinism on a toy artefact").
//!
//! Input: a committed fixture page. Output: [`nyx_extract::toy_title`]
//! compared byte-for-byte against the committed golden file. Any drift
//! fails unless it lands as a deliberate `pipeline_version` bump plus a
//! reviewed regeneration (testing-and-benchmarks §2). The toy transform
//! is harness plumbing only — Phase 1 replaces it with the real pipeline.

use std::path::PathBuf;

fn repo_file(rel: &str) -> PathBuf {
    // CARGO_MANIFEST_DIR = crates/nyx-extract; repo root is two levels up.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    root.join(rel)
}

#[test]
fn toy_golden_is_byte_deterministic() {
    let input = std::fs::read_to_string(repo_file("bench/corpora/fixture-site/index.html"))
        .expect("fixture index.html must exist");
    let golden = std::fs::read_to_string(repo_file("bench/corpora/golden/toy_title.golden.txt"))
        .expect("golden toy_title.golden.txt must exist");
    let produced = nyx_extract::toy_title(&input);
    assert_eq!(
        produced,
        golden.trim_end_matches('\n'),
        "golden drift (pipeline_version {}): regenerate only via a reviewed bump",
        nyx_extract::PIPELINE_VERSION
    );
    // Determinism: same input bytes → identical output bytes, every run.
    assert_eq!(nyx_extract::toy_title(&input), produced);
}
