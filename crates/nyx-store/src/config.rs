//! Backend selection (Phase 2 Batch 5): environment-driven choice of
//! state backend (SQLite default / Postgres) and blob backend
//! (local filesystem default / S3-compatible), plus the paired
//! `connect_backend` constructor.
//!
//! Env surface:
//! - `NYX_DATABASE_URL`: unset → SQLite at the caller's default path;
//!   `sqlite://…` or a plain path → SQLite there; `postgres://…` /
//!   `postgresql://…` → Postgres (pool `PG_DEFAULT_MAX_CONNECTIONS`).
//! - `NYX_BLOB_BACKEND`: `local` (default) | `s3`.
//! - `NYX_BLOB_DIR`: local blob root override (default
//!   `<db_dir>/blobs` beside the SQLite path; set explicitly when the
//!   state backend is Postgres).
//! - S3: `NYX_S3_BUCKET` (required), `NYX_S3_ENDPOINT`,
//!   `NYX_S3_REGION`, `NYX_S3_FORCE_PATH_STYLE=1`; credentials via the
//!   standard AWS env resolution in `AmazonS3Builder::from_env()`
//!   (never read or logged by Nyx itself).

use std::path::{Path, PathBuf};

use crate::blob::{AnyBlobStore, LocalBlobStore, S3BlobStore, S3Config};
use crate::{
    AnyStore, PgStore, SqliteStore, StoreError, DEFAULT_BUSY_TIMEOUT_MS, DEFAULT_MAX_RETRIES,
};

/// Which state backend a database URL selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseKind {
    /// SQLite file (default).
    Sqlite,
    /// Postgres server.
    Postgres,
}

/// Classify a database URL: `postgres://`/`postgresql://` → Postgres,
/// everything else (`sqlite://…`, plain path) → SQLite.
pub fn database_kind_for_url(url: &str) -> DatabaseKind {
    let u = url.trim();
    if u.starts_with("postgres://") || u.starts_with("postgresql://") {
        DatabaseKind::Postgres
    } else {
        DatabaseKind::Sqlite
    }
}

/// SQLite filesystem path for a `sqlite://…` URL or plain path.
pub fn sqlite_path_from_url(url: &str) -> PathBuf {
    let u = url.trim();
    if let Some(rest) = u.strip_prefix("sqlite://") {
        PathBuf::from(rest)
    } else if let Some(rest) = u.strip_prefix("sqlite:") {
        PathBuf::from(rest)
    } else {
        PathBuf::from(u)
    }
}

/// Which blob backend `NYX_BLOB_BACKEND` selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlobBackendKind {
    /// Local filesystem (`blobs/ab/cd/<hex>` under the blob root).
    Local,
    /// S3-compatible object store.
    S3,
}

/// Parse a `NYX_BLOB_BACKEND` value (`local` default, `s3`).
pub fn blob_backend_kind_from_value(value: Option<&str>) -> Result<BlobBackendKind, StoreError> {
    match value.map(str::trim) {
        None | Some("" | "local") => Ok(BlobBackendKind::Local),
        Some("s3") => Ok(BlobBackendKind::S3),
        Some(other) => Err(StoreError::Blob(format!(
            "unknown NYX_BLOB_BACKEND '{other}' (expected local|s3)"
        ))),
    }
}

fn default_blob_dir(sqlite_path: &Path) -> PathBuf {
    sqlite_path
        .parent()
        .map(|p| p.join("blobs"))
        .unwrap_or_else(|| PathBuf::from("blobs"))
}

/// Fully-resolved backend selection (pure data; `connect_backend`
/// acts on it). Build via [`BackendConfig::sqlite`] or
/// [`BackendConfig::from_env`].
#[derive(Debug, Clone)]
pub struct BackendConfig {
    /// SQLite database file path (used when `database_url` is `None`).
    pub sqlite_path: PathBuf,
    /// Postgres URL when the Postgres backend is selected.
    pub database_url: Option<String>,
    /// Local blob root (also the default beside `sqlite_path`).
    pub blob_dir: PathBuf,
    /// Blob backend kind.
    pub blob_kind: BlobBackendKind,
    /// S3 configuration when `blob_kind == S3`.
    pub s3: Option<S3Config>,
}

