//! Append-only SQLite log of `MembershipOp`s, replayed into `stash_crdt::MembershipSet` on load.

use std::sync::Mutex;

use rusqlite::{Connection, params};
use stash_schema::{DevicePublicIdentity, MembershipOp};

use crate::StorageError;

pub struct MembershipOpStore {
    conn: Mutex<Connection>,
}

const JOIN_KIND: i64 = 0;
const LEAVE_KIND: i64 = 1;

impl MembershipOpStore {
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, StorageError> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, StorageError> {
        crate::ensure_columns(
            &conn,
            "membership_ops",
            &[
                "seq",
                "kind",
                "device_id",
                "ed25519_public",
                "x25519_public",
                "removed_by",
                "signature",
            ],
        )?;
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

    pub fn append(&self, op: &MembershipOp) -> Result<(), StorageError> {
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

    /// In append order. A row with a key or signature of the wrong length is
    /// `Malformed`, not replayed with zeros.
    pub fn all_ops(&self) -> Result<Vec<MembershipOp>, StorageError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT kind, device_id, ed25519_public, x25519_public, removed_by, signature
             FROM membership_ops ORDER BY seq ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(Row {
                    kind: row.get(0)?,
                    device_id: row.get(1)?,
                    ed25519_public: row.get(2)?,
                    x25519_public: row.get(3)?,
                    removed_by: row.get(4)?,
                    signature: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter().map(Row::into_op).collect()
    }

    pub fn len(&self) -> Result<u64, StorageError> {
        let n: i64 = self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM membership_ops", [], |row| row.get(0))?;
        Ok(n as u64)
    }

    pub fn is_empty(&self) -> Result<bool, StorageError> {
        Ok(self.len()? == 0)
    }
}

struct Row {
    kind: i64,
    device_id: Vec<u8>,
    ed25519_public: Option<Vec<u8>>,
    x25519_public: Option<Vec<u8>>,
    removed_by: Option<Vec<u8>>,
    signature: Vec<u8>,
}

impl Row {
    fn into_op(self) -> Result<MembershipOp, StorageError> {
        let device_id = fixed(Some(self.device_id))?;
        let signature = fixed(Some(self.signature))?;
        match self.kind {
            JOIN_KIND => Ok(MembershipOp::Join {
                device: DevicePublicIdentity {
                    device_id,
                    ed25519_public: fixed(self.ed25519_public)?,
                    x25519_public: fixed(self.x25519_public)?,
                },
                signature,
            }),
            LEAVE_KIND => Ok(MembershipOp::Leave {
                device_id,
                removed_by: fixed(self.removed_by)?,
                signature,
            }),
            _ => Err(StorageError::Malformed),
        }
    }
}

fn fixed<const N: usize>(bytes: Option<Vec<u8>>) -> Result<[u8; N], StorageError> {
    bytes
        .ok_or(StorageError::Malformed)?
        .try_into()
        .map_err(|_| StorageError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stash_schema::DeviceId;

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
        // `apply` verifies the signature, so the `join` stub won't do.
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
    fn a_row_with_a_short_key_is_malformed_not_zeroed() {
        let store = MembershipOpStore::open_in_memory().unwrap();
        store.append(&join([1u8; 32])).unwrap();
        store
            .conn
            .lock()
            .unwrap()
            .execute("UPDATE membership_ops SET x25519_public = x'0102'", [])
            .unwrap();
        assert!(matches!(store.all_ops(), Err(StorageError::Malformed)));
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
