//! `nyx-bench` binary: suite dispatch for the NyxBench v0 harness.
//!
//! Exit codes (bench-v0-plan §1.5): 0 = no blocking gate failed,
//! 1 = blocking gate failed, 2 = usage error (clap), 3 = invalid run
//! (corpus validation / IO failure).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "nyx-bench", version, about = "NyxBench v0 harness")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Embedded fidelity replay: manifest pages → extract → score vs goldens.
    Fidelity {
        /// Path to bench/corpora/manifest.json.
        #[arg(long)]
        manifest: PathBuf,
        /// Rights-ledger path (default: sibling of the manifest).
        #[arg(long)]
        ledger: Option<PathBuf>,
        /// Committed baselines.json for the regression gate.
        #[arg(long)]
        baselines: Option<PathBuf>,
        /// Run output directory (results.json/methodology.md/per-page.jsonl).
        #[arg(long)]
        out: PathBuf,
        /// Skip held-out pages (tuning-set only aggregates).
        #[arg(long)]
        exclude_held_out: bool,
    },
    /// 100k crawl completion (+ optional kill-at restart) via the real
    /// `nyx crawl` CLI subprocess against the generated fixture.
    Crawl100k {
        /// Generated-corpus page count (default 100000).
        #[arg(long, default_value_t = 100_000)]
        pages: usize,
        /// Generated-corpus host count (path-segment hosts, default 20).
        #[arg(long, default_value_t = 20)]
        hosts: usize,
        /// SIGKILL the crawl child after this many dataset items, then
        /// restart identically (kill-9 resume proof).
        #[arg(long = "kill-at")]
        kill_at: Option<usize>,
        /// Path to the built `nyx` binary (default: ./target/release/nyx).
        #[arg(long)]
        binary: Option<PathBuf>,
        /// Path to bench/fixture-server/server.py.
        #[arg(long = "server-py", default_value = "bench/fixture-server/server.py")]
        server_py: PathBuf,
        /// Committed fixture100k.expected.json to validate the set hash against.
        #[arg(long)]
        expected: Option<PathBuf>,
        /// Concurrent crawl workers (default 8).
        #[arg(long, default_value_t = 8)]
        workers: usize,
        /// Overall completion deadline in seconds (0 = none; CI job
        /// timeout still bounds the run).
        #[arg(long = "timeout-secs", default_value_t = 0)]
        timeout_secs: u64,
        /// Run output directory.
        #[arg(long)]
        out: PathBuf,
    },
    /// In-process crawl throughput probe (duration-bounded window,
    /// median of reps) over the generated fixture.
    Throughput {
        /// Measured window per rep in seconds (default 60 nightly probe).
        #[arg(long = "duration-secs", default_value_t = 60)]
        duration_secs: u64,
        /// Discarded warmup window per rep in seconds (default 0;
        /// nightly workflow passes 30 per plan §3.3).
        #[arg(long = "warmup-secs", default_value_t = 0)]
        warmup_secs: u64,
        /// Repetitions, each on a fresh temp store (exit: 3 for median-of-3).
        #[arg(long, default_value_t = 1)]
        reps: usize,
        /// Generated-corpus page count (default 100000).
        #[arg(long, default_value_t = 100_000)]
        pages: usize,
        /// Generated-corpus host count (default 20).
        #[arg(long, default_value_t = 20)]
        hosts: usize,
        /// Concurrent crawl workers (default 8).
        #[arg(long, default_value_t = 8)]
        workers: usize,
        /// Exit mode: median below 40 pps is a blocking failure
        /// (default is the warning-tier nightly probe).
        #[arg(long = "exit-mode")]
        exit_mode: bool,
        /// Path to bench/fixture-server/server.py.
        #[arg(long = "server-py", default_value = "bench/fixture-server/server.py")]
        server_py: PathBuf,
        /// Run output directory.
        #[arg(long)]
        out: PathBuf,
    },
    /// Repeated crawl-lite soak with RSS sampling (dispatch-only;
    /// leak verdict per published SOAK_* constants).
    Soak {
        /// Total duration in seconds (default 3600).
        #[arg(long = "duration-secs", default_value_t = 3600)]
        duration_secs: u64,
        /// Generated-corpus page count (default 2000).
        #[arg(long, default_value_t = 2_000)]
        pages: usize,
        /// Generated-corpus host count (default 20).
        #[arg(long, default_value_t = 20)]
        hosts: usize,
        /// Path to bench/fixture-server/server.py.
        #[arg(long = "server-py", default_value = "bench/fixture-server/server.py")]
        server_py: PathBuf,
        /// Run output directory.
        #[arg(long)]
        out: PathBuf,
    },
    /// Paired Nyx-vs-competitor comparison over a competitor JSONL
    /// (`{url, markdown, error}` per line) with the shared scorer.
    Compete {
        /// Competitor JSONL produced by bench/competitors/crawl4ai_run.py.
        #[arg(long = "competitor-jsonl")]
        competitor_jsonl: PathBuf,
        /// Path to bench/corpora/manifest.json.
        #[arg(long)]
        manifest: PathBuf,
        /// Rights-ledger path (default: sibling of the manifest).
        #[arg(long)]
        ledger: Option<PathBuf>,
        /// Fixture server base URL (e.g. http://127.0.0.1:PORT).
        #[arg(long)]
        base: String,
        /// Run output directory.
        #[arg(long)]
        out: PathBuf,
    },
    /// MCP-vs-CLI agent experiment (Batch 9; measurement only).
    AgentExperiment {
        /// Path to the built `nyx` binary (default: $NYX_BIN or
        /// ./target/release/nyx).
        #[arg(long)]
        binary: Option<PathBuf>,
        /// Output directory for experiment.json/methodology.md.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Peak-RSS profile of the DOM extraction pipeline per page-size
    /// class (Spike S5; child-process-per-size, median of reps).
    ExtractMemory {
        /// Repetitions per size class (default 3, median).
        #[arg(long, default_value_t = 3)]
        reps: usize,
        /// Run output directory.
        #[arg(long)]
        out: PathBuf,
    },
    /// Internal worker for `extract-memory` (hidden): extract one
    /// generated document of `--size-bytes` and report peak RSS.
    #[command(name = "extract-memory-worker", hide = true)]
    ExtractMemoryWorker {
        /// Target document size in bytes.
        #[arg(long = "size-bytes")]
        size_bytes: usize,
    },
    /// Frozen 60-target deterministic extraction F1 suite
    /// (Phase 3 Batch 3, exit criterion 1 machinery).
    F1Suite {
        /// Suite root directory holding targets.json (default:
        /// bench/corpora/f1-suite in this checkout).
        #[arg(long)]
        suite: Option<PathBuf>,
        /// Run output directory (scores.json/methodology.md).
        #[arg(long)]
        out: PathBuf,
    },
    /// Phase 3 Batch 6 segmented session soak: real SessionService +
    /// ChromiumDriverFactory stack, sampled every 10s, cumulative
    /// counters carried between segment artefacts (fresh process +
    /// fresh temp DB per segment; never an uninterrupted 24h process).
    SessionSoak {
        /// Segment workload duration in seconds.
        #[arg(long = "duration-secs", default_value_t = 14_400)]
        duration_secs: u64,
        /// Segment index (0-based) in the segmented campaign.
        #[arg(long = "segment-index", default_value_t = 0)]
        segment_index: u32,
        /// Concurrent session-recycling workers (default 4).
        #[arg(long, default_value_t = 4)]
        workers: usize,
        /// Crash+recover once per N completed cycles per worker.
        #[arg(long = "crash-every-cycles", default_value_t = 100)]
        crash_every_cycles: u64,
        /// Screenshot once per N cycles per worker.
        #[arg(long = "screenshot-every-cycles", default_value_t = 25)]
        screenshot_every_cycles: u64,
        /// Path to bench/fixture-server/server.py.
        #[arg(long = "server-py", default_value = "bench/fixture-server/server.py")]
        server_py: PathBuf,
        /// Chromium executable (default $NYX_CHROMIUM_PATH / detection).
        #[arg(long)]
        chromium: Option<PathBuf>,
        /// Prior segment state JSON (cumulative counters).
        #[arg(long = "prior-state")]
        prior_state: Option<PathBuf>,
        /// Write cumulative state JSON here (segment artefact carry).
        #[arg(long = "state-out")]
        state_out: PathBuf,
        /// Run output directory.
        #[arg(long)]
        out: PathBuf,
    },
    /// Phase 3 Batch 6 golden determinism replay across exact pinned
    /// Chromium versions (snapshot hash equality + downstream
    /// byte equality; screenshot hashes diagnostic-only).
    GoldenReplay {
        /// Browser entries `label=/path/to/chrome` (repeatable, ≥2).
        #[arg(long = "browser")]
        browsers: Vec<String>,
        /// F1 suite root (default bench/corpora/f1-suite).
        #[arg(long = "suite-dir", default_value = "bench/corpora/f1-suite")]
        suite_dir: PathBuf,
        /// Fixture-site root (default bench/corpora/fixture-site).
        #[arg(long = "fixture-site", default_value = "bench/corpora/fixture-site")]
        fixture_site: PathBuf,
        /// Run output directory.
        #[arg(long)]
        out: PathBuf,
    },
    /// CLI scrape smoke against a running fixture server.
    ScrapeSmoke {
        /// Fixture server base URL (e.g. http://127.0.0.1:PORT).
        #[arg(long)]
        base: String,
        /// Path to bench/corpora/manifest.json.
        #[arg(long)]
        manifest: PathBuf,
        /// Rights-ledger path (default: sibling of the manifest).
        #[arg(long)]
        ledger: Option<PathBuf>,
        /// Run output directory.
        #[arg(long)]
        out: PathBuf,
        /// Path to the built `nyx` binary (default: ./target/release/nyx).
        #[arg(long)]
        binary: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let result: Result<i32, String> = match cli.cmd {
        Cmd::Fidelity {
            manifest,
            ledger,
            baselines,
            out,
            exclude_held_out,
        } => nyx_bench::suites::run_fidelity(
            &manifest,
            ledger.as_deref(),
            baselines.as_deref(),
            &out,
            exclude_held_out,
        ),
        Cmd::F1Suite { suite, out } => {
            let suite = suite.unwrap_or_else(nyx_bench::f1suite::default_suite_root);
            nyx_bench::f1suite::run_f1_suite(&suite, &out)
        }
        Cmd::SessionSoak {
            duration_secs,
            segment_index,
            workers,
            crash_every_cycles,
            screenshot_every_cycles,
            server_py,
            chromium,
            prior_state,
            state_out,
            out,
        } => {
            nyx_bench::session_soak::run_session_soak(&nyx_bench::session_soak::SessionSoakParams {
                duration_secs,
                segment_index,
                workers,
                crash_every_cycles,
                screenshot_every_cycles,
                server_py,
                chromium,
                prior_state,
                state_out,
                out,
            })
            .await
        }
        Cmd::GoldenReplay {
            browsers,
            suite_dir,
            fixture_site,
            out,
        } => {
            let parsed: Result<Vec<_>, String> = browsers
                .iter()
                .map(|arg| nyx_bench::golden::parse_browser_arg(arg))
                .collect();
            match parsed {
                Ok(parsed) => {
                    nyx_bench::golden::run_golden_replay(&nyx_bench::golden::GoldenReplayParams {
                        browsers: parsed,
                        suite_dir,
                        fixture_site,
                        out,
                    })
                    .await
                }
                Err(e) => Err(e),
            }
        }
        Cmd::ScrapeSmoke {
            base,
            manifest,
            ledger,
            out,
            binary,
        } => {
            let binary = binary.unwrap_or_else(|| PathBuf::from("target/release/nyx"));
            nyx_bench::suites::run_scrape_smoke(&base, &manifest, ledger.as_deref(), &binary, &out)
        }
        Cmd::Crawl100k {
            pages,
            hosts,
            kill_at,
            binary,
            server_py,
            expected,
            workers,
            timeout_secs,
            out,
        } => {
            let binary = binary.unwrap_or_else(|| PathBuf::from("target/release/nyx"));
            nyx_bench::bench_suites::run_crawl100k(&nyx_bench::bench_suites::Crawl100kParams {
                pages,
                hosts,
                kill_at,
                binary,
                server_py,
                expected,
                out,
                workers,
                timeout_secs,
            })
            .await
        }
        Cmd::Throughput {
            duration_secs,
            warmup_secs,
            reps,
            pages,
            hosts,
            workers,
            exit_mode,
            server_py,
            out,
        } => {
            nyx_bench::bench_suites::run_throughput(&nyx_bench::bench_suites::ThroughputParams {
                duration_secs,
                warmup_secs,
                reps,
                pages,
                hosts,
                workers,
                exit_mode,
                server_py,
                out,
            })
            .await
        }
        Cmd::Soak {
            duration_secs,
            pages,
            hosts,
            server_py,
            out,
        } => {
            nyx_bench::bench_suites::run_soak(&nyx_bench::bench_suites::SoakParams {
                duration_secs,
                pages,
                hosts,
                server_py,
                out,
            })
            .await
        }
        Cmd::AgentExperiment { binary, out } => {
            let binary = binary
                .or_else(|| std::env::var_os("NYX_BIN").map(PathBuf::from))
                .unwrap_or_else(|| PathBuf::from("target/release/nyx"));
            nyx_bench::experiment::run_agent_experiment(
                nyx_bench::experiment::AgentExperimentParams { binary, out },
            )
            .await
        }
        Cmd::ExtractMemory { reps, out } => nyx_bench::bench_suites::run_extract_memory(
            &nyx_bench::bench_suites::ExtractMemoryParams { reps, out },
        ),
        Cmd::ExtractMemoryWorker { size_bytes } => {
            nyx_bench::bench_suites::run_extract_memory_worker(size_bytes)
        }
        Cmd::Compete {
            competitor_jsonl,
            manifest,
            ledger,
            base,
            out,
        } => {
            nyx_bench::bench_suites::run_compete(&nyx_bench::bench_suites::CompeteParams {
                competitor_jsonl,
                manifest,
                ledger,
                base,
                out,
            })
            .await
        }
    };
    match result {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("nyx-bench: invalid run: {e}");
            ExitCode::from(3)
        }
    }
}
