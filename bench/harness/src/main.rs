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

fn main() -> ExitCode {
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
    };
    match result {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("nyx-bench: invalid run: {e}");
            ExitCode::from(3)
        }
    }
}
