//! Phase 2 Batch 1: schema v4 migration + platform CRUD round-trips.

use nyx_store::{
    AuthStore, BudgetRecord, DatasetVersionRecord, DiffRecord, MonitorRecord, PrincipalRecord,
    ScheduleRecord, StateStore, Store, WebhookRecord,
};

const T0: i64 = 1_700_000_000;

fn temp_db(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("nyx-b1-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn cleanup(db: &std::path::Path) {
    let _ = std::fs::remove_dir_all(db.parent().unwrap());
}

#[tokio::test]
async fn v3_database_upgrades_preserving_rows() {
    // Build a minimal v3-shaped DB by hand (jobs + legacy schedules +
    // schema_migrations at 1..3), then init_schema must apply only v4.
    let db = temp_db("v3up");
    {
        let store = Store::connect(&db).await.unwrap();
        let pool = store.pool().clone();
        for stmt in [
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL)",
            "CREATE TABLE jobs (id TEXT PRIMARY KEY, op TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'queued', spec TEXT NOT NULL DEFAULT '{}', idempotency_key TEXT UNIQUE, lease_owner TEXT, lease_until INTEGER, heartbeat_at INTEGER, fencing_token INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL)",
            "CREATE TABLE schedules (id TEXT PRIMARY KEY, op TEXT NOT NULL, spec TEXT NOT NULL DEFAULT '{}', every_seconds INTEGER NOT NULL CHECK (every_seconds > 0), next_due INTEGER NOT NULL, enabled INTEGER NOT NULL DEFAULT 1)",
            "CREATE TABLE frontier (job_id TEXT NOT NULL, url TEXT NOT NULL, depth INTEGER NOT NULL, state TEXT NOT NULL DEFAULT 'queued', attempts INTEGER NOT NULL DEFAULT 0, lease_owner TEXT, lease_until INTEGER, fencing_token INTEGER NOT NULL DEFAULT 0, next_attempt_at INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, PRIMARY KEY (job_id, url))",
            "CREATE TABLE dataset_items (job_id TEXT NOT NULL, dataset TEXT NOT NULL, url_key TEXT NOT NULL, snapshot_id TEXT NOT NULL, seq INTEGER NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY (job_id, url_key))",
            "CREATE TABLE monitors (id TEXT PRIMARY KEY, targets_json TEXT NOT NULL DEFAULT '[]', threshold INTEGER NOT NULL DEFAULT 3, webhook_id TEXT, enabled INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL)",
            "CREATE TABLE webhooks (id TEXT PRIMARY KEY, url TEXT NOT NULL, events_json TEXT NOT NULL DEFAULT '[]', secret_hash TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL)",
            "INSERT INTO schema_migrations VALUES (1, 1), (2, 1), (3, 1)",
            "INSERT INTO jobs(id, op, spec, created_at, updated_at) VALUES('job-old', 'crawl', '{}', 100, 100)",
            "INSERT INTO frontier(job_id, url, depth, next_attempt_at, created_at, updated_at) VALUES('job-old', 'https://example.com/', 0, 100, 100, 100)",
            "INSERT INTO schedules(id, op, spec, every_seconds, next_due, enabled) VALUES('sch-old', 'crawl', '{}', 600, 5000, 1)",
        ] {
            sqlx::query(stmt).execute(&pool).await.unwrap();
        }
    }
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store.init_schema().await.unwrap(); // idempotent

    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM schema_migrations ORDER BY version")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(versions, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);

    let job = store
        .get_job("job-old")
        .await
        .unwrap()
        .expect("job preserved");
    assert_eq!(job.op, "crawl");
    assert_eq!(job.queued, 1);
    assert_eq!(job.submitted_by, None);

    let counts = store.frontier_counts("job-old").await.unwrap();
    assert_eq!(counts.queued, 1);

    // Legacy interval row survives the v4 rebuild dual-read: cron stays
    // NULL (no silent invention), every_seconds preserved.
    let sched = store
        .get_schedule("sch-old")
        .await
        .unwrap()
        .expect("schedule preserved");
    assert_eq!(sched.every_seconds, Some(600));
    assert_eq!(sched.cron_expr, None);
    assert_eq!(sched.next_due, 5000);
    cleanup(&db);
}

