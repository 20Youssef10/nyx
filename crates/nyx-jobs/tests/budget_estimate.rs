//! Phase 3 Batch 0 R2: server-side budget-estimate derivation.
//!
//! The estimate is derived from the submitted spec (seeds, depth/page
//! caps, engine defaults), FLOORED at spec-implied minimum work and
//! CEILINGED at the spec's hard caps — a principal-declared
//! `max_pages` alone never prices a job again.

use nyx_jobs::estimate_from_spec;
use serde_json::json;

#[test]
fn declared_low_cannot_under_reserve_below_seed_floor() {
    // 3 distinct seeds, declared max_pages 1: the floor (seeds) wins.
    let spec = json!({
        "seeds": ["https://e/1", "https://e/2", "https://e/3"],
        "max_pages": 1,
        "depth": 1,
    });
    assert_eq!(estimate_from_spec("crawl", &spec), (3, 3));
}

#[test]
fn declared_low_nested_spec_is_unwrapped() {
    // Serialised StartCrawl wrapper: the nested CrawlSpec prices the job.
    let spec = json!({
        "spec": {
            "seeds": ["https://e/1", "https://e/2"],
            "max_pages": 1,
            "depth": 0,
        }
    });
    assert_eq!(estimate_from_spec("crawl", &spec), (2, 2));
}

#[test]
fn declared_high_clipped_at_depth_zero_ceiling() {
    // depth 0 can only ever fetch the seeds, however high max_pages is.
    let spec = json!({
        "seeds": ["https://e/only"],
        "max_pages": 500,
        "depth": 0,
    });
    assert_eq!(estimate_from_spec("crawl", &spec), (1, 1));
}

#[test]
fn absent_caps_use_engine_defaults() {
    // Engine arithmetic: max_pages absent -> 100, depth absent -> 3.
    let spec = json!({ "seeds": ["https://e/1", "https://e/2"] });
    assert_eq!(estimate_from_spec("crawl", &spec), (100, 100));
    // depth absent but max_pages present: cap is the declared value.
    let spec = json!({ "seeds": ["https://e/1"], "max_pages": 7 });
    assert_eq!(estimate_from_spec("crawl", &spec), (7, 7));
}

#[test]
fn declared_zero_is_unbounded_engine_side() {
    let spec = json!({
        "seeds": ["https://e/1"],
        "max_pages": 0,
        "depth": 2,
    });
    assert_eq!(
        estimate_from_spec("crawl", &spec),
        (i64::MAX / 4, i64::MAX / 4)
    );
    // …but depth 0 still ceilings at the seeds.
    let spec = json!({
        "seeds": ["https://e/1", "https://e/2"],
        "max_pages": 0,
        "depth": 0,
    });
    assert_eq!(estimate_from_spec("crawl", &spec), (2, 2));
}

#[test]
fn duplicate_seeds_count_once_for_the_floor() {
    let spec = json!({
        "seeds": ["https://e/a", "https://e/a", "https://e/b", ""],
        "max_pages": 1,
        "depth": 1,
    });
    assert_eq!(estimate_from_spec("crawl", &spec), (2, 2));
}

#[test]
fn batch_ops_price_the_url_list_not_declared_max_pages() {
    // Engine sets max_pages = urls.len() for batch ops; a declared
    // max_pages is meaningless there (neither floor nor ceiling).
    let spec = json!({
        "urls": ["https://e/1", "https://e/2", "https://e/3"],
        "max_pages": 999,
    });
    assert_eq!(estimate_from_spec("scrape.batch", &spec), (3, 3));
    assert_eq!(estimate_from_spec("extract.batch", &spec), (3, 3));
    // Empty/missing lists keep the historical 1-unit minimum hold.
    assert_eq!(estimate_from_spec("scrape.batch", &json!({})), (1, 1));
}

#[test]
fn other_ops_keep_single_unit_estimate() {
    assert_eq!(estimate_from_spec("dataset.export", &json!({})), (1, 1));
    assert_eq!(estimate_from_spec("monitor.run", &json!({})), (1, 1));
}
