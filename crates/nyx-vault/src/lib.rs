//! `nyx-vault` — passphrase-sealed credentials vault v0 and sealed
//! browser-profile state (Phase 3 Batch 2, architecture §3).
//!
//! Crypto (verified 27 December 2026 — record in
//! `docs/phase3/PHASE3.md` Batch 2 status): Argon2id KDF (in-tree
//! `argon2`) derives a key-encryption key from the owner's
//! passphrase; a random master key is wrapped under it
//! (XChaCha20-Poly1305) in the versioned vault header
//! (`{magic, version, kdf_params, salt, wrapped}`, stored as the
//! `vault_meta` singleton row). Each secret and each profile state
//! is sealed under an HKDF-SHA256 subkey of the master key with a
//! context label and AAD binding it to its reference, so a sealed
//! blob can never be transplanted between records.
//!
//! Trust posture (pinned): only the **owner** unlocks and manages
//! secrets (`set`/`delete`/`rotate`/profile create+grant require an
//! owner principal). Agent principals never hold the passphrase or
//! any KDF material — the session layer receives only the narrow
//! [`CredentialProvider`] lease surface (one-time, origin-bound
//! leases; values materialise in host memory for the trusted-input
//! fill and are zeroised on drop). A locked vault denies leases
//! typed (`VaultError::Locked` → `configuration_required` at the
//! session layer), audited there.
//!
//! At-rest claim, stated precisely: **sealed bytes only in the
//! database.** A database dump yields headers, ciphertexts, and
//! SHA-256 fingerprints of sealed bytes — never plaintext secrets
//! or plaintext profile state. Wrong-passphrase and tamper failures
//! are the same typed error (`SealedOpenFailed`) with the same
//! message, indistinguishable to the caller.

use std::sync::Mutex;

use argon2::{Algorithm, Argon2, Params, Version};
use async_trait::async_trait;
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use hkdf::Hkdf;
use nyx_iface::{Principal, PrincipalKind};
use nyx_store::{now_unix, ProfileRecord, VaultSecretRecord, VaultStore};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// Crate name, for diagnostics wiring.
pub const CRATE_NAME: &str = "nyx-vault";

/// Vault header magic (format versioning, architecture §3.1).
pub const VAULT_MAGIC: &str = "NYXVLT";
/// Current vault header format version.
pub const VAULT_FORMAT_VERSION: u32 = 1;
/// AEAD identifier recorded in the header.
pub const AEAD_ID: &str = "xchacha20-poly1305";
/// Lease lifetime issued by [`CredentialProvider::lease_credential`].
pub const LEASE_TTL_SECS: i64 = 60;

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hi = char::from(bytes[i]).to_digit(16)? as u8;
        let lo = char::from(bytes[i + 1]).to_digit(16)? as u8;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Some(out)
}

/// SHA-256 of `bytes`, lowercase hex. Used for sealed-blob
/// fingerprints (safe to log: the input is ciphertext with a random
/// nonce, never plaintext).
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::fill(&mut buf);
    hex_lower(&buf)
}

fn random_bytes(n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    rand::fill(&mut buf);
    buf
}

// ---------------------------------------------------------------------------
// errors
// ---------------------------------------------------------------------------

/// Vault failure. Messages are fixed strings: no passphrase, secret,
/// or KDF material ever appears in an error.
#[derive(Debug)]
pub enum VaultError {
    /// No vault header exists yet (initialise first).
    NotInitialised,
    /// A vault header already exists.
    AlreadyInitialised,
    /// The vault is locked (no master key in this process).
    Locked,
    /// Wrong passphrase **or** tampered sealed data — deliberately
    /// indistinguishable (same variant, same message).
    SealedOpenFailed,
    /// Header format version this build does not understand.
    UnsupportedVersion(u32),
    /// Header is malformed (bad magic / unparseable fields).
    InvalidHeader(String),
    /// Secret or profile reference unknown.
    NotFound,
    /// Current page origin is not in the record's bound origins.
    OriginMismatch,
    /// Non-owner principal attempted a management operation.
    PermissionDenied(String),
    /// Bad caller input (empty alias, no origins, …).
    InvalidRequest(String),
    /// Store failure.
    Store(nyx_store::StoreError),
}

