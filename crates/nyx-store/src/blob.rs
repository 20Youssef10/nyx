//! Blob storage abstraction (Batch 5): content-addressed snapshot
//! bytes behind [`BlobStore`], with local-filesystem and
//! S3-compatible implementations. The DB row (snapshots table) lives
//! in the state backend; bytes live here. Ordering invariant from
//! Phase 1 is preserved: blob bytes land **before** the DB
//! transaction that references them (crash → orphan blob, never a
//! dangling row).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::StoreError;

/// Content-addressed blob storage.
#[async_trait::async_trait]
pub trait BlobStore: Send + Sync {
    /// Store `bytes` (write-if-absent by content hash) and return the
    /// snapshot id (`sha256:<hex>`). `content_type` is carried for
    /// symmetry with snapshot rows; blob backends do not need it to
    /// store bytes and may ignore it (rows record it).
    async fn put(&self, content_type: Option<&str>, bytes: &[u8]) -> Result<String, StoreError>;
    /// Fetch blob bytes by snapshot id (`None` when absent).
    async fn get(&self, snapshot_id: &str) -> Result<Option<Vec<u8>>, StoreError>;
    /// Whether the blob exists.
    async fn exists(&self, snapshot_id: &str) -> Result<bool, StoreError>;
}

/// `ab/cd/<hex>` relative path for a snapshot id (shared shape).
pub fn blob_relpath(snapshot_id: &str) -> Result<String, StoreError> {
    let hex = snapshot_id
        .strip_prefix("sha256:")
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| StoreError::InvalidSnapshotId(snapshot_id.to_string()))?;
    Ok(format!("{}/{}/{}", &hex[..2], &hex[2..4], hex))
}

fn snapshot_id_for(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    format!("sha256:{hex}")
}

/// On-disk blob store: `<root>/ab/cd/<hex>`, temp-file + atomic
/// rename publish (rename-only, no per-blob fsync — Batch 1.5 R3d
/// semantics preserved verbatim from the Phase 1 `put_blob`).
#[derive(Clone)]
pub struct LocalBlobStore {
    root: PathBuf,
    counter: Arc<AtomicU64>,
    lock: Arc<tokio::sync::Mutex<()>>,
}