#[tokio::test]
async fn platform_crud_round_trips() {
    let db = temp_db("crud");
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();

    // --- principals ---
    store
        .create_principal(&PrincipalRecord {
            id: "prn_a".into(),
            name: "agent-a".into(),
            kind: "agent".into(),
            scopes: vec!["job".into(), "dataset:export".into()],
            budget: BudgetRecord {
                max_pages_per_day: Some(100),
                max_requests_per_day: None,
                llm_calls_per_day: None,
                llm_tokens_per_day: None,
            },
            api_key_hash: Some("$argon2id$fake".into()),
            api_key_lookup_hash: Some("lookup-a".into()),
            revoked: false,
            created_at: T0,
        })
        .await
        .unwrap();
    let by_lookup = store
        .find_principal_by_key_lookup("lookup-a")
        .await
        .unwrap()
        .expect("lookup hit");
    assert_eq!(by_lookup.name, "agent-a");
    assert_eq!(by_lookup.budget.max_pages_per_day, Some(100));
    assert_eq!(store.list_principals().await.unwrap().len(), 1);
    assert!(store.revoke_principal("prn_a", T0).await.unwrap());
    assert!(store.list_principals().await.unwrap().is_empty());
    assert!(store.get_principal("prn_a").await.unwrap().unwrap().revoked);

    // --- audit + usage ---
    let audit_id = store
        .append_audit("prn_a", "principal.create", "prn_a", "allow", "{}", T0)
        .await
        .unwrap();
    assert!(audit_id >= 1);
    let rows = store.list_audit(10).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, "principal.create");
    store
        .increment_usage("prn_a", "2026-12-15", 3, 1)
        .await
        .unwrap();
    store
        .increment_usage("prn_a", "2026-12-15", 2, 1)
        .await
        .unwrap();
    let usage = store.get_usage("prn_a", "2026-12-15").await.unwrap();
    assert_eq!((usage.pages, usage.requests), (5, 2));
    assert_eq!(
        store.get_usage("prn_a", "2026-12-16").await.unwrap().pages,
        0
    );

    // --- schedules (cron + interval dual-read) ---
    store
        .create_schedule_full(&ScheduleRecord {
            id: "sch_cron".into(),
            op: "crawl".into(),
            spec: "{}".into(),
            cron_expr: Some("0 9 * * *".into()),
            every_seconds: None,
            dataset: Some("docs".into()),
            enabled: true,
            next_due: T0 - 10,
            created_at: T0,
            created_by: None,
        })
        .await
        .unwrap();
    let due = store.list_due_schedules(T0).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].cron_expr.as_deref(), Some("0 9 * * *"));
    assert!(store
        .update_schedule_next_due("sch_cron", T0 + 3600)
        .await
        .unwrap());
    assert!(store.list_due_schedules(T0).await.unwrap().is_empty());
    assert!(store.delete_schedule("sch_cron").await.unwrap());
    assert!(!store.delete_schedule("sch_cron").await.unwrap());

    // --- monitors + diffs ---
    store
        .create_monitor(&MonitorRecord {
            check_interval_secs: 3600,
            last_checked_at: None,
            last_error: None,
            id: "mon_1".into(),
            targets: vec!["https://example.com/".into()],
            threshold: 3,
            webhook_id: None,
            enabled: true,
            created_at: T0,
        })
        .await
        .unwrap();
    store
        .append_diff(&DiffRecord {
            id: "dif_1".into(),
            monitor_id: "mon_1".into(),
            url: "https://example.com/".into(),
            snapshot_before: "sha256:aaa".into(),
            snapshot_after: "sha256:bbb".into(),
            simhash_distance: 9,
            created_at: T0,
        })
        .await
        .unwrap();
    let diffs = store.list_diffs("mon_1", 10).await.unwrap();
    assert_eq!(diffs.len(), 1);
    assert_eq!(diffs[0].simhash_distance, 9);
    assert_eq!(store.list_monitors().await.unwrap().len(), 1);

    // --- webhooks ---
    store
        .create_webhook(&WebhookRecord {
            id: "wh_1".into(),
            url: "https://example.com/hook".into(),
            events: vec!["job.completed".into()],
            secret_hash: "verifier".into(),
            secret: "test-secret".into(),
            allow_private: false,
            enabled: true,
            created_at: T0,
        })
        .await
        .unwrap();
    let hooks = store.list_webhooks().await.unwrap();
    assert_eq!(hooks.len(), 1);
    assert_eq!(hooks[0].events, vec!["job.completed".to_string()]);
    assert!(store.delete_webhook("wh_1").await.unwrap());

    // --- datasets + versions ---
    let ds_id = store.create_dataset("ds_docs", "docs", T0).await.unwrap();
    assert_eq!(ds_id, "ds_docs");
    // Idempotent by name.
    assert_eq!(
        store.create_dataset("ds_other", "docs", T0).await.unwrap(),
        "ds_docs"
    );
    store
        .enqueue_job("job_ds", "crawl", "{}", None, T0)
        .await
        .unwrap();
    assert!(store
        .append_dataset_item("job_ds", "docs", "https://example.com/", "sha256:x", T0)
        .await
        .unwrap());
    let ds = store
        .get_dataset_by_name("docs")
        .await
        .unwrap()
        .expect("dataset");
    assert_eq!(ds.item_count, 1);

    let v1 = store
        .create_dataset_version(&DatasetVersionRecord {
            id: "ver_1".into(),
            dataset_id: "ds_docs".into(),
            version_seq: 0,
            job_id: Some("job_ds".into()),
            recipe_hash: None,
            pipeline_version: Some("0.1.0".into()),
            options_hash: Some("opt1".into()),
            coverage_json: "{}".into(),
            created_at: T0,
        })
        .await
        .unwrap();
    assert_eq!(v1.version_seq, 1);
    let v2 = store
        .create_dataset_version(&DatasetVersionRecord {
            id: "ver_2".into(),
            dataset_id: "ds_docs".into(),
            version_seq: 0,
            job_id: None,
            recipe_hash: None,
            pipeline_version: None,
            options_hash: None,
            coverage_json: "{}".into(),
            created_at: T0,
        })
        .await
        .unwrap();
    assert_eq!(v2.version_seq, 2);
    assert_eq!(
        store.list_dataset_versions("ds_docs").await.unwrap().len(),
        2
    );

    // --- trait-object surface (Batch 5 shape proof) ---
    let state: Box<dyn StateStore> = Box::new(store.clone());
    let auth: Box<dyn AuthStore> = Box::new(store.clone());
    assert_eq!(state.list_jobs(10, None).await.unwrap().len(), 1);
    assert_eq!(auth.list_audit(10).await.unwrap().len(), 1);
    cleanup(&db);
}

