//! Append-only SQLite log of `ItemOp`s, replayed into `stash_crdt::ItemLog` on load.
//! Each op is encoded and sealed whole under the `StorageKey`; only `seq` is plaintext.
//! `FORMAT_VERSION` is kept in SQLite's `user_version`, since an old database
//! would otherwise only fail once its rows don't decode.

use std::collections::HashSet;
use std::sync::Mutex;

use rusqlite::{Connection, params};
use stash_schema::{ItemId, ItemOp, wire};

use crate::{StorageError, StorageKey};

/// Bumped whenever the encoding of a stored `ItemOp` changes. No migration:
/// an older database is reported as `IncompatibleSchema`.
pub const FORMAT_VERSION: i64 = 3;

/// The mutex only makes the store `Sync`, which `Engine` needs. Access is
/// already serialized by the owning `Engine`.
pub struct ItemOpStore {
    conn: Mutex<Connection>,
    key: StorageKey,
}

impl ItemOpStore {
    pub fn open(path: impl AsRef<std::path::Path>, key: StorageKey) -> Result<Self, StorageError> {
        let conn = Connection::open(path)?;
        Self::init(conn, key)
    }

    pub fn open_in_memory(key: StorageKey) -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn, key)
    }

    fn init(conn: Connection, key: StorageKey) -> Result<Self, StorageError> {
        crate::ensure_columns(&conn, "item_ops", &["seq", "nonce", "ciphertext"])?;
        let exists: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'item_ops')",
            [],
            |row| row.get(0),
        )?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if exists && version != FORMAT_VERSION {
            return Err(StorageError::IncompatibleSchema { table: "item_ops" });
        }
        conn.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS item_ops (
                seq        INTEGER PRIMARY KEY AUTOINCREMENT,
                nonce      BLOB NOT NULL,
                ciphertext BLOB NOT NULL
            );
            PRAGMA user_version = {FORMAT_VERSION};"
        ))?;
        // Freed pages are zeroed, so a forgotten item can't be read back from the file.
        conn.execute_batch("PRAGMA secure_delete = ON;")?;
        Ok(Self {
            conn: Mutex::new(conn),
            key,
        })
    }

    pub fn append(&self, op: &ItemOp) -> Result<(), StorageError> {
        let plaintext = wire::encode(op).map_err(|_| StorageError::Malformed)?;
        let (nonce, ciphertext) = crate::seal(&self.key, &plaintext)?;
        self.conn.lock().unwrap().execute(
            "INSERT INTO item_ops (nonce, ciphertext) VALUES (?1, ?2)",
            params![nonce.to_vec(), ciphertext],
        )?;
        Ok(())
    }

    /// Deletes every `Add` of these items, so their text and attachment keys leave the disk.
    /// Any `Remove` stays.
    pub fn forget_items(&self, item_ids: &HashSet<ItemId>) -> Result<(), StorageError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT seq, nonce, ciphertext FROM item_ops ORDER BY seq ASC")?;
        let rows: Vec<(i64, Vec<u8>, Vec<u8>)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);

        let tx = conn.unchecked_transaction()?;
        for (seq, nonce, ciphertext) in rows {
            let plaintext = crate::open(&self.key, &nonce, &ciphertext)?;
            let op: ItemOp = wire::decode(&plaintext).map_err(|_| StorageError::Malformed)?;
            let item_id = match &op {
                ItemOp::Add(item) => Some(item.item_id),
                ItemOp::Retime { item_id, .. } => Some(*item_id),
                _ => None,
            };
            if item_id.is_some_and(|item_id| item_ids.contains(&item_id)) {
                tx.execute("DELETE FROM item_ops WHERE seq = ?1", params![seq])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// In append order.
    pub fn all_ops(&self) -> Result<Vec<ItemOp>, StorageError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT nonce, ciphertext FROM item_ops ORDER BY seq ASC")?;
        let rows: Vec<(Vec<u8>, Vec<u8>)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);
        drop(conn);

        rows.into_iter()
            .map(|(nonce, ciphertext)| {
                let plaintext = crate::open(&self.key, &nonce, &ciphertext)?;
                wire::decode(&plaintext).map_err(|_| StorageError::Malformed)
            })
            .collect()
    }

    pub fn len(&self) -> Result<u64, StorageError> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM item_ops", [], |row| row.get(0))
            .map(|n: i64| n as u64)?)
    }

    pub fn is_empty(&self) -> Result<bool, StorageError> {
        Ok(self.len()? == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stash_schema::{Attachment, HlcTimestamp, ItemId, StashItem};

    const KEY: StorageKey = [1u8; 32];
    const OTHER_KEY: StorageKey = [2u8; 32];

    fn item(item_id: ItemId, created_at: HlcTimestamp, modified_at: HlcTimestamp, text: &str) -> StashItem {
        StashItem {
            item_id,
            created_at,
            modified_at,
            text: text.to_string(),
            attachments: Vec::new(),
            group_id: None,
            expires_at: None,
        }
    }

    #[test]
    fn forget_items_drops_their_adds_and_keeps_the_rest() {
        let store = ItemOpStore::open_in_memory(KEY).unwrap();
        store.append(&ItemOp::Add(item([1; 16], 1, 1, "gone"))).unwrap();
        store.append(&ItemOp::Add(item([2; 16], 2, 2, "kept"))).unwrap();
        store.append(&ItemOp::Add(item([1; 16], 1, 3, "gone, edited"))).unwrap();
        store
            .append(&ItemOp::Remove {
                item_id: [1; 16],
                tombstone_at: 4,
            })
            .unwrap();

        store.forget_items(&HashSet::from([[1u8; 16]])).unwrap();

        let ops = store.all_ops().unwrap();
        assert_eq!(ops.len(), 2);
        assert!(matches!(&ops[0], ItemOp::Add(i) if i.text == "kept"));
        assert!(matches!(&ops[1], ItemOp::Remove { item_id, .. } if *item_id == [1; 16]));
    }

    #[test]
    fn opening_a_pre_encryption_database_is_an_incompatible_schema_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("items.sqlite3");
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE item_ops (
                    seq INTEGER PRIMARY KEY AUTOINCREMENT,
                    kind INTEGER NOT NULL,
                    item_id BLOB NOT NULL
                );",
            )
            .unwrap();

        let err = ItemOpStore::open(&path, KEY)
            .err()
            .expect("old layout must be rejected");
        assert!(matches!(err, StorageError::IncompatibleSchema { table: "item_ops" }));
    }

    #[test]
    fn opening_a_database_with_an_older_item_format_is_an_incompatible_schema_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("items.sqlite3");
        // Same columns as today, but no format version.
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE item_ops (
                    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
                    nonce      BLOB NOT NULL,
                    ciphertext BLOB NOT NULL
                );",
            )
            .unwrap();

        let err = ItemOpStore::open(&path, KEY)
            .err()
            .expect("old format must be rejected");
        assert!(matches!(err, StorageError::IncompatibleSchema { table: "item_ops" }));
    }

    #[test]
    fn reopening_a_current_database_is_fine() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("items.sqlite3");
        ItemOpStore::open(&path, KEY).unwrap();
        ItemOpStore::open(&path, KEY).unwrap();
    }

    #[test]
    fn append_and_replay_roundtrip() {
        let store = ItemOpStore::open_in_memory(KEY).unwrap();
        let id = [1u8; 16];
        let add = ItemOp::Add(item(id, 100, 100, "hello"));
        let remove = ItemOp::Remove {
            item_id: id,
            tombstone_at: 200,
        };

        store.append(&add).unwrap();
        store.append(&remove).unwrap();

        let ops = store.all_ops().unwrap();
        assert_eq!(ops, vec![add, remove]);
    }

    #[test]
    fn replaying_into_a_fresh_item_log_reproduces_resolved_state() {
        let store = ItemOpStore::open_in_memory(KEY).unwrap();
        let id = [2u8; 16];
        store.append(&ItemOp::Add(item(id, 100, 100, "v1"))).unwrap();
        store.append(&ItemOp::Add(item(id, 100, 200, "v2"))).unwrap();

        let mut log = stash_crdt::ItemLog::new();
        for op in store.all_ops().unwrap() {
            log.apply(op);
        }
        assert_eq!(log.get(&id).unwrap().text, "v2");
    }

    #[test]
    fn attachments_roundtrip() {
        let store = ItemOpStore::open_in_memory(KEY).unwrap();
        let id = [3u8; 16];
        let item = StashItem {
            item_id: id,
            created_at: 100,
            modified_at: 100,
            text: "two photos".to_string(),
            attachments: vec![
                Attachment {
                    name: "a.png".to_string(),
                    mime_type: "image/png".to_string(),
                    size_bytes: 12345,
                    blob_id: [7u8; 32],
                    blob_key: [9u8; 32],
                    preview: Some(vec![1, 2, 3]),
                },
                Attachment {
                    name: "b.png".to_string(),
                    mime_type: "image/png".to_string(),
                    size_bytes: 6789,
                    blob_id: [8u8; 32],
                    blob_key: [10u8; 32],
                    preview: None,
                },
            ],
            group_id: Some([4u8; 16]),
            expires_at: None,
        };
        store.append(&ItemOp::Add(item.clone())).unwrap();

        let ops = store.all_ops().unwrap();
        assert_eq!(ops, vec![ItemOp::Add(item)]);
    }

    #[test]
    fn persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("items.sqlite3");
        let id = [4u8; 16];

        {
            let store = ItemOpStore::open(&path, KEY).unwrap();
            store.append(&ItemOp::Add(item(id, 100, 100, "persisted"))).unwrap();
        }

        let store = ItemOpStore::open(&path, KEY).unwrap();
        assert_eq!(store.len().unwrap(), 1);
        assert_eq!(
            store.all_ops().unwrap()[0],
            ItemOp::Add(item(id, 100, 100, "persisted"))
        );
    }

    #[test]
    fn item_content_is_not_present_as_plaintext_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("items.sqlite3");
        let id = [5u8; 16];
        let secret_text = "a very specific and greppable secret";

        {
            let store = ItemOpStore::open(&path, KEY).unwrap();
            store.append(&ItemOp::Add(item(id, 100, 100, secret_text))).unwrap();
        }

        let raw = std::fs::read(&path).unwrap();
        let needle = secret_text.as_bytes();
        assert!(
            !raw.windows(needle.len()).any(|w| w == needle),
            "item content must not appear as plaintext bytes in the SQLite file"
        );
    }

    #[test]
    fn wrong_key_fails_to_decrypt_rather_than_silently_returning_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("items.sqlite3");
        let id = [6u8; 16];

        {
            let store = ItemOpStore::open(&path, KEY).unwrap();
            store.append(&ItemOp::Add(item(id, 100, 100, "hello"))).unwrap();
        }

        let store = ItemOpStore::open(&path, OTHER_KEY).unwrap();
        assert!(matches!(store.all_ops(), Err(StorageError::Crypto(_))));
    }
}
