//! stash-storage: local persistence — SQLite for the item log and the
//! membership log (both durable, replayable event logs — see `items`/
//! `membership`), a single-row store for the current epoch (`epoch` — not
//! a log, since there's nothing to merge, just "what's most recent"), and a
//! content-addressed local blob disk store for inlined/attached content
//! (`blobs`).
//!
//! This crate deliberately has no merge/CRDT logic of its own — that lives in
//! `stash-crdt`. Storage just remembers what happened and can play it back.
//!
//! `items` and `epoch` hold real secrets (item content, attachment blob
//! keys, and the group's current `epoch_secret` itself) and are encrypted at
//! rest under a caller-supplied `StorageKey` — see `items`' and `epoch`'s
//! module docs for the on-disk shape (`seal`/`open` below is the shared
//! construction both use). `membership` isn't encrypted: device ids/public
//! keys/signatures are already broadcast, non-confidential by protocol
//! design, so encrypting that table would add cost with no confidentiality
//! benefit. `blobs` is unaffected — attachment bytes on disk are already
//! ciphertext, sealed under their own single-use `blob_key` (technical.md
//! section 4), independent of local-storage-at-rest entirely.

use stash_crypto::CryptoError;

pub mod blobs;
pub mod epoch;
pub mod items;
pub mod membership;

pub use blobs::BlobStore;
pub use epoch::EpochStore;
pub use items::ItemOpStore;
pub use membership::MembershipOpStore;

/// The local-only AEAD key `items`/`epoch` encrypt under. Never transmitted,
/// never shared with peers — unrelated to any `EpochState::secret` (the
/// *group's* key material). Callers are expected to source this from
/// wherever they already keep other local secrets (e.g. the platform
/// keychain via the same path a device's own identity keys go through).
pub type StorageKey = [u8; 32];

/// Failure reading or writing an encrypted store (`items`/`epoch`).
#[derive(Debug)]
pub enum StorageError {
    Sqlite(rusqlite::Error),
    /// AEAD open failed — wrong `StorageKey`, or a tampered/corrupted row.
    Crypto(CryptoError),
    /// Decrypted successfully, but the plaintext didn't decode as the
    /// expected type — a corrupted row that isn't a crypto failure per se
    /// (e.g. truncated bytes with a coincidentally-valid AEAD tag chain is
    /// not feasible, but a schema/version mismatch after a future format
    /// change is a real possible cause).
    Malformed,
    /// An existing database file has a table in an older, incompatible
    /// layout (e.g. the plaintext columns from before local encryption at
    /// rest) — `CREATE TABLE IF NOT EXISTS` would leave it as-is and every
    /// later query would fail with an opaque "no such column". There's no
    /// in-place migration; the app offers "Reset local data" instead, since
    /// a paired device gets its items back from the rest of its group.
    IncompatibleSchema { table: &'static str },
}

impl From<rusqlite::Error> for StorageError {
    fn from(e: rusqlite::Error) -> Self {
        StorageError::Sqlite(e)
    }
}

impl From<CryptoError> for StorageError {
    fn from(e: CryptoError) -> Self {
        StorageError::Crypto(e)
    }
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StorageError::Sqlite(e) => write!(f, "storage error: {e}"),
            StorageError::Crypto(e) => write!(f, "storage decryption error: {e}"),
            StorageError::Malformed => write!(f, "decrypted storage row did not decode as expected"),
            StorageError::IncompatibleSchema { table } => write!(
                f,
                "local data was created by an older, incompatible version of Stash (table `{table}`); reset local data on this device to continue"
            ),
        }
    }
}

impl std::error::Error for StorageError {}

/// Fails with `IncompatibleSchema` if `table` already exists but is missing
/// any of `required` columns; a missing table is fine (it's about to be
/// created). Run before each store's `CREATE TABLE IF NOT EXISTS`.
pub(crate) fn ensure_columns(
    conn: &rusqlite::Connection,
    table: &'static str,
    required: &[&str],
) -> Result<(), StorageError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let existing: Vec<String> = stmt.query_map([], |row| row.get::<_, String>(1))?.collect::<Result<_, _>>()?;
    if existing.is_empty() || required.iter().all(|c| existing.iter().any(|e| e == c)) {
        Ok(())
    } else {
        Err(StorageError::IncompatibleSchema { table })
    }
}

/// Encrypts `plaintext` (the `wire::encode`d form of whatever's being
/// stored) under `key` with a fresh random nonce, returning `(nonce,
/// ciphertext)` ready to insert as two `BLOB` columns. Shared by `items`
/// and `epoch` so both stores use the same construction.
pub(crate) fn seal(key: &StorageKey, plaintext: &[u8]) -> Result<([u8; 12], Vec<u8>), StorageError> {
    let nonce = stash_crypto::random_nonce();
    let ciphertext = stash_crypto::aead_seal(key, &nonce, plaintext)?;
    Ok((nonce, ciphertext))
}

/// Inverse of `seal`.
pub(crate) fn open(key: &StorageKey, nonce: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, StorageError> {
    let nonce: [u8; 12] = nonce.try_into().map_err(|_| StorageError::Malformed)?;
    Ok(stash_crypto::aead_open(key, &nonce, ciphertext)?)
}
