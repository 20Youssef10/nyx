//! Driver integration tests (Phase 1 batch 1): loopback fixture site
//! crawled through the durable frontier. Proves stop-at-max_pages,
//! resume-across-invocations with zero refetch, canonical dedup,
//! depth limiting, robots-disallowed terminality, and include/exclude
//! scope. No live network: the only host contacted is 127.0.0.1 under
//! an explicit test-only `PrivateHostGrant`.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use nyx_crawl::driver::{run_crawl, CrawlConfig};
use nyx_fetch::{FetchOptions, PrivateHostGrant};
use nyx_store::Store;

type Hits = Arc<Mutex<HashMap<String, i64>>>;

fn page(title: &str, links: &[&str]) -> String {
    let anchors: Vec<String> = links
        .iter()
        .map(|href| format!("<a href=\"{href}\">{href}</a>"))
        .collect();
    format!(
        "<html><head><title>{title}</title></head><body><main><h1>{title}</h1>\
         <p>Body text for {title} with enough words to extract.</p>{}</main></body></html>",
        anchors.join(" ")
    )
}

/// Loopback fixture site; returns (base_url, per-path hit counts).
/// `/` links to /a (twice, once with a tracking param), /b and /deep;
/// /deep links onward to /deeper.
fn serve_site(robots: &'static str) -> (String, Hits) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits: Hits = Arc::new(Mutex::new(HashMap::new()));
    let hits_thread = Arc::clone(&hits);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let hits = Arc::clone(&hits_thread);
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let clean = path.split('?').next().unwrap_or("/").to_string();
                *hits.lock().unwrap().entry(clean.clone()).or_insert(0) += 1;
                let body = match clean.as_str() {
                    "/robots.txt" => robots.to_string(),
                    "/" => page("Home", &["/a", "/a?utm_source=x", "/b", "/deep"]),
                    "/a" => page("Page A", &[]),
                    "/b" => page("Page B", &[]),
                    "/deep" => page("Deep", &["/deeper"]),
                    "/deeper" => page("Deeper", &[]),
                    "/blocked" => page("Blocked", &[]),
                    _ => "not found".to_string(),
                };
                let status = if body == "not found" { 404 } else { 200 };
                let response = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    (format!("http://127.0.0.1:{port}"), hits)
}

fn hit(hits: &Hits, path: &str) -> i64 {
    hits.lock().unwrap().get(path).copied().unwrap_or(0)
}

fn temp_db(tag: &str) -> PathBuf {
    // Unique directory per test: the blob store lives at
    // <db_dir>/blobs, so parallel tests must not share a db_dir.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("nyx-crawl-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup_db(path: &Path) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn test_cfg(max_pages: usize, max_depth: usize) -> CrawlConfig {
    CrawlConfig {
        max_pages,
        max_depth,
        politeness_delay_secs: 0,
        // Batch 1 cases stay sequential/deterministic; parallel tests
        // override workers explicitly.
        workers: 1,
        fetch: FetchOptions {
            private_grants: vec![PrivateHostGrant {
                hosts: vec!["127.0.0.1".to_string()],
                reason: "loopback driver fixture".to_string(),
            }],
            ..FetchOptions::default()
        },
        ..CrawlConfig::default()
    }
}

#[tokio::test]
async fn resume_dedup_and_depth_across_invocations() {
    let db = temp_db("resume");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    let (base, hits) = serve_site("User-agent: *\nAllow: /\n");
    let seeds = vec![format!("{base}/")];

    // Invocation 1: stop at max_pages=2 (home + /a), frontier remains.
    let s1 = run_crawl(&store, "job1", &seeds, &test_cfg(2, 1), "driver-a")
        .await
        .unwrap();
    assert_eq!(s1.pages_done, 2);
    assert_eq!(s1.pages_failed, 0);
    // seed + /a + /b + /deep (tracking-param dup of /a collapses).
    assert_eq!(s1.urls_enqueued, 4);
    assert_eq!(hit(&hits, "/"), 1);
    assert_eq!(hit(&hits, "/a"), 1);
    assert_eq!(hit(&hits, "/b"), 0);
    assert_eq!(hit(&hits, "/deep"), 0);
    let counts = store.frontier_counts("job1").await.unwrap();
    assert_eq!((counts.done, counts.queued, counts.failed), (2, 2, 0));

    // Invocation 2 (resume): fetches only the remaining pages; the
    // depth-2 link /deeper beyond max_depth=1 is never enqueued.
    let s2 = run_crawl(&store, "job1", &seeds, &test_cfg(10, 1), "driver-a")
        .await
        .unwrap();
    assert_eq!(s2.pages_done, 2);
    assert_eq!(s2.urls_enqueued, 0);
    for path in ["/", "/a", "/b", "/deep"] {
        assert_eq!(hit(&hits, path), 1, "{path} fetched exactly once");
    }
    assert_eq!(hit(&hits, "/deeper"), 0);

    // Invocation 3: everything done — zero fetches, zero enqueues.
    let s3 = run_crawl(&store, "job1", &seeds, &test_cfg(10, 1), "driver-a")
        .await
        .unwrap();
    assert_eq!(
        (s3.pages_done, s3.pages_failed, s3.urls_enqueued),
        (0, 0, 0)
    );
    for path in ["/", "/a", "/b", "/deep"] {
        assert_eq!(hit(&hits, path), 1, "{path} refetched on third run");
    }

    // Durable rows agree with the stats.
    let counts = store.frontier_counts("job1").await.unwrap();
    assert_eq!((counts.done, counts.queued, counts.failed), (4, 0, 0));
    let pages: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pages WHERE job_id = 'job1'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(pages, 4);
    let snapshots: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM snapshots")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(snapshots, 4);
    let events: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM job_events WHERE job_id = 'job1' AND kind = 'page'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(events, 4);
    assert_eq!(store.integrity_check().await.unwrap(), "ok");
    cleanup_db(&db);
}

