//! Durable append-only log of `ItemOp`s, backed by SQLite. This crate does
//! *not* re-implement OR-Set/LWW merge logic (that's `stash-crdt::items`) —
//! it just persists every op in the order it was applied and replays them
//! back, unresolved, on startup. Whoever reconstitutes state does so by
//! feeding every op through a fresh `stash_crdt::ItemLog`:
//!
//! ```ignore
//! let mut log = stash_crdt::ItemLog::new();
//! for op in item_store.all_ops()? {
//!     log.apply(op);
//! }
//! ```
//!
//! This keeps the merge semantics in exactly one place even as the on-disk
//! format stays a dumb, replayable event log — matching readme.md's framing
//! of the catalog as "a personal append-only event log".
//!
//! Every op is stored encrypted, not just its sensitive fields: the whole
//! `ItemOp` — `content_type`, `inline_payload`, and (for an attachment)
//! `attachment_blob_key`, the symmetric key that opens that attachment's
//! ciphertext on disk — is `wire::encode`d and AEAD-sealed as one blob under
//! the caller-supplied `StorageKey` (docs/roadmap.md's "desktop-only local
//! encryption at rest"). Only `seq` (an opaque, meaningless row order) stays
//! outside the ciphertext; nothing content-bearing is queryable in plaintext
//! SQL, so there's no per-field schema to keep in sync with `StashItem`.

use std::sync::Mutex;

use rusqlite::{params, Connection};
use stash_schema::{wire, ItemOp};

use crate::{StorageError, StorageKey};

/// `rusqlite::Connection` isn't `Sync` (it caches prepared statements in a
/// `RefCell`), but `Engine` needs to be — an `&Engine` shared reference
/// crosses `.await` points in `stash-engine::sync`, and the bridge/FRB layer
/// requires the resulting futures to be `Send`, which bounds on `Engine:
/// Sync`. The mutex here is purely a marker-trait fix, not a real
/// contention point: access is already serialized by the one `Engine`
/// (behind its own `Arc<Mutex<_>>`) that ever owns this store.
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
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS item_ops (
                seq        INTEGER PRIMARY KEY AUTOINCREMENT,
                nonce      BLOB NOT NULL,
                ciphertext BLOB NOT NULL
            );",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
            key,
        })
    }

    /// Appends one op to the durable log. Ops are never mutated or deleted —
    /// merge resolution happens only in the in-memory `ItemLog` that replays
    /// them.
    pub fn append(&self, op: &ItemOp) -> Result<(), StorageError> {
        let plaintext = wire::encode(op).map_err(|_| StorageError::Malformed)?;
        let (nonce, ciphertext) = crate::seal(&self.key, &plaintext)?;
        self.conn.lock().unwrap().execute(
            "INSERT INTO item_ops (nonce, ciphertext) VALUES (?1, ?2)",
            params![nonce.to_vec(), ciphertext],
        )?;
        Ok(())
    }

    /// Replays every op in the order it was appended.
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

    /// Number of ops persisted so far (mainly for tests/diagnostics).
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
    use stash_schema::{AttachmentRef, HlcTimestamp, ItemId, StashItem};

    const KEY: StorageKey = [1u8; 32];
    const OTHER_KEY: StorageKey = [2u8; 32];

    fn item(item_id: ItemId, created_at: HlcTimestamp, modified_at: HlcTimestamp, text: &str) -> StashItem {
        StashItem {
            item_id,
            created_at,
            modified_at,
            content_type: "text/plain".to_string(),
            inline_payload: text.as_bytes().to_vec(),
            attachment: None,
        }
    }

    /// A database from before local encryption at rest (plaintext columns,
    /// no `nonce`/`ciphertext`) must fail clearly on open, not later with an
    /// opaque "no such column".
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

        let err = ItemOpStore::open(&path, KEY).err().expect("old layout must be rejected");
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
        assert_eq!(log.get(&id).unwrap().inline_payload, b"v2");
    }

    #[test]
    fn attachment_ref_roundtrips() {
        let store = ItemOpStore::open_in_memory(KEY).unwrap();
        let id = [3u8; 16];
        let item = StashItem {
            item_id: id,
            created_at: 100,
            modified_at: 100,
            content_type: "image/png".to_string(),
            inline_payload: Vec::new(),
            attachment: Some(AttachmentRef {
                blob_id: [7u8; 32],
                size_bytes: 12345,
                blob_key: [9u8; 32],
                mime_type: "image/png".to_string(),
            }),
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
        assert_eq!(store.all_ops().unwrap()[0], ItemOp::Add(item(id, 100, 100, "persisted")));
    }

    /// The whole point of this module: item content must not be recoverable
    /// from the raw on-disk file without the key. Greps the actual database
    /// file bytes for the plaintext payload/content-type — the strongest
    /// version of this test, since it doesn't rely on trusting `all_ops`'
    /// own decryption path to prove anything about what's on disk.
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