impl LocalBlobStore {
    /// Blob root directory (`<db_dir>/blobs` by default).
    pub fn new(root: PathBuf) -> Self {
        LocalBlobStore {
            root,
            counter: Arc::new(AtomicU64::new(0)),
            lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// Root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[async_trait::async_trait]
impl BlobStore for LocalBlobStore {
    async fn put(&self, _content_type: Option<&str>, bytes: &[u8]) -> Result<String, StoreError> {
        let snapshot_id = snapshot_id_for(bytes);
        let relpath = blob_relpath(&snapshot_id)?;
        let _guard = self.lock.lock().await;
        let abs = self.root.join(&relpath);
        if let Some(parent) = abs.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(StoreError::Io)?;
        }
        if !abs.exists() {
            use tokio::io::AsyncWriteExt;
            let seq = self.counter.fetch_add(1, Ordering::Relaxed);
            let tmp = abs.with_extension(format!("tmp-{}-{seq}", std::process::id()));
            let mut file = tokio::fs::File::create(&tmp)
                .await
                .map_err(StoreError::Io)?;
            file.write_all(bytes).await.map_err(StoreError::Io)?;
            // No per-blob fsync (R3d): rename-only publish. The DB
            // transaction commits only after the rename; a power-loss
            // window is swept by `Store::health()` (missing blobs).
            drop(file);
            if abs.exists() {
                let _ = tokio::fs::remove_file(&tmp).await;
            } else {
                tokio::fs::rename(&tmp, &abs)
                    .await
                    .map_err(StoreError::Io)?;
            }
        }
        Ok(snapshot_id)
    }

    async fn get(&self, snapshot_id: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let relpath = blob_relpath(snapshot_id)?;
        let abs = self.root.join(relpath);
        match tokio::fs::read(&abs).await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(StoreError::Io(e)),
        }
    }

    async fn exists(&self, snapshot_id: &str) -> Result<bool, StoreError> {
        let relpath = blob_relpath(snapshot_id)?;
        Ok(tokio::fs::try_exists(self.root.join(relpath))
            .await
            .unwrap_or(false))
    }
}

/// S3-compatible blob store configuration.
///
/// Credential handling follows the object_store builder: explicit
/// config wins, otherwise `AmazonS3Builder::from_env()` reads the
/// standard AWS env vars (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`,
/// `AWS_DEFAULT_REGION`, `AWS_ENDPOINT_URL_S3`, session/web-identity).
/// Secrets are never logged here.
#[derive(Debug, Clone)]
pub struct S3Config {
    /// Bucket name (required).
    pub bucket: String,
    /// Custom endpoint (MinIO/local gateway); `None` = AWS default.
    pub endpoint: Option<String>,
    /// Region (`None` = env/default resolution in the builder).
    pub region: Option<String>,
    /// Explicit access key id (else env).
    pub access_key_id: Option<String>,
    /// Explicit secret access key (else env).
    pub secret_access_key: Option<String>,
    /// Session token (else env).
    pub session_token: Option<String>,
    /// Path-style addressing (forced when an endpoint is set — MinIO
    /// and most self-hosted gateways require it).
    pub force_path_style: bool,
}

impl S3Config {
    /// Config from an env lookup function (pure, testable):
    /// `NYX_S3_BUCKET` (required), `NYX_S3_ENDPOINT`, `NYX_S3_REGION`,
    /// `NYX_S3_FORCE_PATH_STYLE=1`.
    pub fn from_env<F: Fn(&str) -> Option<String>>(get: F) -> Result<S3Config, StoreError> {
        let bucket = get("NYX_S3_BUCKET").ok_or_else(|| {
            StoreError::Blob("NYX_S3_BUCKET is required for the s3 blob backend".into())
        })?;
        let endpoint = get("NYX_S3_ENDPOINT");
        Ok(S3Config {
            bucket,
            force_path_style: endpoint.is_some()
                || get("NYX_S3_FORCE_PATH_STYLE").as_deref() == Some("1"),
            endpoint,
            region: get("NYX_S3_REGION"),
            access_key_id: None,
            secret_access_key: None,
            session_token: None,
        })
    }
}

/// S3-compatible blob store (object_store crate).
///
/// Pinned `object_store = "=0.14.2"` (Batch 0 probe, re-verified
/// 15 Dec 2026 on crates.io): 0.14.2 is MIT/Apache-2.0 with
/// rust_version 1.85 ≤ workspace floor 1.94; 0.14.3 requires rust
/// 1.95 and is not adoptable until the floor moves.
#[derive(Clone)]
pub struct S3BlobStore {
    client: Arc<object_store::aws::AmazonS3>,
}

impl S3BlobStore {
    /// Build the client from config (env fallback inside the builder).
    pub fn connect(config: &S3Config) -> Result<S3BlobStore, StoreError> {
        let mut builder =
            object_store::aws::AmazonS3Builder::from_env().with_bucket_name(&config.bucket);
        if let Some(endpoint) = &config.endpoint {
            builder = builder.with_endpoint(endpoint);
        }
        if let Some(region) = &config.region {
            builder = builder.with_region(region);
        }
        if let Some(key) = &config.access_key_id {
            builder = builder.with_access_key_id(key);
        }
        if let Some(secret) = &config.secret_access_key {
            builder = builder.with_secret_access_key(secret);
        }
        if let Some(token) = &config.session_token {
            builder = builder.with_token(token);
        }
        if config.force_path_style {
            // object_store 0.14 spells path-style negatively:
            // virtual-hosted-style off == path style (default).
            builder = builder.with_virtual_hosted_style_request(false);
        }
        if config
            .endpoint
            .as_deref()
            .map(|e| e.starts_with("http://"))
            .unwrap_or(false)
        {
            // MinIO/local gateways are typically plain HTTP.
            builder = builder.with_allow_http(true);
        }
        let client = builder
            .build()
            .map_err(|e| StoreError::Blob(format!("s3 client build: {e}")))?;
        Ok(S3BlobStore {
            client: Arc::new(client),
        })
    }

