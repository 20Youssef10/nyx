//! Spike S1 harness (Phase 1 entry gate): two personalities over one DB.
//!
//! Modes:
//! - `worker <db> <owner> <job_id> <total_items> <lease_secs>` — claim the
//!   job (waiting out a predecessor's lease after a crash), append items
//!   `item-0..item-N` one at a time from the persisted count, complete the
//!   job, exit 0. Killing this process mid-run (`kill -9`) must let a
//!   restart finish with zero duplicate dataset items.
//! - `ticker <db> <owner>` — hold the scheduler lease and fire due
//!   schedules every 200ms until killed (manual race experiments).

use std::path::PathBuf;
use std::time::Duration;

use nyx_store::{now_unix, Store};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("worker") => worker(&args).await,
        Some("ticker") => ticker(&args).await,
        _ => {
            eprintln!("usage: nyx-s1-harness worker <db> <owner> <job_id> <total> <lease_secs>");
            eprintln!("       nyx-s1-harness ticker <db> <owner>");
            std::process::exit(2);
        }
    }
}

async fn connect(args: &[String]) -> Result<Store, Box<dyn std::error::Error>> {
    let db = PathBuf::from(args.get(2).cloned().unwrap_or_else(|| "s1.db".into()));
    let store = Store::connect(&db).await?;
    store.init_schema().await?;
    Ok(store)
}

async fn worker(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let owner = args.get(3).cloned().unwrap_or_else(|| "worker-1".into());
    let job_id = args.get(4).cloned().unwrap_or_else(|| "job_seed".into());
    let total: i64 = args.get(5).and_then(|v| v.parse().ok()).unwrap_or(100);
    let lease_secs: i64 = args.get(6).and_then(|v| v.parse().ok()).unwrap_or(30);
    let store = connect(args).await?;

    // Claim, waiting out a crashed predecessor's lease if necessary.
    let claim = loop {
        if let Some(claim) = store.claim_next_job(&owner, lease_secs, now_unix()).await? {
            break claim;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    eprintln!("claimed {} token {}", claim.job_id, claim.fencing_token);

    loop {
        let done = store.dataset_count(&claim.job_id).await?;
        if done >= total {
            break;
        }
        let url_key = format!("https://example.invalid/item-{done}");
        let snapshot_id = format!("sha256:item-{done}");
        store
            .append_dataset_item(&claim.job_id, "spike", &url_key, &snapshot_id, now_unix())
            .await?;
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let _ = job_id; // the claimed job is authoritative; arg kept for logs
    store.complete_job(&claim, &owner, now_unix()).await?;
    eprintln!("completed {}", claim.job_id);
    Ok(())
}

async fn ticker(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let owner = args.get(3).cloned().unwrap_or_else(|| "ticker-1".into());
    let store = connect(args).await?;
    loop {
        let now = now_unix();
        if let Some(token) = store.acquire_scheduler_lease(&owner, 30, now).await? {
            let fired = store.fire_due_schedules(&owner, token, 100, now).await?;
            if fired > 0 {
                eprintln!("fired {fired} scheduled jobs");
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
