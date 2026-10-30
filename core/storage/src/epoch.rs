//! The current epoch number and secret, and the one before it. Secrets are
//! sealed under the `StorageKey`; epoch numbers are plaintext.

use std::sync::Mutex;

use rusqlite::{Connection, params};

use crate::{StorageError, StorageKey};

/// One row each. The previous epoch finds members that missed a rotation.
const CURRENT: &str = "epoch_state";
const PREVIOUS: &str = "previous_epoch_state";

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
        for table in [CURRENT, PREVIOUS] {
            crate::ensure_columns(&conn, table, &["id", "epoch", "nonce", "ciphertext"])?;
            conn.execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS {table} (
                    id         INTEGER PRIMARY KEY CHECK (id = 0),
                    epoch      INTEGER NOT NULL,
                    nonce      BLOB NOT NULL,
                    ciphertext BLOB NOT NULL
                );"
            ))?;
        }
        Ok(Self {
            conn: Mutex::new(conn),
            key,
        })
    }

    pub fn save(&self, epoch: u64, secret: &[u8; 32]) -> Result<(), StorageError> {
        self.save_in(CURRENT, epoch, secret)
    }

    pub fn save_previous(&self, epoch: u64, secret: &[u8; 32]) -> Result<(), StorageError> {
        self.save_in(PREVIOUS, epoch, secret)
    }

    /// `None` until the device has paired.
    pub fn load(&self) -> Result<Option<(u64, [u8; 32])>, StorageError> {
        self.load_from(CURRENT)
    }

    /// `None` until the first rotation.
    pub fn load_previous(&self) -> Result<Option<(u64, [u8; 32])>, StorageError> {
        self.load_from(PREVIOUS)
    }

    fn save_in(&self, table: &str, epoch: u64, secret: &[u8; 32]) -> Result<(), StorageError> {
        let (nonce, ciphertext) = crate::seal(&self.key, secret)?;
        self.conn.lock().unwrap().execute(
            &format!(
                "INSERT INTO {table} (id, epoch, nonce, ciphertext) VALUES (0, ?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET epoch = excluded.epoch, nonce = excluded.nonce, ciphertext = excluded.ciphertext"
            ),
            params![epoch as i64, nonce.to_vec(), ciphertext],
        )?;
        Ok(())
    }

    fn load_from(&self, table: &str) -> Result<Option<(u64, [u8; 32])>, StorageError> {
        let row: Option<(i64, Vec<u8>, Vec<u8>)> = self
            .conn
            .lock()
            .unwrap()
            .query_row(
                &format!("SELECT epoch, nonce, ciphertext FROM {table} WHERE id = 0"),
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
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
    fn the_previous_epoch_is_kept_apart() {
        let store = EpochStore::open_in_memory(KEY).unwrap();
        assert_eq!(store.load_previous().unwrap(), None);
        store.save(2, &[2u8; 32]).unwrap();
        store.save_previous(1, &[1u8; 32]).unwrap();
        assert_eq!(store.load().unwrap(), Some((2, [2u8; 32])));
        assert_eq!(store.load_previous().unwrap(), Some((1, [1u8; 32])));
    }

    #[test]
    fn save_overwrites_the_previous_value() {
        let store = EpochStore::open_in_memory(KEY).unwrap();
        store.save(1, &[1u8; 32]).unwrap();
        store.save(2, &[2u8; 32]).unwrap();
        assert_eq!(store.load().unwrap(), Some((2, [2u8; 32])));
    }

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
