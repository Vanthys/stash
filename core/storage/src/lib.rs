//! Local persistence: SQLite op logs for items and membership, the current
//! and previous epoch, what transports each member uses, and a
//! content-addressed blob store. No merge logic; ops are replayed
//! through stash-crdt.
//!
//! `items`, `epoch`, `pair_requests` and `thumbnails` are encrypted at rest under a `StorageKey`.
//! `membership` is public protocol data, `transports` only says how members
//! sync, and blobs are already ciphertext.

use stash_crypto::CryptoError;

pub mod blobs;
pub mod epoch;
pub mod items;
pub mod membership;
pub mod pair_requests;
pub mod thumbnails;
pub mod transports;

pub use blobs::{BlobStore, BlobWriter};
pub use epoch::EpochStore;
pub use items::ItemOpStore;
pub use membership::MembershipOpStore;
pub use pair_requests::PairRequestStore;
pub use thumbnails::ThumbnailStore;
pub use transports::TransportsStore;

/// Local-only at-rest key. Never shared with peers.
pub type StorageKey = [u8; 32];

#[derive(Debug)]
pub enum StorageError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    /// Wrong `StorageKey` or a tampered row.
    Crypto(CryptoError),
    /// Decrypted, but the plaintext didn't decode.
    Malformed,
    /// Table exists in an older layout. No migration; the app offers a local data reset.
    IncompatibleSchema {
        table: &'static str,
    },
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
            StorageError::Io(e) => write!(f, "storage file error: {e}"),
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

/// Fails if `table` exists but lacks a `required` column. Run before
/// `CREATE TABLE IF NOT EXISTS`, which would otherwise keep the old layout.
pub(crate) fn ensure_columns(
    conn: &rusqlite::Connection,
    table: &'static str,
    required: &[&str],
) -> Result<(), StorageError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let existing: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<_, _>>()?;
    if existing.is_empty() || required.iter().all(|c| existing.iter().any(|e| e == c)) {
        Ok(())
    } else {
        Err(StorageError::IncompatibleSchema { table })
    }
}

/// Seals with a fresh random nonce. Returns `(nonce, ciphertext)`.
pub(crate) fn seal(key: &StorageKey, plaintext: &[u8]) -> Result<([u8; 12], Vec<u8>), StorageError> {
    let nonce = stash_crypto::random_nonce();
    let ciphertext = stash_crypto::aead_seal(key, &nonce, plaintext)?;
    Ok((nonce, ciphertext))
}

pub(crate) fn open(key: &StorageKey, nonce: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, StorageError> {
    let nonce: [u8; 12] = nonce.try_into().map_err(|_| StorageError::Malformed)?;
    Ok(stash_crypto::aead_open(key, &nonce, ciphertext)?)
}
