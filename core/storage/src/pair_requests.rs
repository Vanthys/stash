//! The secrets of the request codes an unpaired device showed, so a joiner
//! that restarts still answers a member that scanned one. Secrets are sealed
//! under the `StorageKey`; creation times are plaintext.

use std::sync::Mutex;

use rusqlite::{Connection, params};

use crate::{StorageError, StorageKey};

const TABLE: &str = "pair_requests";

pub struct PairRequestStore {
    conn: Mutex<Connection>,
    key: StorageKey,
}

impl PairRequestStore {
    pub fn open(path: impl AsRef<std::path::Path>, key: StorageKey) -> Result<Self, StorageError> {
        Self::init(Connection::open(path)?, key)
    }

    pub fn open_in_memory(key: StorageKey) -> Result<Self, StorageError> {
        Self::init(Connection::open_in_memory()?, key)
    }

    fn init(conn: Connection, key: StorageKey) -> Result<Self, StorageError> {
        crate::ensure_columns(&conn, TABLE, &["created_at", "nonce", "ciphertext"])?;
        conn.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS {TABLE} (
                created_at INTEGER NOT NULL,
                nonce      BLOB NOT NULL,
                ciphertext BLOB NOT NULL
            );"
        ))?;
        Ok(Self {
            conn: Mutex::new(conn),
            key,
        })
    }

    pub fn add(&self, secret: &[u8; 32], created_at: u64) -> Result<(), StorageError> {
        let (nonce, ciphertext) = crate::seal(&self.key, secret)?;
        self.conn.lock().unwrap().execute(
            &format!("INSERT INTO {TABLE} (created_at, nonce, ciphertext) VALUES (?1, ?2, ?3)"),
            params![created_at as i64, nonce.to_vec(), ciphertext],
        )?;
        Ok(())
    }

    /// Every secret with its creation time, oldest first.
    pub fn all(&self) -> Result<Vec<([u8; 32], u64)>, StorageError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT created_at, nonce, ciphertext FROM {TABLE} ORDER BY created_at, rowid"
        ))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(created_at, nonce, ciphertext)| {
                let plaintext = crate::open(&self.key, &nonce, &ciphertext)?;
                let secret: [u8; 32] = plaintext.try_into().map_err(|_| StorageError::Malformed)?;
                Ok((secret, created_at as u64))
            })
            .collect()
    }

    /// Drops the secrets created before `cutoff`.
    pub fn remove_before(&self, cutoff: u64) -> Result<(), StorageError> {
        self.conn.lock().unwrap().execute(
            &format!("DELETE FROM {TABLE} WHERE created_at < ?1"),
            params![cutoff as i64],
        )?;
        Ok(())
    }

    pub fn clear(&self) -> Result<(), StorageError> {
        self.conn.lock().unwrap().execute(&format!("DELETE FROM {TABLE}"), [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: StorageKey = [1u8; 32];

    #[test]
    fn secrets_survive_reopening_oldest_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pair_requests.sqlite3");
        let store = PairRequestStore::open(&path, KEY).unwrap();
        store.add(&[2u8; 32], 20).unwrap();
        store.add(&[1u8; 32], 10).unwrap();
        drop(store);

        let store = PairRequestStore::open(&path, KEY).unwrap();
        assert_eq!(store.all().unwrap(), vec![([1u8; 32], 10), ([2u8; 32], 20)]);
    }

    #[test]
    fn remove_before_keeps_newer_secrets() {
        let store = PairRequestStore::open_in_memory(KEY).unwrap();
        store.add(&[1u8; 32], 10).unwrap();
        store.add(&[2u8; 32], 20).unwrap();
        store.remove_before(20).unwrap();
        assert_eq!(store.all().unwrap(), vec![([2u8; 32], 20)]);
        store.clear().unwrap();
        assert!(store.all().unwrap().is_empty());
    }

    #[test]
    fn wrong_key_fails_to_open_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pair_requests.sqlite3");
        PairRequestStore::open(&path, KEY).unwrap().add(&[1u8; 32], 10).unwrap();
        let other = PairRequestStore::open(&path, [2u8; 32]).unwrap();
        assert!(matches!(other.all(), Err(StorageError::Crypto(_))));
    }
}
