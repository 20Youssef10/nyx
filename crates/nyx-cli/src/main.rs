//! The `nyx` binary: one executable, three personalities (architecture §1).
//!
//! Phase 0 / Spike S2 scope: the CLI is the hand-written clap projection
//! of the `nyx-iface` operation set (architecture §6.3). Phase 1: `scrape`
//! runs the real embedded engine (fetch + extract via `nyx_cli` library);
//! the remaining engine commands still print the exact `nyx-iface`
//! request they *would* submit and say so plainly. `serve` starts the real
//! `nyx-server` router and `mcp` starts the real rmcp stdio server.

use clap::{CommandFactory, Parser, Subcommand};
use nyx_iface::{
    CacheMode, CrawlSpec, CreateSessionRequest, ExtractRequest, JobGetRequest, MapRequest,
    OutputFormat, RenderMode, StartCrawl,
};
use serde::Serialize;
use serde_json::Value;

const STUB_NOTE: &str = "note: Phase 0 spike binary — projection only, engine lands in Phase 1";

/// Nyx — The night crawler. Local-first, agent-native web data engine.
#[derive(Parser)]
#[command(name = "nyx", version, about, long_about = None)]
struct Cli {
    /// Subcommand to run; with none, Nyx prints a quickstart guide.
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Fetch one URL and return Markdown/JSON (Phase 0: prints the request).
    Scrape {
        /// URL to scrape.
        url: String,
        /// Output format: md|json|html|links|shot.
        #[arg(long = "fmt")]
        format: Option<String>,
        /// Render mode: auto|never|always.
        #[arg(long)]
        render: Option<String>,
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Start a site crawl (Phase 0: prints the request).
    Crawl {
        /// Seed URLs.
        #[arg(required = true, num_args = 1..)]
        seeds: Vec<String>,
        /// Maximum pages to fetch.
        #[arg(long = "max-pages")]
        max_pages: Option<u32>,
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// List links on a page without fetching bodies (Phase 0: prints request).
    Map {
        /// URL to map.
        url: String,
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Extract structured records by JSON Schema (Phase 0: prints request).
    Extract {
        /// URL to extract from.
        target: String,
        /// Path to a JSON Schema file.
        #[arg(long)]
        schema: Option<String>,
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Job management.
    Job {
        /// Job subcommand.
        #[command(subcommand)]
        job: JobCommand,
    },
    /// Browser sessions.
    Session {
        /// Session subcommand.
        #[command(subcommand)]
        session: SessionCommand,
    },
    /// Diagnose environment, browser runtime, and storage (`nyx doctor`).
    Doctor,
    /// Start the REST API + Studio server (default `127.0.0.1:7410`).
    Serve {
        /// Listen address.
        #[arg(long, default_value = "127.0.0.1:7410")]
        addr: String,
    },
    /// Run the MCP server on stdio for agent CLIs.
    Mcp {
        /// Provisioned agent principal name (required from Phase 2).
        #[arg(long)]
        agent: Option<String>,
    },
}

#[derive(Subcommand)]
enum JobCommand {
    /// Show one job's state and stats.
    Get {
        /// Job identifier.
        id: String,
    },
}

#[derive(Subcommand)]
enum SessionCommand {
    /// Create a browser session (Phase 0: prints the request).
    Create {
        /// Persistent profile name.
        #[arg(long)]
        profile: Option<String>,
    },
}

/// Print an iface request: pure JSON with `--json`, else JSON plus the
/// Phase 0 stub note on stderr (stdout stays parseable either way).
fn print_request<T: Serialize>(request: &T, json_only: bool) {
    let rendered = serde_json::to_string_pretty(request).unwrap_or_else(|_| "{}".into());
    println!("{rendered}");
    if !json_only {
        eprintln!("{STUB_NOTE}");
    }
}

fn parse_render(value: &Option<String>) -> RenderMode {
    match value.as_deref() {
        Some("never") => RenderMode::Never,
        Some("always") => RenderMode::Always,
        _ => RenderMode::Auto,
    }
}

// Retained for the Phase 1 `--fmt` wiring; the HTTP scrape slice prints
// markdown/JSON directly today (exercised by tests but not yet by `main`).
#[allow(dead_code)]
fn parse_format(value: &Option<String>) -> Vec<OutputFormat> {
    match value.as_deref() {
        Some("html") => vec![OutputFormat::Html],
        Some("json") => vec![OutputFormat::Json],
        Some("links") => vec![OutputFormat::Links],
        Some("shot") => vec![OutputFormat::Screenshot],
        _ => vec![OutputFormat::Markdown],
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli.command {
        None => {
            // No args → interactive quickstart guide (api-spec §5).
            let mut cmd = Cli::command();
            println!("Nyx — The night crawler.\n");
            cmd.print_help()?;
            println!("\nExample: nyx scrape https://example.com");
            Ok(())
        }
        Some(Command::Scrape {
            url,
            format,
            render,
            json,
        }) => {
            // Phase 1 direct personality: real fetch + extract (HTTP slice;
            // browser rendering lands with the nyx-render wiring).
            let render_mode = parse_render(&render);
            let want_json = json || matches!(format.as_deref(), Some("json"));
            match nyx_cli::scrape_url(&url, render_mode, true, false, 20_000).await {
                Ok(result) => {
                    if want_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".into())
                        );
                    } else {
                        print!("{}", result.markdown.as_deref().unwrap_or(""));
                    }
                    Ok(())
                }
                Err(e) => {
                    eprintln!("nyx: scrape failed: {e}");
                    // Exit 3 = target error (api-spec §5 stable exit codes).
                    std::process::exit(3);
                }
            }
        }
        Some(Command::Crawl {
            seeds,
            max_pages,
            json,
        }) => {
            let request = StartCrawl {
                spec: CrawlSpec {
                    seeds,
                    include: Vec::new(),
                    exclude: Vec::new(),
                    max_pages,
                    depth: None,
                    dataset: None,
                    follow_sitemap: false,
                    render: RenderMode::Auto,
                    formats: vec![OutputFormat::Markdown],
                    cache: CacheMode::Revalidate,
                    respect_robots: true,
                },
                schedule: None,
            };
            print_request(&request, json);
            Ok(())
        }
        Some(Command::Map { url, json }) => {
            let request = MapRequest {
                url,
                include: Vec::new(),
                respect_robots: true,
            };
            print_request(&request, json);
            Ok(())
        }
        Some(Command::Extract {
            target,
            schema,
            json,
        }) => {
            let schema_value: Value = match &schema {
                Some(path) => {
                    let raw = std::fs::read_to_string(path)?;
                    serde_json::from_str(&raw)?
                }
                None => {
                    eprintln!("note: no --schema given; using empty schema (Phase 0 stub)");
                    serde_json::json!({})
                }
            };
            let request = ExtractRequest {
                url: Some(target),
                html: None,
                schema: schema_value,
                strategy: "auto".to_string(),
            };
            print_request(&request, json);
            Ok(())
        }
        Some(Command::Job {
            job: JobCommand::Get { id },
        }) => {
            print_request(&JobGetRequest { id }, false);
            Ok(())
        }
        Some(Command::Session {
            session: SessionCommand::Create { profile },
        }) => {
            let request = CreateSessionRequest {
                profile,
                budget_pages: None,
            };
            print_request(&request, false);
            Ok(())
        }
        Some(Command::Doctor) => {
            println!("nyx {}", env!("CARGO_PKG_VERSION"));
            println!("browser runtime: none installed — managed pinned runtime and system-browser detection land in Phase 1 (downloading a browser is never mandatory)");
            println!("storage: not initialised — embedded SQLite lands in Phase 1");
            println!("network: no Nyx-operated hosts are contacted in any mode");
            Ok(())
        }
        Some(Command::Serve { addr }) => {
            eprintln!(
                "nyx serve (Phase 0 spike): REST + OpenAPI on {addr} (MCP/Studio land in Phase 2)"
            );
            nyx_server::serve(&addr).await?;
            Ok(())
        }
        Some(Command::Mcp { agent }) => {
            if agent.is_none() {
                eprintln!(
                    "note: provisioned --agent principals are enforced from Phase 2 (api-spec §4)"
                );
            }
            nyx_mcp::serve_stdio().await?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clap_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_scrape_projection() {
        let cli = Cli::try_parse_from(["nyx", "scrape", "https://example.com", "--json"]).unwrap();
        let Some(Command::Scrape {
            url,
            format,
            render,
            json,
        }) = cli.command
        else {
            panic!("expected scrape subcommand");
        };
        assert_eq!(url, "https://example.com");
        assert!(json);
        assert_eq!(parse_format(&format), vec![OutputFormat::Markdown]);
        assert_eq!(parse_render(&render), RenderMode::Auto);
    }

    #[test]
    fn parses_crawl_projection() {
        let cli = Cli::try_parse_from([
            "nyx",
            "crawl",
            "https://example.com/docs",
            "--max-pages",
            "50",
        ])
        .unwrap();
        let Some(Command::Crawl {
            seeds, max_pages, ..
        }) = cli.command
        else {
            panic!("expected crawl subcommand");
        };
        assert_eq!(seeds, vec!["https://example.com/docs".to_string()]);
        assert_eq!(max_pages, Some(50));
    }
}