impl VaultError {
    /// Canonical §8-style code for surface mapping.
    pub fn code(&self) -> &'static str {
        match self {
            VaultError::Locked | VaultError::NotInitialised => "configuration_required",
            VaultError::SealedOpenFailed => "configuration_required",
            VaultError::AlreadyInitialised => "conflict",
            VaultError::UnsupportedVersion(_) | VaultError::InvalidHeader(_) => {
                "configuration_required"
            }
            VaultError::NotFound => "not_found",
            VaultError::OriginMismatch => "credential_origin_mismatch",
            VaultError::PermissionDenied(_) => "authz_scope_missing",
            VaultError::InvalidRequest(_) => "invalid_request",
            VaultError::Store(_) => "storage_busy",
        }
    }
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let msg = match self {
            VaultError::NotInitialised => "credential vault is not initialised".to_string(),
            VaultError::AlreadyInitialised => "credential vault already exists".to_string(),
            VaultError::Locked => "credential vault is locked".to_string(),
            VaultError::SealedOpenFailed => {
                "sealed vault data failed to open (wrong passphrase or tampered data)".to_string()
            }
            VaultError::UnsupportedVersion(v) => {
                format!("unsupported vault format version {v}")
            }
            VaultError::InvalidHeader(m) => format!("vault header is invalid: {m}"),
            VaultError::NotFound => "credential or profile reference not found".to_string(),
            VaultError::OriginMismatch => {
                "credential is not bound to the current page origin".to_string()
            }
            VaultError::PermissionDenied(m) => m.clone(),
            VaultError::InvalidRequest(m) => m.clone(),
            VaultError::Store(e) => e.to_string(),
        };
        write!(f, "{msg}")
    }
}

impl std::error::Error for VaultError {}

impl From<nyx_store::StoreError> for VaultError {
    fn from(e: nyx_store::StoreError) -> Self {
        VaultError::Store(e)
    }
}

// ---------------------------------------------------------------------------
// KDF parameters + header
// ---------------------------------------------------------------------------

/// KDF algorithm identifier pinned in the header (`algo` field).
/// Any other value on read is a typed `InvalidHeader` reject: the
/// algorithm is never negotiated from attacker-writable storage.
pub const KDF_ALGO_ID: &str = "argon2id";
/// Header-read floor for Argon2id memory cost (KiB): the adopted
/// profile (64 MiB). A header below the floor is a downgrade shape
/// (someone with database write access weakening the wrapped master
/// key for offline brute force) and is rejected typed at unlock.
pub const KDF_MIN_M_COST_KIB: u32 = 65_536;
/// Header-read floor for Argon2id time cost (the adopted profile).
pub const KDF_MIN_T_COST: u32 = 3;
/// Header-read floor for Argon2id parallelism (the adopted profile).
pub const KDF_MIN_P_LANES: u32 = 2;
/// Header-read ceiling for Argon2id memory cost (1 GiB): above this,
/// a tampered header is a denial-of-service shape against every
/// unlock and is rejected typed before any derivation runs.
pub const KDF_MAX_M_COST_KIB: u32 = 1_048_576;
/// Header-read ceiling for Argon2id time cost.
pub const KDF_MAX_T_COST: u32 = 16;
/// Header-read ceiling for Argon2id parallelism.
pub const KDF_MAX_P_LANES: u32 = 8;

/// Why `params` fall outside the header floors/ceilings, when they do.
/// Floors sit at the adopted profile (64 MiB / t=3 / p=2): anything
/// weaker is a downgrade, anything far stronger is a DoS shape.
fn kdf_bounds_reason(params: KdfParams) -> Option<String> {
    if params.m_cost_kib < KDF_MIN_M_COST_KIB {
        return Some(format!(
            "KDF memory cost below the adopted floor ({KDF_MIN_M_COST_KIB} KiB)"
        ));
    }
    if params.m_cost_kib > KDF_MAX_M_COST_KIB {
        return Some(format!(
            "KDF memory cost above the ceiling ({KDF_MAX_M_COST_KIB} KiB)"
        ));
    }
    if params.t_cost < KDF_MIN_T_COST {
        return Some(format!(
            "KDF time cost below the adopted floor ({KDF_MIN_T_COST})"
        ));
    }
    if params.t_cost > KDF_MAX_T_COST {
        return Some(format!(
            "KDF time cost above the ceiling ({KDF_MAX_T_COST})"
        ));
    }
    if params.p_lanes < KDF_MIN_P_LANES {
        return Some(format!(
            "KDF parallelism below the adopted floor ({KDF_MIN_P_LANES})"
        ));
    }
    if params.p_lanes > KDF_MAX_P_LANES {
        return Some(format!(
            "KDF parallelism above the ceiling ({KDF_MAX_P_LANES})"
        ));
    }
    None
}

