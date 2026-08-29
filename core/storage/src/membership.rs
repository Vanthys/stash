//! Durable append-only log of `MembershipOp`s, backed by SQLite — the same
//! "persist the raw ops, replay them through the real merge logic on load"
//! pattern as `items::ItemOpStore`, applied to `stash_crdt::MembershipSet`
//! instead of `ItemLog`:
//!
//! ```ignore
//! let mut membership = stash_crdt::MembershipSet::new();
//! for op in membership_store.all_ops()? {
//!     membership.apply(&op)?;
//! }
//! ```

use std::sync::Mutex;

use rusqlite::{params, Connection};
use stash_schema::{DeviceId, MembershipOp};

/// See the identical comment on `ItemOpStore::conn` in `items.rs` — same
/// `Engine: Sync` requirement, same fix, same "not actually contended"
/// caveat.
pub struct MembershipOpStore {
    conn: Mutex<Connection>,
}

const JOIN_KIND: i64 = 0;
const LEAVE_KIND: i64 = 1;

impl MembershipOpStore {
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
            "CREATE TABLE IF NOT EXISTS membership_ops (
                seq            INTEGER PRIMARY KEY AUTOINCREMENT,
                kind           INTEGER NOT NULL,
                device_id      BLOB NOT NULL,
                ed25519_public BLOB,
                x25519_public  BLOB,
                removed_by     BLOB,
                signature      BLOB NOT NULL
            );",
        )?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// Appends one op. Ops are never mutated or deleted — merge/authorization
    /// logic happens only in the `MembershipSet` that replays them.
    pub fn append(&self, op: &MembershipOp) -> rusqlite::Result<()> {
        match op {
            MembershipOp::Join { device, signature } => {
                self.conn.lock().unwrap().execute(
                    "INSERT INTO membership_ops (kind, device_id, ed25519_public, x25519_public, signature)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        JOIN_KIND,
                        device.device_id.to_vec(),
                        device.ed25519_public.to_vec(),
                        device.x25519_public.to_vec(),
                        signature.to_vec(),
                    ],
                )?;
            }
            MembershipOp::Leave {
                device_id,
                removed_by,
                signature,
            } => {
                self.conn.lock().unwrap().execute(
                    "INSERT INTO membership_ops (kind, device_id, removed_by, signature)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![LEAVE_KIND, device_id.to_vec(), removed_by.to_vec(), signature.to_vec()],
                )?;
            }
        }
        Ok(())
    }

    /// Replays every op in the order it was appended.
    pub fn all_ops(&self) -> rusqlite::Result<Vec<MembershipOp>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT kind, device_id, ed25519_public, x25519_public, removed_by, signature
             FROM membership_ops ORDER BY seq ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let kind: i64 = row.get(0)?;
            let device_id: DeviceId = row.get::<_, Vec<u8>>(1)?.try_into().unwrap_or([0u8; 32]);
            let signature: [u8; 64] = row.get::<_, Vec<u8>>(5)?.try_into().unwrap_or([0u8; 64]);

            if kind == LEAVE_KIND {
                let removed_by: DeviceId = row.get::<_, Vec<u8>>(4)?.try_into().unwrap_or([0u8; 32]);
                return Ok(MembershipOp::Leave {
                    device_id,
                    removed_by,
                    signature,
                });
            }

            let ed25519_public: DeviceId = row.get::<_, Vec<u8>>(2)?.try_into().unwrap_or([0u8; 32]);
            let x25519_public: DeviceId = row.get::<_, Vec<u8>>(3)?.try_into().unwrap_or([0u8; 32]);
            Ok(MembershipOp::Join {
                device: stash_schema::DevicePublicIdentity {
                    device_id,
                    ed25519_public,
                    x25519_public,
                },
                signature,
            })
        })?;
        rows.collect()
    }

    pub fn len(&self) -> rusqlite::Result<u64> {
        self.conn
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM membership_ops", [], |row| row.get(0))
            .map(|n: i64| n as u64)
    }

    pub fn is_empty(&self) -> rusqlite::Result<bool> {
        Ok(self.len()? == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stash_schema::DevicePublicIdentity;

    fn join(device_id: DeviceId) -> MembershipOp {
        MembershipOp::Join {
            device: DevicePublicIdentity {
                device_id,
                ed25519_public: [1u8; 32],
                x25519_public: [2u8; 32],
            },
            signature: [3u8; 64],
        }
    }

    #[test]
    fn append_and_replay_roundtrip() {
        let store = MembershipOpStore::open_in_memory().unwrap();
        let join_op = join([1u8; 32]);
        let leave_op = MembershipOp::Leave {
            device_id: [1u8; 32],
            removed_by: [2u8; 32],
            signature: [4u8; 64],
        };

        store.append(&join_op).unwrap();
        store.append(&leave_op).unwrap();

        assert_eq!(store.all_ops().unwrap(), vec![join_op, leave_op]);
    }

    #[test]
    fn replaying_into_a_fresh_membership_set_reproduces_state() {
        // Unlike `append_and_replay_roundtrip` (which only exercises raw
        // storage), `MembershipSet::apply` verifies the self-signature, so
        // this needs a validly-signed `Join`, not the fixed-signature stub.
        let identity = stash_crypto::DeviceIdentity::generate();
        let join_op = stash_crdt::self_signed_join(&identity);

        let store = MembershipOpStore::open_in_memory().unwrap();
        store.append(&join_op).unwrap();

        let mut membership = stash_crdt::MembershipSet::new();
        for op in store.all_ops().unwrap() {
            membership.apply(&op).unwrap();
        }
        assert!(membership.is_active(&identity.device_id()));
    }

    #[test]
    fn persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("membership.sqlite3");

        {
            let store = MembershipOpStore::open(&path).unwrap();
            store.append(&join([9u8; 32])).unwrap();
        }

        let store = MembershipOpStore::open(&path).unwrap();
        assert_eq!(store.len().unwrap(), 1);
        assert_eq!(store.all_ops().unwrap(), vec![join([9u8; 32])]);
    }
}