#[tokio::test]
async fn v4_database_upgrades_to_v5() {
    // Minimal v4-shaped DB (migrations 1..4 applied, old-shape
    // dataset_items/monitors/webhooks), then init applies only v5.
    let db = temp_db("v5up");
    {
        let store = Store::connect(&db).await.unwrap();
        let pool = store.pool().clone();
        for stmt in [
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL)",
            "CREATE TABLE jobs (id TEXT PRIMARY KEY, op TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'queued', spec TEXT NOT NULL DEFAULT '{}', idempotency_key TEXT UNIQUE, submitted_by TEXT, dataset TEXT, lease_owner TEXT, lease_until INTEGER, heartbeat_at INTEGER, fencing_token INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL)",
            "CREATE TABLE schedules (id TEXT PRIMARY KEY, op TEXT NOT NULL, spec TEXT NOT NULL DEFAULT '{}', cron_expr TEXT, every_seconds INTEGER, dataset TEXT, next_due INTEGER NOT NULL, enabled INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL DEFAULT 0)",
            "CREATE TABLE dataset_items (job_id TEXT NOT NULL, dataset TEXT NOT NULL, url_key TEXT NOT NULL, snapshot_id TEXT NOT NULL, seq INTEGER NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY (job_id, url_key))",
            "CREATE TABLE seq_counters (scope TEXT PRIMARY KEY, next INTEGER NOT NULL)",
            "CREATE TABLE monitors (id TEXT PRIMARY KEY, targets_json TEXT NOT NULL DEFAULT '[]', threshold INTEGER NOT NULL DEFAULT 3, webhook_id TEXT, enabled INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL)",
            "CREATE TABLE webhooks (id TEXT PRIMARY KEY, url TEXT NOT NULL, events_json TEXT NOT NULL DEFAULT '[]', secret_hash TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL)",
            "INSERT INTO schema_migrations VALUES (1,1),(2,1),(3,1),(4,1)",
            "INSERT INTO jobs(id, op, spec, created_at, updated_at) VALUES('job-v4','crawl','{}',100,100)",
            "INSERT INTO dataset_items(job_id, dataset, url_key, snapshot_id, seq, created_at) VALUES('job-v4','docs','https://example.com/','sha256:x',1,100)",
            "INSERT INTO monitors(id, targets_json, threshold, webhook_id, enabled, created_at) VALUES('mon-v4','[]',3,NULL,1,100)",
            "INSERT INTO webhooks(id, url, events_json, secret_hash, enabled, created_at) VALUES('wh-v4','https://example.com/h','[]','h',1,100)",
        ] {
            sqlx::query(stmt).execute(&pool).await.unwrap();
        }
    }
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store.init_schema().await.unwrap();
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM schema_migrations ORDER BY version")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(versions, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);

    let mon = store.get_monitor("mon-v4").await.unwrap().expect("monitor");
    assert_eq!(mon.check_interval_secs, 3600);
    assert_eq!(mon.last_checked_at, None);
    let items = store
        .list_dataset_items_page("docs", None, 10)
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].payload, None);

    assert!(store
        .append_dataset_item_with_payload(
            "job-v4",
            "docs",
            "https://example.com/a",
            "sha256:y",
            Some("{\"title\":\"A\"}"),
            200,
        )
        .await
        .unwrap());
    assert_eq!(store.dataset_item_count("docs").await.unwrap(), 2);

    store
        .create_recipe(&nyx_store::RecipeRecord {
            id: "rec_1".into(),
            name: "titles".into(),
            schema_json: "{\"type\":\"object\"}".into(),
            created_at: 200,
        })
        .await
        .unwrap();
    assert_eq!(
        store.get_recipe("rec_1").await.unwrap().unwrap().name,
        "titles"
    );

    store
        .create_delivery(&nyx_store::DeliveryRecord {
            id: "whd_1".into(),
            webhook_id: "wh-v4".into(),
            event: "job.completed".into(),
            payload_json: "{}".into(),
            attempts: 0,
            last_status: 0,
            created_at: 200,
            delivered_at: None,
        })
        .await
        .unwrap();
    assert!(store
        .update_delivery("whd_1", 1, 200, Some(201))
        .await
        .unwrap());
    let deliveries = store.list_deliveries("wh-v4", 10).await.unwrap();
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].delivered_at, Some(201));
    assert_eq!(store.delete_old_deliveries(1000).await.unwrap(), 1);
    cleanup(&db);
}