/// Argon2id parameters, recorded in the vault header at seal time and
/// re-derived verbatim at unlock. The header is validated against
/// the adopted floors/ceilings on every read (C1, Batch 3 entry
/// condition): below-floor is a downgrade and above-ceiling is a
/// DoS shape, both typed rejects before any derivation. Rotation
/// re-wraps with fresh parameters (ratchet up; never silently
/// weakened — the caller chooses within bounds, the header records
/// what was chosen).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KdfParams {
    /// Argon2 memory cost in KiB.
    pub m_cost_kib: u32,
    /// Argon2 time cost (passes).
    pub t_cost: u32,
    /// Argon2 parallelism (lanes).
    pub p_lanes: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        KdfParams {
            m_cost_kib: 65_536,
            t_cost: 3,
            p_lanes: 2,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct HeaderKdf {
    algo: String,
    m_cost_kib: u32,
    t_cost: u32,
    p_lanes: u32,
    salt_hex: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct VaultHeader {
    magic: String,
    version: u32,
    aead: String,
    kdf: HeaderKdf,
    /// Hex of `nonce(24) ‖ ciphertext+tag` sealing the master key
    /// under the passphrase-derived KEK (AAD: `HEADER_AAD`).
    wrapped_master_hex: String,
}

const HEADER_AAD: &[u8] = b"nyx-vault-v1\0header";

fn derive_kek(
    passphrase: &str,
    salt: &[u8],
    params: KdfParams,
) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    // Defence in depth: the read path validates the header first
    // (`InvalidHeader`), the write paths validate here — a
    // below-floor or above-ceiling parameter set can neither be
    // written by `initialise`/`rotate_passphrase` nor derived from.
    if let Some(reason) = kdf_bounds_reason(params) {
        return Err(VaultError::InvalidRequest(reason));
    }
    let argon_params = Params::new(params.m_cost_kib, params.t_cost, params.p_lanes, Some(32))
        .map_err(|e| VaultError::InvalidRequest(format!("invalid KDF parameters: {e}")))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let mut out = Zeroizing::new(vec![0u8; 32]);
    argon
        .hash_password_into(passphrase.as_bytes(), salt, &mut out)
        .map_err(|e| VaultError::InvalidRequest(format!("KDF failed: {e}")))?;
    Ok(out)
}

fn seal_with_key(key: &[u8], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, VaultError> {
    let key = chacha20poly1305::Key::try_from(key)
        .map_err(|_| VaultError::InvalidRequest("bad key length".to_string()))?;
    let cipher = XChaCha20Poly1305::new(&key);
    let nonce_bytes = random_bytes(24);
    let nonce = XNonce::try_from(nonce_bytes.as_slice())
        .map_err(|_| VaultError::InvalidRequest("nonce generation failed".to_string()))?;
    let ct = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| VaultError::InvalidRequest("seal failed".to_string()))?;
    let mut out = nonce_bytes;
    out.extend_from_slice(&ct);
    Ok(out)
}

fn unseal_with_key(key: &[u8], aad: &[u8], blob: &[u8]) -> Result<Vec<u8>, VaultError> {
    if blob.len() <= 24 {
        return Err(VaultError::SealedOpenFailed);
    }
    let key = chacha20poly1305::Key::try_from(key).map_err(|_| VaultError::SealedOpenFailed)?;
    let cipher = XChaCha20Poly1305::new(&key);
    let (nonce, ct) = blob.split_at(24);
    let nonce = XNonce::try_from(nonce).map_err(|_| VaultError::SealedOpenFailed)?;
    cipher
        .decrypt(&nonce, Payload { msg: ct, aad })
        .map_err(|_| VaultError::SealedOpenFailed)
}

fn subkey(master: &[u8], context: &[u8]) -> Vec<u8> {
    let hk = Hkdf::<Sha256>::new(None, master);
    let mut out = vec![0u8; 32];
    // 32 bytes is always within HKDF-SHA256 expand limits.
    hk.expand(context, &mut out)
        .expect("hkdf expand of 32 bytes cannot fail");
    out
}

fn secret_context(alias: &str, key_name: &str) -> Vec<u8> {
    format!("nyx-vault-v1\0cred\0{alias}\0{key_name}").into_bytes()
}

fn profile_context(profile_id: &str) -> Vec<u8> {
    format!("nyx-vault-v1\0profile\0{profile_id}").into_bytes()
}

// ---------------------------------------------------------------------------
// secret values / leases (narrow session-facing surface)
// ---------------------------------------------------------------------------

/// A leased secret value: host-memory only, zeroised on drop, never
/// `Debug`-printable.
pub struct SecretValue(Zeroizing<String>);

impl SecretValue {
    /// The plaintext (callers must treat it as a live secret: fill
    /// via trusted input, then drop immediately).
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// One-time, origin-bound credential lease. The value is unsealed
/// into host-process memory only; the lease is consumed by the fill
/// that uses it (a second fill mints a fresh lease with fresh
/// checks).
pub struct LeasedSecret {
    /// Credential alias (reference only).
    pub alias: String,
    /// Key within the record (reference only).
    pub key_name: String,
    /// Bound origin the lease was minted for.
    pub origin: String,
    /// Opaque lease id (loggable; carries no secret material).
    pub lease_id: String,
    /// Expiry (unix seconds); leases live [`LEASE_TTL_SECS`].
    pub expires_at: i64,
    /// SHA-256 fingerprint of the sealed blob (loggable).
    pub fingerprint: String,
    /// The secret value (host memory only; zeroised on drop).
    pub value: SecretValue,
}

impl std::fmt::Debug for LeasedSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LeasedSecret")
            .field("alias", &self.alias)
            .field("key_name", &self.key_name)
            .field("origin", &self.origin)
            .field("lease_id", &self.lease_id)
            .field("expires_at", &self.expires_at)
            .field("fingerprint", &self.fingerprint)
            .field("value", &self.value)
            .finish()
    }
}