impl BackendConfig {
    /// SQLite state + local blobs beside the database (the Phase 1
    /// default pairing, unchanged semantics).
    pub fn sqlite(sqlite_path: PathBuf) -> BackendConfig {
        BackendConfig {
            blob_dir: default_blob_dir(&sqlite_path),
            sqlite_path,
            database_url: None,
            blob_kind: BlobBackendKind::Local,
            s3: None,
        }
    }

    /// Resolve from environment lookups (pure; tests pass a map).
    /// `default_sqlite_path` is the caller's existing default
    /// (CLI `default_db_path()`), used when no URL selects otherwise.
    pub fn from_env<F: Fn(&str) -> Option<String>>(
        get: F,
        default_sqlite_path: PathBuf,
    ) -> Result<BackendConfig, StoreError> {
        let url = get("NYX_DATABASE_URL").filter(|s| !s.trim().is_empty());
        let (sqlite_path, database_url) = match &url {
            Some(u) if database_kind_for_url(u) == DatabaseKind::Postgres => {
                (default_sqlite_path, Some(u.clone()))
            }
            Some(u) => (sqlite_path_from_url(u), None),
            None => (default_sqlite_path, None),
        };
        let blob_kind = blob_backend_kind_from_value(get("NYX_BLOB_BACKEND").as_deref())?;
        let blob_dir = get("NYX_BLOB_DIR")
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| default_blob_dir(&sqlite_path));
        let s3 = match blob_kind {
            BlobBackendKind::S3 => Some(S3Config::from_env(|k| get(k))?),
            BlobBackendKind::Local => None,
        };
        Ok(BackendConfig {
            sqlite_path,
            database_url,
            blob_dir,
            blob_kind,
            s3,
        })
    }

    /// Selected state backend kind.
    pub fn database_kind(&self) -> DatabaseKind {
        if self.database_url.is_some() {
            DatabaseKind::Postgres
        } else {
            DatabaseKind::Sqlite
        }
    }

    /// One-line backend description for `doctor` (never secrets/URLs
    /// with credentials): e.g. `"postgres+s3"`, `"sqlite+local"`.
    pub fn describe(&self) -> String {
        let state = match self.database_kind() {
            DatabaseKind::Sqlite => "sqlite",
            DatabaseKind::Postgres => "postgres",
        };
        let blob = match self.blob_kind {
            BlobBackendKind::Local => "local",
            BlobBackendKind::S3 => "s3",
        };
        format!("{state}+{blob}")
    }
}