#[tokio::test]
async fn robots_disallowed_is_terminal_not_retried() {
    let db = temp_db("robots");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    let (base, hits) = serve_site("User-agent: *\nDisallow: /blocked\n");
    let seeds = vec![format!("{base}/blocked")];

    let s1 = run_crawl(&store, "jobr", &seeds, &test_cfg(10, 3), "driver-a")
        .await
        .unwrap();
    assert_eq!((s1.pages_done, s1.pages_failed), (0, 1));
    assert_eq!(
        hit(&hits, "/blocked"),
        0,
        "disallowed page must not be fetched"
    );
    let counts = store.frontier_counts("jobr").await.unwrap();
    assert_eq!((counts.failed, counts.queued), (1, 0));

    // Second invocation: terminal failure is not retried.
    let s2 = run_crawl(&store, "jobr", &seeds, &test_cfg(10, 3), "driver-a")
        .await
        .unwrap();
    assert_eq!((s2.pages_done, s2.pages_failed), (0, 0));
    assert_eq!(hit(&hits, "/blocked"), 0);
    cleanup_db(&db);
}

#[tokio::test]
async fn exclude_glob_prunes_links() {
    let db = temp_db("exclude");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    let (base, hits) = serve_site("User-agent: *\nAllow: /\n");
    let seeds = vec![format!("{base}/")];
    let mut cfg = test_cfg(10, 1);
    cfg.exclude = vec!["/b".to_string()];

    let s = run_crawl(&store, "jobx", &seeds, &cfg, "driver-a")
        .await
        .unwrap();
    assert_eq!(s.pages_done, 3, "/, /a, /deep (not /b)");
    assert_eq!(hit(&hits, "/b"), 0);
    assert_eq!(hit(&hits, "/a"), 1);
    assert_eq!(hit(&hits, "/deep"), 1);
    cleanup_db(&db);
}

// --- Batch B: parallel driver ---------------------------------------------

/// Generated graph fixture: home + `/p/<i>` for i in 0..n, each page
/// linking to i+1 and i+2 (plus a tracking-param dup of i+1).
/// Total crawlable pages = n + 1 (home).
fn serve_graph(n: usize) -> (String, Hits) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits: Hits = Arc::new(Mutex::new(HashMap::new()));
    let hits_thread = Arc::clone(&hits);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let hits = Arc::clone(&hits_thread);
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                let req_n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..req_n]).into_owned();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let clean = path.split('?').next().unwrap_or("/").to_string();
                *hits.lock().unwrap().entry(clean.clone()).or_insert(0) += 1;
                let (status, body) = if clean == "/robots.txt" {
                    (200, "User-agent: *\nAllow: /\n".to_string())
                } else if clean == "/" {
                    (200, page("Graph Home", &["/p/0"]))
                } else if let Some(i) = clean
                    .strip_prefix("/p/")
                    .and_then(|s| s.parse::<usize>().ok())
                {
                    if i >= n {
                        (404, "not found".to_string())
                    } else {
                        let mut links: Vec<String> = Vec::new();
                        if i + 1 < n {
                            links.push(format!("/p/{}", i + 1));
                            links.push(format!("/p/{}?utm_source=x", i + 1));
                        }
                        if i + 2 < n {
                            links.push(format!("/p/{}", i + 2));
                        }
                        let refs: Vec<&str> = links.iter().map(String::as_str).collect();
                        (200, page(&format!("Graph Page {i}"), &refs))
                    }
                } else {
                    (404, "not found".to_string())
                };
                let response = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    (format!("http://127.0.0.1:{port}"), hits)
}

const GRAPH_PAGES: usize = 29; // + home = 30 crawlable pages