/// Describe-only view of a secret record: everything except the
/// value (there is no value at this layer to expose).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SecretDescribe {
    /// Credential alias.
    pub alias: String,
    /// Key within the record.
    pub key_name: String,
    /// Owning principal id.
    pub owner_principal_id: String,
    /// Bound exact origins.
    pub origins: Vec<String>,
    /// SHA-256 fingerprint of the sealed blob.
    pub fingerprint: String,
    /// Creation instant (unix seconds).
    pub created_at: i64,
    /// Last-update instant (unix seconds).
    pub updated_at: i64,
}

/// Describe-only view of a profile (sealed state excluded).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ProfileMeta {
    /// Profile id (`prof_…`).
    pub id: String,
    /// Unique profile name.
    pub name: String,
    /// Owning principal id.
    pub owner_principal_id: String,
    /// Credentialed profile (process isolation; never over CDP).
    pub credentialed: bool,
    /// Experimental IndexedDB label (off by default, unclaimed).
    pub experimental_indexeddb: bool,
    /// Snapshot version (0 = never saved).
    pub snapshot_version: i64,
    /// SHA-256 fingerprint of the sealed state blob, when saved.
    pub state_fingerprint: Option<String>,
}

fn describe(rec: &VaultSecretRecord) -> SecretDescribe {
    SecretDescribe {
        alias: rec.alias.clone(),
        key_name: rec.key_name.clone(),
        owner_principal_id: rec.owner_principal_id.clone(),
        origins: rec.origins.clone(),
        fingerprint: rec.fingerprint.clone(),
        created_at: rec.created_at,
        updated_at: rec.updated_at,
    }
}

fn meta(rec: &ProfileRecord) -> ProfileMeta {
    ProfileMeta {
        id: rec.id.clone(),
        name: rec.name.clone(),
        owner_principal_id: rec.owner_principal_id.clone(),
        credentialed: rec.credentialed,
        experimental_indexeddb: rec.experimental_indexeddb,
        snapshot_version: rec.snapshot_version,
        state_fingerprint: rec.sealed_state.as_deref().map(sha256_hex),
    }
}

// ---------------------------------------------------------------------------
// narrow provider traits (the only surface nyx-session consumes)
// ---------------------------------------------------------------------------

/// Credential lease surface for the session layer. Implementations
/// never expose passphrases or KDF material across this trait.
#[async_trait]
pub trait CredentialProvider: Send + Sync {
    /// Mint a one-time lease for `(alias, key)` bound to `origin`.
    /// Fails typed when locked, unknown, unbound, or tampered.
    async fn lease_credential(
        &self,
        alias: &str,
        key_name: &str,
        origin: &str,
        now: i64,
    ) -> Result<LeasedSecret, VaultError>;
    /// Whether the vault is currently unlocked in this process.
    fn vault_unlocked(&self) -> bool;
}