    fn object_path(snapshot_id: &str) -> Result<object_store::path::Path, StoreError> {
        let relpath = blob_relpath(snapshot_id)?;
        Ok(object_store::path::Path::from(format!("blobs/{relpath}")))
    }

    pub fn client(&self) -> &Arc<object_store::aws::AmazonS3> {
        &self.client
    }

    /// Bucket reachability probe for `doctor`: a head on a
    /// never-written probe key. `Ok` or `NotFound` both prove the
    /// bucket answered; anything else is a connectivity/config error.
    pub async fn ping(&self) -> Result<(), StoreError> {
        use object_store::ObjectStoreExt as _;
        let probe = object_store::path::Path::from("blobs/__nyx_doctor_probe__");
        match self.client.head(&probe).await {
            Ok(_) => Ok(()),
            Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(e) => Err(StoreError::Blob(format!("s3 ping: {e}"))),
        }
    }
}

#[async_trait::async_trait]
impl BlobStore for S3BlobStore {
    async fn put(&self, _content_type: Option<&str>, bytes: &[u8]) -> Result<String, StoreError> {
        use object_store::ObjectStoreExt as _;
        let snapshot_id = snapshot_id_for(bytes);
        let path = Self::object_path(&snapshot_id)?;
        // Head-check dedup: same content-addressed key+bytes, so a
        // racing duplicate put is benign (identical payload).
        if self.client.head(&path).await.is_ok() {
            return Ok(snapshot_id);
        }
        self.client
            .put(&path, bytes.to_vec().into())
            .await
            .map_err(|e| StoreError::Blob(format!("s3 put: {e}")))?;
        Ok(snapshot_id)
    }

    async fn get(&self, snapshot_id: &str) -> Result<Option<Vec<u8>>, StoreError> {
        use object_store::ObjectStoreExt as _;
        let path = Self::object_path(snapshot_id)?;
        match self.client.get(&path).await {
            Ok(result) => {
                let bytes = result
                    .bytes()
                    .await
                    .map_err(|e| StoreError::Blob(format!("s3 get: {e}")))?;
                Ok(Some(bytes.to_vec()))
            }
            Err(object_store::Error::NotFound { .. }) => Ok(None),
            Err(e) => Err(StoreError::Blob(format!("s3 get: {e}"))),
        }
    }

    async fn exists(&self, snapshot_id: &str) -> Result<bool, StoreError> {
        use object_store::ObjectStoreExt as _;
        let path = Self::object_path(snapshot_id)?;
        Ok(self.client.head(&path).await.is_ok())
    }
}

/// Either blob backend, delegating per call.
#[derive(Clone)]
pub enum AnyBlobStore {
    /// Local filesystem.
    Local(LocalBlobStore),
    /// S3-compatible object store.
    S3(S3BlobStore),
}

#[async_trait::async_trait]
impl BlobStore for AnyBlobStore {
    async fn put(&self, content_type: Option<&str>, bytes: &[u8]) -> Result<String, StoreError> {
        match self {
            AnyBlobStore::Local(b) => b.put(content_type, bytes).await,
            AnyBlobStore::S3(b) => b.put(content_type, bytes).await,
        }
    }

    async fn get(&self, snapshot_id: &str) -> Result<Option<Vec<u8>>, StoreError> {
        match self {
            AnyBlobStore::Local(b) => b.get(snapshot_id).await,
            AnyBlobStore::S3(b) => b.get(snapshot_id).await,
        }
    }

    async fn exists(&self, snapshot_id: &str) -> Result<bool, StoreError> {
        match self {
            AnyBlobStore::Local(b) => b.exists(snapshot_id).await,
            AnyBlobStore::S3(b) => b.exists(snapshot_id).await,
        }
    }
}

impl AnyBlobStore {
    /// Reachability probe for `doctor` (local: ensure root exists;
    /// s3: bucket head probe).
    pub async fn ping(&self) -> Result<(), StoreError> {
        match self {
            AnyBlobStore::Local(b) => {
                tokio::fs::create_dir_all(b.root())
                    .await
                    .map_err(StoreError::Io)?;
                Ok(())
            }
            AnyBlobStore::S3(b) => b.ping().await,
        }
    }
}
