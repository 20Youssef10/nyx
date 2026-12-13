//! `nyx-jobs` — queue, scheduler, run lifecycle (Phase 2).
//!
//! Planned responsibilities (architecture §2): persistent job queue,
//! cron scheduler (only `nyx serve` fires schedules — scheduler lease),
//! retries, webhook dispatcher (HMAC, HTTPS-only via API), durable
//! `job_events` log, atomic lease/fencing claims in every backend
//! (Spike S1 model). Phase 0 ships only this skeleton.

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-jobs";