/// Profile surface for the session layer (mount checks + sealed
/// state load/save). State bytes cross this trait only sealed on
/// the way in and unsealed into host memory on the way out.
#[async_trait]
pub trait ProfileProvider: Send + Sync {
    /// Metadata for a profile by id or name (`None` = unknown).
    async fn profile_meta(&self, id_or_name: &str) -> Result<Option<ProfileMeta>, VaultError>;
    /// Whether `principal` may mount this profile (owner principal
    /// bypass; otherwise owner-or-ACL).
    async fn profile_allows_mount(
        &self,
        profile_id: &str,
        principal: &Principal,
    ) -> Result<bool, VaultError>;
    /// Unsealed storage-state bytes for a profile, when saved.
    async fn load_profile_state(&self, profile_id: &str) -> Result<Option<Vec<u8>>, VaultError>;
    /// Seal and store storage-state bytes; returns snapshot version.
    async fn save_profile_state(
        &self,
        profile_id: &str,
        plaintext: &[u8],
        now: i64,
    ) -> Result<i64, VaultError>;
}

// ---------------------------------------------------------------------------
// service
// ---------------------------------------------------------------------------

/// Passphrase-sealed vault service over a [`VaultStore`]. The master
/// key lives only in this process's memory (zeroised on lock/drop);
/// agent principals interact exclusively through leases against an
/// already-unlocked service in the host process.
pub struct VaultService<S: VaultStore + ?Sized> {
    store: std::sync::Arc<S>,
    master: Mutex<Option<Zeroizing<Vec<u8>>>>,
    owner_id: String,
}

impl<S: VaultStore + ?Sized> VaultService<S> {
    /// Build a locked service (owner principal id `owner`).
    pub fn new(store: std::sync::Arc<S>) -> Self {
        VaultService {
            store,
            master: Mutex::new(None),
            owner_id: "owner".to_string(),
        }
    }

    /// Build a locked service naming a different vault owner id
    /// (management operations additionally require an owner-kind
    /// acting principal).
    pub fn with_owner(store: std::sync::Arc<S>, owner_id: impl Into<String>) -> Self {
        VaultService {
            store,
            master: Mutex::new(None),
            owner_id: owner_id.into(),
        }
    }

    /// Vault owner principal id recorded on managed records.
    pub fn owner_id(&self) -> &str {
        &self.owner_id
    }

    /// Whether the master key is currently held in memory.
    pub fn is_unlocked(&self) -> bool {
        self.master.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    /// Lock: zeroise and drop the master key. Outstanding leases are
    /// host-memory values owned by their callers and die with them.
    pub fn lock(&self) {
        if let Ok(mut g) = self.master.lock() {
            *g = None; // Zeroizing<Vec<u8>> drop zeroises the bytes.
        }
    }

    fn require_owner(actor: &Principal) -> Result<(), VaultError> {
        if actor.kind == PrincipalKind::Owner {
            Ok(())
        } else {
            Err(VaultError::PermissionDenied(
                "vault management requires the owner principal".to_string(),
            ))
        }
    }

    fn master_copy(&self) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let guard = self.master.lock().map_err(|_| VaultError::Locked)?;
        guard
            .as_ref()
            .map(|m| Zeroizing::new((**m).clone()))
            .ok_or(VaultError::Locked)
    }

    async fn load_header(&self) -> Result<Option<VaultHeader>, VaultError> {
        let Some(json) = self.store.get_vault_header().await? else {
            return Ok(None);
        };
        let header: VaultHeader =
            serde_json::from_str(&json).map_err(|e| VaultError::InvalidHeader(e.to_string()))?;
        if header.magic != VAULT_MAGIC {
            return Err(VaultError::InvalidHeader(
                "bad magic in vault header".to_string(),
            ));
        }
        if header.version != VAULT_FORMAT_VERSION {
            return Err(VaultError::UnsupportedVersion(header.version));
        }
        if header.aead != AEAD_ID {
            return Err(VaultError::InvalidHeader(
                "unknown AEAD identifier in vault header".to_string(),
            ));
        }
        // C1: pin the KDF algorithm and bound its parameters on
        // every read. The header lives in attacker-writable
        // storage (backups, shared Postgres), so an unbounded
        // header is either a downgrade (weak wrapped key for
        // offline brute force) or a DoS (multi-GiB allocation per
        // unlock) — both rejected typed, before any derivation.
        if header.kdf.algo != KDF_ALGO_ID {
            return Err(VaultError::InvalidHeader(
                "unknown KDF algorithm in vault header".to_string(),
            ));
        }
        let params = KdfParams {
            m_cost_kib: header.kdf.m_cost_kib,
            t_cost: header.kdf.t_cost,
            p_lanes: header.kdf.p_lanes,
        };
        if let Some(reason) = kdf_bounds_reason(params) {
            return Err(VaultError::InvalidHeader(reason));
        }
        Ok(Some(header))
    }

