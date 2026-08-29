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

use std::sync::Mutex;

use rusqlite::{params, Connection};
use stash_schema::{AttachmentRef, HlcTimestamp, ItemId, ItemOp, StashItem};

/// `rusqlite::Connection` isn't `Sync` (it caches prepared statements in a
/// `RefCell`), but `Engine` needs to be — an `&Engine` shared reference
/// crosses `.await` points in `stash-engine::sync`, and the bridge/FRB layer
/// requires the resulting futures to be `Send`, which bounds on `Engine:
/// Sync`. The mutex here is purely a marker-trait fix, not a real
/// contention point: access is already serialized by the one `Engine`
/// (behind its own `Arc<Mutex<_>>`) that ever owns this store.
pub struct ItemOpStore {
    conn: Mutex<Connection>,
}

const ADD_KIND: i64 = 0;
const REMOVE_KIND: i64 = 1;

impl ItemOpStore {
    pub fn open(path: impl AsRef<std::path::Path>) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS item_ops (
                seq                   INTEGER PRIMARY KEY AUTOINCREMENT,
                kind                  INTEGER NOT NULL,
                item_id               BLOB NOT NULL,
                created_at            INTEGER,
                modified_at           INTEGER NOT NULL,
                content_type          TEXT,
                inline_payload        BLOB,
                attachment_blob_id    BLOB,
                attachment_size_bytes INTEGER,
                attachment_blob_key   BLOB,
                attachment_mime_type  TEXT
            );",
        )?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// Appends one op to the durable log. Ops are never mutated or deleted —
    /// merge resolution happens only in the in-memory `ItemLog` that replays
    /// them.
    pub fn append(&self, op: &ItemOp) -> rusqlite::Result<()> {
        match op {
            ItemOp::Add(item) => {
                let (blob_id, size_bytes, blob_key, mime_type) = match &item.attachment {
                    Some(a) => (
                        Some(a.blob_id.to_vec()),
                        Some(a.size_bytes as i64),
                        Some(a.blob_key.to_vec()),
                        Some(a.mime_type.clone()),
                    ),
                    None => (None, None, None, None),
                };
                self.conn.lock().unwrap().execute(
                    "INSERT INTO item_ops
                        (kind, item_id, created_at, modified_at, content_type, inline_payload,
                         attachment_blob_id, attachment_size_bytes, attachment_blob_key, attachment_mime_type)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        ADD_KIND,
                        item.item_id.to_vec(),
                        item.created_at as i64,
                        item.modified_at as i64,
                        item.content_type,
                        item.inline_payload,
                        blob_id,
                        size_bytes,
                        blob_key,
                        mime_type,
                    ],
                )?;
            }
            ItemOp::Remove {
                item_id,
                tombstone_at,
            } => {
                self.conn.lock().unwrap().execute(
                    "INSERT INTO item_ops (kind, item_id, modified_at)
                     VALUES (?1, ?2, ?3)",
                    params![REMOVE_KIND, item_id.to_vec(), *tombstone_at as i64],
                )?;
            }
        }
        Ok(())
    }

    /// Replays every op in the order it was appended.
    pub fn all_ops(&self) -> rusqlite::Result<Vec<ItemOp>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT kind, item_id, created_at, modified_at, content_type, inline_payload,
                    attachment_blob_id, attachment_size_bytes, attachment_blob_key, attachment_mime_type
             FROM item_ops ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let kind: i64 = row.get(0)?;
            let item_id: Vec<u8> = row.get(1)?;
            let item_id: ItemId = item_id.try_into().unwrap_or([0u8; 16]);
            let modified_at: i64 = row.get(3)?;

            if kind == REMOVE_KIND {
                return Ok(ItemOp::Remove {
                    item_id,
                    tombstone_at: modified_at as HlcTimestamp,
                });
            }

            let created_at: i64 = row.get(2)?;
            let content_type: String = row.get(4)?;
            let inline_payload: Vec<u8> = row.get(5)?;
            let attachment_blob_id: Option<Vec<u8>> = row.get(6)?;
            let attachment_size_bytes: Option<i64> = row.get(7)?;
            let attachment_blob_key: Option<Vec<u8>> = row.get(8)?;
            let attachment_mime_type: Option<String> = row.get(9)?;
            let attachment = attachment_blob_id.map(|blob_id| AttachmentRef {
                blob_id: blob_id.try_into().unwrap_or([0u8; 32]),
                size_bytes: attachment_size_bytes.unwrap_or(0) as u64,
                blob_key: attachment_blob_key
                    .unwrap_or_default()
                    .try_into()
                    .unwrap_or([0u8; 32]),
                mime_type: attachment_mime_type.unwrap_or_default(),
            });

            Ok(ItemOp::Add(StashItem {
                item_id,
                created_at: created_at as HlcTimestamp,
                modified_at: modified_at as HlcTimestamp,
                content_type,
                inline_payload,
                attachment,
            }))
        })?;
        rows.collect()
    }

    /// Number of ops persisted so far (mainly for tests/diagnostics).
    pub fn len(&self) -> rusqlite::Result<u64> {
        self.conn
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM item_ops", [], |row| row.get(0))
            .map(|n: i64| n as u64)
    }

    pub fn is_empty(&self) -> rusqlite::Result<bool> {
        Ok(self.len()? == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn append_and_replay_roundtrip() {
        let store = ItemOpStore::open_in_memory().unwrap();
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
        let store = ItemOpStore::open_in_memory().unwrap();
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
        let store = ItemOpStore::open_in_memory().unwrap();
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
            let store = ItemOpStore::open(&path).unwrap();
            store.append(&ItemOp::Add(item(id, 100, 100, "persisted"))).unwrap();
        }

        let store = ItemOpStore::open(&path).unwrap();
        assert_eq!(store.len().unwrap(), 1);
        assert_eq!(store.all_ops().unwrap()[0], ItemOp::Add(item(id, 100, 100, "persisted")));
    }
}