/// Open the selected backends as a coherent pair: the returned blob
/// handle is the same underlying backend the store writes through
/// (SQLite pairs its internal local store; Postgres is constructed
/// with a clone of the returned handle). Schema initialisation stays
/// the caller's job (`StateStore::init_schema`), as before.
pub async fn connect_backend(
    config: &BackendConfig,
) -> Result<(AnyStore, AnyBlobStore), StoreError> {
    let blobs = match config.blob_kind {
        BlobBackendKind::Local => AnyBlobStore::Local(LocalBlobStore::new(config.blob_dir.clone())),
        BlobBackendKind::S3 => {
            let s3cfg = config.s3.as_ref().ok_or_else(|| {
                StoreError::Blob("NYX_S3_BUCKET is required for the s3 blob backend".into())
            })?;
            AnyBlobStore::S3(S3BlobStore::connect(s3cfg)?)
        }
    };
    let store = match config.database_kind() {
        DatabaseKind::Sqlite => {
            let local = match &blobs {
                AnyBlobStore::Local(l) => l.clone(),
                AnyBlobStore::S3(_) => {
                    unreachable!("local kind constructed a local handle above")
                }
            };
            let sqlite = SqliteStore::connect_with_blobs(
                &config.sqlite_path,
                DEFAULT_BUSY_TIMEOUT_MS,
                DEFAULT_MAX_RETRIES,
                local,
            )
            .await?;
            AnyStore::Sqlite(sqlite)
        }
        DatabaseKind::Postgres => {
            let url = config.database_url.as_deref().unwrap_or_default();
            AnyStore::Postgres(PgStore::connect(url, blobs.clone()).await?)
        }
    };
    Ok((store, blobs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(map: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = map
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k: &str| m.get(k).cloned()
    }

    #[test]
    fn database_url_kinds() {
        assert_eq!(
            database_kind_for_url("postgres://u:p@h/db"),
            DatabaseKind::Postgres
        );
        assert_eq!(
            database_kind_for_url("postgresql://h/db"),
            DatabaseKind::Postgres
        );
        assert_eq!(
            database_kind_for_url("sqlite:///tmp/x.db"),
            DatabaseKind::Sqlite
        );
        assert_eq!(database_kind_for_url("/tmp/x.db"), DatabaseKind::Sqlite);
    }

    #[test]
    fn sqlite_path_forms() {
        assert_eq!(
            sqlite_path_from_url("sqlite:///tmp/x.db"),
            PathBuf::from("/tmp/x.db")
        );
        assert_eq!(
            sqlite_path_from_url("sqlite://rel/x.db"),
            PathBuf::from("rel/x.db")
        );
        assert_eq!(
            sqlite_path_from_url("/tmp/x.db"),
            PathBuf::from("/tmp/x.db")
        );
    }

    #[test]
    fn blob_kind_values() {
        assert_eq!(
            blob_backend_kind_from_value(None).unwrap(),
            BlobBackendKind::Local
        );
        assert_eq!(
            blob_backend_kind_from_value(Some("s3")).unwrap(),
            BlobBackendKind::S3
        );
        assert!(blob_backend_kind_from_value(Some("gcs")).is_err());
    }

    #[test]
    fn from_env_defaults_to_sqlite_local() {
        let cfg = BackendConfig::from_env(env(&[]), PathBuf::from("/tmp/nyx/nyx.db")).unwrap();
        assert_eq!(cfg.database_kind(), DatabaseKind::Sqlite);
        assert_eq!(cfg.blob_kind, BlobBackendKind::Local);
        assert_eq!(cfg.blob_dir, PathBuf::from("/tmp/nyx/blobs"));
        assert_eq!(cfg.describe(), "sqlite+local");
    }

    #[test]
    fn from_env_postgres_s3() {
        let cfg = BackendConfig::from_env(
            env(&[
                ("NYX_DATABASE_URL", "postgres://u:p@127.0.0.1:5432/nyx"),
                ("NYX_BLOB_BACKEND", "s3"),
                ("NYX_S3_BUCKET", "nyx-blobs"),
                ("NYX_S3_ENDPOINT", "http://127.0.0.1:9000"),
            ]),
            PathBuf::from("/tmp/nyx/nyx.db"),
        )
        .unwrap();
        assert_eq!(cfg.database_kind(), DatabaseKind::Postgres);
        assert_eq!(cfg.sqlite_path, PathBuf::from("/tmp/nyx/nyx.db"));
        let s3 = cfg.s3.clone().expect("s3 config");
        assert_eq!(s3.bucket, "nyx-blobs");
        assert!(s3.force_path_style, "custom endpoint forces path style");
        assert_eq!(cfg.describe(), "postgres+s3");
    }

    #[test]
    fn from_env_s3_requires_bucket() {
        let err = BackendConfig::from_env(
            env(&[("NYX_BLOB_BACKEND", "s3")]),
            PathBuf::from("/tmp/nyx.db"),
        );
        assert!(err.is_err());
    }

    #[test]
    fn from_env_sqlite_url_and_blob_dir_override() {
        let cfg = BackendConfig::from_env(
            env(&[
                ("NYX_DATABASE_URL", "sqlite:///var/lib/nyx.db"),
                ("NYX_BLOB_DIR", "/var/lib/blobs"),
            ]),
            PathBuf::from("/tmp/nyx.db"),
        )
        .unwrap();
        assert_eq!(cfg.sqlite_path, PathBuf::from("/var/lib/nyx.db"));
        assert_eq!(cfg.blob_dir, PathBuf::from("/var/lib/blobs"));
    }
}