    /// KDF parameters recorded in the header, when initialised
    /// (doctor/tests; never secret material).
    pub async fn header_kdf_params(&self) -> Result<Option<KdfParams>, VaultError> {
        Ok(self.load_header().await?.map(|h| KdfParams {
            m_cost_kib: h.kdf.m_cost_kib,
            t_cost: h.kdf.t_cost,
            p_lanes: h.kdf.p_lanes,
        }))
    }

    fn header_json(kdf: KdfParams, salt: &[u8], wrapped: &[u8]) -> String {
        let header = VaultHeader {
            magic: VAULT_MAGIC.to_string(),
            version: VAULT_FORMAT_VERSION,
            aead: AEAD_ID.to_string(),
            kdf: HeaderKdf {
                algo: KDF_ALGO_ID.to_string(),
                m_cost_kib: kdf.m_cost_kib,
                t_cost: kdf.t_cost,
                p_lanes: kdf.p_lanes,
                salt_hex: hex_lower(salt),
            },
            wrapped_master_hex: hex_lower(wrapped),
        };
        serde_json::to_string(&header).unwrap_or_default()
    }

    /// Initialise the vault: random master key wrapped under a
    /// passphrase-derived KEK; ends unlocked. Fails
    /// `AlreadyInitialised` when a header exists.
    pub async fn initialise(
        &self,
        passphrase: &str,
        params: KdfParams,
        now: i64,
    ) -> Result<(), VaultError> {
        if self.load_header().await?.is_some() {
            return Err(VaultError::AlreadyInitialised);
        }
        let master = Zeroizing::new(random_bytes(32));
        let salt = random_bytes(16);
        let kek = derive_kek(passphrase, &salt, params)?;
        let wrapped = seal_with_key(&kek, HEADER_AAD, &master)?;
        self.store
            .put_vault_header(&Self::header_json(params, &salt, &wrapped), now)
            .await?;
        *self.master.lock().map_err(|_| VaultError::Locked)? = Some(master);
        Ok(())
    }

    /// Unlock with the owner passphrase. Wrong passphrase and
    /// tampered header/wrapped key both fail `SealedOpenFailed`.
    pub async fn unlock(&self, passphrase: &str) -> Result<(), VaultError> {
        let header = self
            .load_header()
            .await?
            .ok_or(VaultError::NotInitialised)?;
        let salt = hex_decode(&header.kdf.salt_hex).ok_or(VaultError::SealedOpenFailed)?;
        let wrapped = hex_decode(&header.wrapped_master_hex).ok_or(VaultError::SealedOpenFailed)?;
        let params = KdfParams {
            m_cost_kib: header.kdf.m_cost_kib,
            t_cost: header.kdf.t_cost,
            p_lanes: header.kdf.p_lanes,
        };
        // Any KDF-param tamper surfaces identically to a wrong
        // passphrase: the failure mode must not become an oracle.
        let kek =
            derive_kek(passphrase, &salt, params).map_err(|_| VaultError::SealedOpenFailed)?;
        let master = unseal_with_key(&kek, HEADER_AAD, &wrapped)?;
        if master.len() != 32 {
            return Err(VaultError::SealedOpenFailed);
        }
        *self.master.lock().map_err(|_| VaultError::Locked)? = Some(Zeroizing::new(master));
        Ok(())
    }

    /// Re-wrap the (already unlocked) master key under a new
    /// passphrase with fresh salt/nonce and the given parameters —
    /// the KDF upgrade path. Records are untouched (same master
    /// key); the old passphrase stops working immediately.
    pub async fn rotate_passphrase(
        &self,
        actor: &Principal,
        new_passphrase: &str,
        params: KdfParams,
        now: i64,
    ) -> Result<(), VaultError> {
        Self::require_owner(actor)?;
        let master = self.master_copy()?;
        let salt = random_bytes(16);
        let kek = derive_kek(new_passphrase, &salt, params)?;
        let wrapped = seal_with_key(&kek, HEADER_AAD, &master)?;
        self.store
            .put_vault_header(&Self::header_json(params, &salt, &wrapped), now)
            .await?;
        Ok(())
    }