/// v9 upgrade (Batch 3): a database at schema v8 (migration row 9
/// absent, `recipe_versions` absent, a legacy v5 `recipes` row
/// present) upgrades cleanly on re-init, preserving the legacy
/// row; a second init is a no-op.
#[tokio::test]
async fn v8_database_upgrades_to_v9_recipes() {
    let db = temp_db("v8up9");
    {
        let store = Store::connect(&db).await.unwrap();
        store.init_schema().await.unwrap();
        let pool = store.pool().clone();
        sqlx::query("DELETE FROM schema_migrations WHERE version = 9")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DROP TABLE recipe_versions")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO recipes(id, name, schema_json, created_at) VALUES('rec-legacy', 'legacy', '{}', 100)",
        )
        .execute(&pool)
        .await
        .unwrap();
    }
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store.init_schema().await.unwrap(); // idempotent
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM schema_migrations ORDER BY version")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(versions, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    let legacy = store
        .get_recipe("rec-legacy")
        .await
        .unwrap()
        .expect("legacy row");
    assert_eq!(legacy.name, "legacy");
    assert!(store.list_recipe_versions().await.unwrap().is_empty());
    cleanup(&db);
}

/// v10 upgrade (Batch 4): a database at schema v9 (migration row
/// 10 absent, `llm_usage` absent, `usage_daily` without LLM
/// counters) upgrades cleanly on re-init, preserving usage rows;
/// a second init is a no-op (the ALTERs must not re-run).
#[tokio::test]
async fn v9_database_upgrades_to_v10_llm_usage() {
    let db = temp_db("v9up10");
    {
        let store = Store::connect(&db).await.unwrap();
        store.init_schema().await.unwrap();
        let pool = store.pool().clone();
        sqlx::query("DELETE FROM schema_migrations WHERE version = 10")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DROP TABLE llm_usage")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("ALTER TABLE usage_daily DROP COLUMN llm_calls")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("ALTER TABLE usage_daily DROP COLUMN llm_tokens")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO usage_daily(principal_id, day, pages, requests) VALUES('prn-legacy', '2026-12-29', 3, 4)",
        )
        .execute(&pool)
        .await
        .unwrap();
    }
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store.init_schema().await.unwrap(); // idempotent
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM schema_migrations ORDER BY version")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(versions, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    let usage = nyx_store::AuthStore::get_usage(&store, "prn-legacy", "2026-12-29")
        .await
        .unwrap();
    assert_eq!(usage.pages, 3);
    assert_eq!(usage.requests, 4);
    assert_eq!(usage.llm_calls, 0);
    assert_eq!(usage.llm_tokens, 0);
    assert!(store
        .list_llm_usage("prn-legacy", 10)
        .await
        .unwrap()
        .is_empty());
    cleanup(&db);
}