#[tokio::test]
async fn parallel_exactly_once_and_dataset() {
    let db = temp_db("parallel");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    let (base, hits) = serve_graph(GRAPH_PAGES);
    let seeds = vec![format!("{base}/")];
    let mut cfg = test_cfg(100, 100);
    cfg.workers = 4;
    cfg.dataset = Some("parallel-ds".to_string());

    let s1 = run_crawl(&store, "jobp", &seeds, &cfg, "driver-a")
        .await
        .unwrap();
    assert_eq!(s1.pages_done, GRAPH_PAGES + 1);
    assert_eq!(s1.pages_failed, 0);
    assert_eq!(s1.dataset_items, GRAPH_PAGES + 1);
    assert_eq!(hit(&hits, "/"), 1);
    for i in 0..GRAPH_PAGES {
        assert_eq!(
            hit(&hits, &format!("/p/{i}")),
            1,
            "/p/{i} fetched exactly once"
        );
    }
    let pages: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pages WHERE job_id = 'jobp'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(pages, (GRAPH_PAGES + 1) as i64);
    let snapshots: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM snapshots")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(snapshots, (GRAPH_PAGES + 1) as i64);
    let items: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM dataset_items WHERE job_id = 'jobp' AND dataset = 'parallel-ds'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(items, (GRAPH_PAGES + 1) as i64);

    // Second invocation: no refetch (all done), no new dataset items.
    let s2 = run_crawl(&store, "jobp", &seeds, &cfg, "driver-a")
        .await
        .unwrap();
    assert_eq!((s2.pages_done, s2.dataset_items), (0, 0));
    for i in 0..GRAPH_PAGES {
        assert_eq!(hit(&hits, &format!("/p/{i}")), 1, "/p/{i} refetched");
    }
    assert_eq!(store.integrity_check().await.unwrap(), "ok");
    cleanup_db(&db);
}

#[tokio::test]
async fn parallel_resume_completes_exactly_once() {
    let db = temp_db("parresume");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    let (base, hits) = serve_graph(GRAPH_PAGES);
    let seeds = vec![format!("{base}/")];

    let mut cfg1 = test_cfg(10, 100);
    cfg1.workers = 4;
    let s1 = run_crawl(&store, "jobr", &seeds, &cfg1, "driver-a")
        .await
        .unwrap();
    // Workers stop at the done gate; a few in-flight completions may
    // overshoot max_pages by less than the worker count.
    assert!(
        s1.pages_done >= 10 && s1.pages_done < GRAPH_PAGES + 1,
        "partial run done={}",
        s1.pages_done
    );

    let mut cfg2 = test_cfg(100, 100);
    cfg2.workers = 4;
    let s2 = run_crawl(&store, "jobr", &seeds, &cfg2, "driver-a")
        .await
        .unwrap();
    let dbg_counts = store.frontier_counts("jobr").await.unwrap();
    let dbg_hits: i64 = (0..GRAPH_PAGES)
        .map(|i| hit(&hits, &format!("/p/{i}")))
        .sum();
    assert_eq!(
        s1.pages_done + s2.pages_done,
        GRAPH_PAGES + 1,
        "s1={} s2={} counts_done={} queued={} fetching={} failed={} graph_hits={}",
        s1.pages_done,
        s2.pages_done,
        dbg_counts.done,
        dbg_counts.queued,
        dbg_counts.fetching,
        dbg_counts.failed,
        dbg_hits
    );
    assert_eq!(hit(&hits, "/"), 1);
    for i in 0..GRAPH_PAGES {
        assert_eq!(
            hit(&hits, &format!("/p/{i}")),
            1,
            "/p/{i} fetched exactly once across resume"
        );
    }
    let counts = store.frontier_counts("jobr").await.unwrap();
    assert_eq!(
        (counts.done, counts.queued, counts.fetching),
        ((GRAPH_PAGES + 1) as i64, 0, 0)
    );
    cleanup_db(&db);
}

#[tokio::test]
async fn politeness_delay_spaces_same_host_fetches() {
    let db = temp_db("polite");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    let (base, hits) = serve_site("User-agent: *\nAllow: /\n");
    let seeds = vec![format!("{base}/")];
    let mut cfg = test_cfg(10, 1);
    cfg.politeness_delay_secs = 1;

    let started = std::time::Instant::now();
    let s = run_crawl(&store, "jobpol", &seeds, &cfg, "driver-a")
        .await
        .unwrap();
    let elapsed = started.elapsed();
    assert_eq!(s.pages_done, 4, "/, /a, /b, /deep");
    // 4 same-host fetches at 1s spacing (fetch-start reservations):
    // >= ~3s expected; assert a loose >=1.8s bound for runner jitter
    // and whole-second reservation rounding.
    assert!(
        elapsed >= std::time::Duration::from_millis(1800),
        "politeness spacing too tight: {elapsed:?}"
    );
    assert_eq!(hit(&hits, "/a"), 1);
    cleanup_db(&db);
}