    /// Set (or replace) one origin-bound secret. Owner-only;
    /// requires the vault unlocked; the value is sealed before it
    /// touches the store and never logged.
    #[allow(clippy::too_many_arguments)]
    pub async fn set_secret(
        &self,
        actor: &Principal,
        alias: &str,
        key_name: &str,
        value: &str,
        origins: &[String],
        now: i64,
    ) -> Result<SecretDescribe, VaultError> {
        Self::require_owner(actor)?;
        if alias.is_empty() || key_name.is_empty() {
            return Err(VaultError::InvalidRequest(
                "alias and key must not be empty".to_string(),
            ));
        }
        if origins.is_empty() {
            return Err(VaultError::InvalidRequest(
                "at least one bound origin is required".to_string(),
            ));
        }
        if value.is_empty() {
            return Err(VaultError::InvalidRequest(
                "secret value must not be empty".to_string(),
            ));
        }
        let master = self.master_copy()?;
        let context = secret_context(alias, key_name);
        let key = Zeroizing::new(subkey(&master, &context));
        let sealed = seal_with_key(&key, &context, value.as_bytes())?;
        let fingerprint = sha256_hex(&sealed);
        let created_at = match self.store.get_vault_secret(alias, key_name).await? {
            Some(existing) => existing.created_at,
            None => now,
        };
        let rec = VaultSecretRecord {
            alias: alias.to_string(),
            key_name: key_name.to_string(),
            owner_principal_id: self.owner_id.clone(),
            origins: origins.to_vec(),
            fingerprint,
            sealed,
            created_at,
            updated_at: now,
        };
        self.store.put_vault_secret(&rec).await?;
        Ok(describe(&rec))
    }

    /// Describe one secret by reference (no value, works locked).
    pub async fn describe_secret(
        &self,
        alias: &str,
        key_name: &str,
    ) -> Result<Option<SecretDescribe>, VaultError> {
        Ok(self
            .store
            .get_vault_secret(alias, key_name)
            .await?
            .as_ref()
            .map(describe))
    }

    /// List secret references (describe-only). Owner-only at the
    /// management layer.
    pub async fn list_secrets(&self, actor: &Principal) -> Result<Vec<SecretDescribe>, VaultError> {
        Self::require_owner(actor)?;
        Ok(self
            .store
            .list_vault_secrets()
            .await?
            .iter()
            .map(describe)
            .collect())
    }

    /// Delete one secret by reference. Owner-only.
    pub async fn delete_secret(
        &self,
        actor: &Principal,
        alias: &str,
        key_name: &str,
    ) -> Result<bool, VaultError> {
        Self::require_owner(actor)?;
        Ok(self.store.delete_vault_secret(alias, key_name).await?)
    }

    /// Mint a one-time lease (see [`CredentialProvider`]).
    pub async fn lease(
        &self,
        alias: &str,
        key_name: &str,
        origin: &str,
        now: i64,
    ) -> Result<LeasedSecret, VaultError> {
        let master = self.master_copy()?;
        let rec = self
            .store
            .get_vault_secret(alias, key_name)
            .await?
            .ok_or(VaultError::NotFound)?;
        if !rec.origins.iter().any(|o| o == origin) {
            return Err(VaultError::OriginMismatch);
        }
        let context = secret_context(alias, key_name);
        let key = Zeroizing::new(subkey(&master, &context));
        let plaintext = unseal_with_key(&key, &context, &rec.sealed)?;
        let value = String::from_utf8(plaintext).map_err(|_| VaultError::SealedOpenFailed)?;
        Ok(LeasedSecret {
            alias: alias.to_string(),
            key_name: key_name.to_string(),
            origin: origin.to_string(),
            lease_id: format!("lea_{}", random_hex(10)),
            expires_at: now + LEASE_TTL_SECS,
            fingerprint: rec.fingerprint.clone(),
            value: SecretValue(Zeroizing::new(value)),
        })
    }

    /// Create a profile (owner-only). The IndexedDB flag is a label
    /// only: default off, and Batch 2 implements no IndexedDB
    /// restore — it is never part of any capability claim.
    pub async fn create_profile(
        &self,
        actor: &Principal,
        name: &str,
        credentialed: bool,
        experimental_indexeddb: bool,
        now: i64,
    ) -> Result<ProfileMeta, VaultError> {
        Self::require_owner(actor)?;
        if name.is_empty() {
            return Err(VaultError::InvalidRequest(
                "profile name must not be empty".to_string(),
            ));
        }
        if self.store.get_profile(name).await?.is_some() {
            return Err(VaultError::InvalidRequest(format!(
                "profile name '{name}' already exists"
            )));
        }
        let rec = ProfileRecord {
            id: format!("prof_{}", random_hex(10)),
            name: name.to_string(),
            owner_principal_id: self.owner_id.clone(),
            credentialed,
            experimental_indexeddb,
            sealed_state: None,
            snapshot_version: 0,
            created_at: now,
            updated_at: now,
        };
        self.store.create_profile(&rec).await?;
        Ok(meta(&rec))
    }