/// v11 upgrade (Phase 4 Batch 0, P4R-1): a database at schema v10
/// (migration row 11 absent, `snapshot_origins` absent) upgrades
/// cleanly on re-init; origin writes then work and a second init
/// is a no-op.
#[tokio::test]
async fn v10_database_upgrades_to_v11_snapshot_origins() {
    let db = temp_db("v10up11");
    {
        let store = Store::connect(&db).await.unwrap();
        store.init_schema().await.unwrap();
        let pool = store.pool().clone();
        sqlx::query("DELETE FROM schema_migrations WHERE version = 11")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DROP TABLE snapshot_origins")
            .execute(&pool)
            .await
            .unwrap();
    }
    let store = Store::connect(&db).await.unwrap();
    store.init_schema().await.unwrap();
    store.init_schema().await.unwrap(); // idempotent
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM schema_migrations ORDER BY version")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(versions, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    let sid = store
        .put_snapshot_with_origin(
            b"origin-body",
            Some("text/plain"),
            Some("prn-creator"),
            Some("https://example.com/x"),
            T0,
        )
        .await
        .unwrap();
    assert!(store
        .snapshot_visible_to(Some("prn-creator"), &sid)
        .await
        .unwrap());
    assert!(!store
        .snapshot_visible_to(Some("prn-other"), &sid)
        .await
        .unwrap());
    assert_eq!(
        store
            .snapshot_url_scoped(Some("prn-creator"), &sid)
            .await
            .unwrap()
            .as_deref(),
        Some("https://example.com/x")
    );
    cleanup(&db);
}
