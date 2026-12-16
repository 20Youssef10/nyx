//! Batch 9 regression: a direct-personality CLI crawl must create
//! the datasets entity row (not just dataset_items), so that
//! `nyx dataset ls` lists it and `nyx dataset export` can resolve
//! the name. This is the MCP-vs-CLI experiment's T3 scenario
//! (crawl --dataset → export CSV) as a regression test: before the
//! fix, export failed with "dataset 'expd' not found" because
//! `run_crawl` never ensured the entity (only JobService did).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;

fn page(title: &str, body: &str, links: &[&str]) -> String {
    let anchors: Vec<String> = links
        .iter()
        .map(|h| format!("<a href=\"{h}\">{h}</a>"))
        .collect();
    format!(
        "<html><head><title>{title}</title></head><body><main><h1>{title}</h1><p>{body}</p>{}</main></body></html>",
        anchors.join(" ")
    )
}

fn serve_site() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let clean = path.split('?').next().unwrap_or("/").to_string();
                let body = match clean.as_str() {
                    "/robots.txt" => "User-agent: *\nAllow: /\n".to_string(),
                    "/" => page("Home", "welcome words", &["/a", "/b"]),
                    "/a" => page("Alpha", "alpha body words", &[]),
                    "/b" => page("Beta", "beta body words", &[]),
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
    format!("http://127.0.0.1:{port}")
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("nyx-dsentity-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(db: &PathBuf, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_nyx"))
        .args(args)
        .env("NYX_DB", db)
        .env_remove("NYX_CONFIG")
        .env_remove("NYX_PROFILE")
        .output()
        .expect("spawn nyx");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn direct_crawl_creates_dataset_entity_then_exports() {
    let fixture = serve_site();
    let dir = temp_dir("main");
    let db = dir.join("test.db");
    let csv_path = dir.join("expd.csv");

    // T2 analogue: embedded direct crawl with --dataset.
    let (ok, out, err) = run(
        &db,
        &[
            "crawl",
            &format!("{fixture}/"),
            "--dataset",
            "expd",
            "--max-pages",
            "10",
            "--depth",
            "1",
            "--json",
            "--allow-private-host",
            "127.0.0.1",
            "--allow-private-reason",
            "dataset-entity regression loopback fixture",
        ],
    );
    assert!(ok, "crawl failed: {err} {out}");
    let v: serde_json::Value = serde_json::from_str(out.trim()).expect("crawl json parses");
    assert_eq!(v["dataset_items"], serde_json::json!(3), "crawl: {v}");

    // The entity row must exist: `dataset ls` lists it by name.
    let (ok, out, err) = run(&db, &["dataset", "ls"]);
    assert!(ok, "dataset ls failed: {err}");
    assert!(
        out.contains("expd"),
        "dataset entity missing after direct crawl: {out}"
    );

    // T3 analogue: export by name resolves and writes header+3 rows.
    let (ok, out, err) = run(
        &db,
        &[
            "dataset",
            "export",
            "expd",
            "--fmt",
            "csv",
            "--out",
            csv_path.to_str().expect("utf8 temp path"),
        ],
    );
    assert!(ok, "dataset export failed: {err} {out}");
    let csv = std::fs::read_to_string(&csv_path).expect("csv file written");
    let lines = csv.lines().filter(|l| !l.trim().is_empty()).count();
    assert_eq!(lines, 4, "csv lines (header+3): {csv:?}");
    assert!(csv.contains("127.0.0.1"), "csv urls: {csv:?}");
}