    /// Profile metadata by id or name (describe-only, works locked).
    pub async fn profile_meta(&self, id_or_name: &str) -> Result<Option<ProfileMeta>, VaultError> {
        Ok(self.store.get_profile(id_or_name).await?.as_ref().map(meta))
    }

    /// List profile metadata (owner-only at the management layer).
    pub async fn list_profiles(&self, actor: &Principal) -> Result<Vec<ProfileMeta>, VaultError> {
        Self::require_owner(actor)?;
        Ok(self.store.list_profiles().await?.iter().map(meta).collect())
    }

    /// Grant a principal mount access to a profile (owner-only).
    pub async fn grant_profile(
        &self,
        actor: &Principal,
        profile_id: &str,
        principal_id: &str,
    ) -> Result<(), VaultError> {
        Self::require_owner(actor)?;
        if self.store.get_profile(profile_id).await?.is_none() {
            return Err(VaultError::NotFound);
        }
        self.store
            .grant_profile_principal(profile_id, principal_id)
            .await?;
        Ok(())
    }

    /// Mount authorisation: owner-kind principals pass; otherwise
    /// the profile owner or an ACL-granted principal.
    pub async fn allows_mount(
        &self,
        profile_id: &str,
        principal: &Principal,
    ) -> Result<bool, VaultError> {
        if principal.kind == PrincipalKind::Owner {
            return Ok(true);
        }
        let Some(rec) = self.store.get_profile(profile_id).await? else {
            return Ok(false);
        };
        if rec.owner_principal_id == principal.id {
            return Ok(true);
        }
        Ok(self
            .store
            .profile_principals(&rec.id)
            .await?
            .iter()
            .any(|p| p == &principal.id))
    }

    /// Unseal a profile's saved storage state (host memory only).
    pub async fn load_profile_state(
        &self,
        profile_id: &str,
    ) -> Result<Option<Vec<u8>>, VaultError> {
        let master = self.master_copy()?;
        let rec = self
            .store
            .get_profile(profile_id)
            .await?
            .ok_or(VaultError::NotFound)?;
        let Some(sealed) = &rec.sealed_state else {
            return Ok(None);
        };
        let context = profile_context(&rec.id);
        let key = Zeroizing::new(subkey(&master, &context));
        Ok(Some(unseal_with_key(&key, &context, sealed)?))
    }

    /// Seal and store storage-state bytes; returns snapshot version.
    pub async fn save_profile_state(
        &self,
        profile_id: &str,
        plaintext: &[u8],
        now: i64,
    ) -> Result<i64, VaultError> {
        let master = self.master_copy()?;
        let rec = self
            .store
            .get_profile(profile_id)
            .await?
            .ok_or(VaultError::NotFound)?;
        let context = profile_context(&rec.id);
        let key = Zeroizing::new(subkey(&master, &context));
        let sealed = seal_with_key(&key, &context, plaintext)?;
        Ok(self.store.put_profile_state(&rec.id, &sealed, now).await?)
    }
}

#[async_trait]
impl<S: VaultStore + Send + Sync + 'static> CredentialProvider for VaultService<S> {
    async fn lease_credential(
        &self,
        alias: &str,
        key_name: &str,
        origin: &str,
        now: i64,
    ) -> Result<LeasedSecret, VaultError> {
        self.lease(alias, key_name, origin, now).await
    }

    fn vault_unlocked(&self) -> bool {
        self.is_unlocked()
    }
}

#[async_trait]
impl<S: VaultStore + Send + Sync + 'static> ProfileProvider for VaultService<S> {
    async fn profile_meta(&self, id_or_name: &str) -> Result<Option<ProfileMeta>, VaultError> {
        self.profile_meta(id_or_name).await
    }

    async fn profile_allows_mount(
        &self,
        profile_id: &str,
        principal: &Principal,
    ) -> Result<bool, VaultError> {
        self.allows_mount(profile_id, principal).await
    }

    async fn load_profile_state(&self, profile_id: &str) -> Result<Option<Vec<u8>>, VaultError> {
        self.load_profile_state(profile_id).await
    }

    async fn save_profile_state(
        &self,
        profile_id: &str,
        plaintext: &[u8],
        now: i64,
    ) -> Result<i64, VaultError> {
        self.save_profile_state(profile_id, plaintext, now).await
    }
}

/// Current unix time (store convention re-export for callers).
pub fn now() -> i64 {
    now_unix()
}
