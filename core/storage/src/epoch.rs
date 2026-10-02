//! Durable storage for a device's *current* epoch (number + secret) —
//! unlike `items`/`membership`, this isn't a replayable event log: there's
//! nothing to merge, it's just "what's the most recent value," so it's a
//! single row, overwritten in place whenever the epoch changes (rotation,
//! pairing, or catch-up — see `stash_crdt::rotation`/`pairing`/`envelope`).
//!
//! `secret` is the group's actual shared `epoch_secret` — arguably the most
//! sensitive plaintext this device ever holds, since it derives both the
//! content-decryption key and the mailbox-token key for the whole group
//! (technical.md section 9.2). It's AEAD-sealed under the caller-supplied
//! `StorageKey` before it touches disk, same construction as `items`. The
//! epoch *number* stays plaintext — it's a bare counter, not sensitive on
//! its own.

use std::sync::Mutex;

use rusqlite::{params, Connection};

use crate::{StorageError, StorageKey};

/// See the identical comment on `ItemOpStore::conn` in `items.rs` — same
/// `Engine: Sync` requirement, same fix, same "not actually contended"
/// caveat.
pub struct EpochStore {
    conn: Mutex<Connection>,
    key: StorageKey,
}

impl EpochStore {
    pub fn open(path: impl AsRef<std::path::Path>, key: StorageKey) -> Result<Self, StorageError> {
        let conn = Connection::open(path)?;
        Self::init(conn, key)
    }

    pub fn open_in_memory(key: StorageKey) -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn, key)
    }

    fn init(conn: Connection, key: StorageKey) -> Result<Self, StorageError> {
        crate::ensure_columns(&conn, "epoch_state", &["id", "epoch", "nonce", "ciphertext"])?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS epoch_state (
                id         INTEGER PRIMARY KEY CHECK (id = 0),
                epoch      INTEGER NOT NULL,
                nonce      BLOB NOT NULL,
                ciphertext BLOB NOT NULL
            );",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
            key,
        })
    }

    /// Overwrites the stored epoch. Idempotent to call repeatedly with the
    /// same value (e.g. re-saving after every mutation, unconditionally).
    pub fn save(&self, epoch: u64, secret: &[u8; 32]) -> Result<(), StorageError> {
        let (nonce, ciphertext) = crate::seal(&self.key, secret)?;
        self.conn.lock().unwrap().execute(
            "INSERT INTO epoch_state (id, epoch, nonce, ciphertext) VALUES (0, ?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET epoch = excluded.epoch, nonce = excluded.nonce, ciphertext = excluded.ciphertext",
            params![epoch as i64, nonce.to_vec(), ciphertext],
        )?;
        Ok(())
    }

    /// `None` if no epoch has ever been saved (a device that hasn't
    /// finished pairing yet).
    pub fn load(&self) -> Result<Option<(u64, [u8; 32])>, StorageError> {
        let row: Option<(i64, Vec<u8>, Vec<u8>)> = self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT epoch, nonce, ciphertext FROM epoch_state WHERE id = 0", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })?;

        let Some((epoch, nonce, ciphertext)) = row else {
            return Ok(None);
        };
        let plaintext = crate::open(&self.key, &nonce, &ciphertext)?;
        let secret: [u8; 32] = plaintext.try_into().map_err(|_| StorageError::Malformed)?;
        Ok(Some((epoch as u64, secret)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: StorageKey = [1u8; 32];
    const OTHER_KEY: StorageKey = [2u8; 32];

    #[test]
    fn load_before_any_save_is_none() {
        let store = EpochStore::open_in_memory(KEY).unwrap();
        assert_eq!(store.load().unwrap(), None);
    }

    #[test]
    fn save_then_load_roundtrips() {
        let store = EpochStore::open_in_memory(KEY).unwrap();
        store.save(3, &[7u8; 32]).unwrap();
        assert_eq!(store.load().unwrap(), Some((3, [7u8; 32])));
    }

    #[test]
    fn save_overwrites_the_previous_value() {
        let store = EpochStore::open_in_memory(KEY).unwrap();
        store.save(1, &[1u8; 32]).unwrap();
        store.save(2, &[2u8; 32]).unwrap();
        assert_eq!(store.load().unwrap(), Some((2, [2u8; 32])));
    }

    /// The whole point of this module: the group's epoch secret must not be
    /// recoverable from the raw on-disk file without the key.
    #[test]
    fn epoch_secret_is_not_present_as_plaintext_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("epoch.sqlite3");
        let secret = *b"a very specific greppable secret"; // 32 bytes

        {
            let store = EpochStore::open(&path, KEY).unwrap();
            store.save(1, &secret).unwrap();
        }

        let raw = std::fs::read(&path).unwrap();
        assert!(
            !raw.windows(secret.len()).any(|w| w == secret),
            "epoch secret must not appear as plaintext bytes in the SQLite file"
        );
    }

    #[test]
    fn wrong_key_fails_to_decrypt_rather_than_silently_returning_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("epoch.sqlite3");

        {
            let store = EpochStore::open(&path, KEY).unwrap();
            store.save(1, &[9u8; 32]).unwrap();
        }

        let store = EpochStore::open(&path, OTHER_KEY).unwrap();
        assert!(matches!(store.load(), Err(StorageError::Crypto(_))));
    }

    #[test]
    fn persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("epoch.sqlite3");

        {
            let store = EpochStore::open(&path, KEY).unwrap();
            store.save(5, &[9u8; 32]).unwrap();
        }

        let store = EpochStore::open(&path, KEY).unwrap();
        assert_eq!(store.load().unwrap(), Some((5, [9u8; 32])));
    }
}
