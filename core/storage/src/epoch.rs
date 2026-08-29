//! Durable storage for a device's *current* epoch (number + secret) —
//! unlike `items`/`membership`, this isn't a replayable event log: there's
//! nothing to merge, it's just "what's the most recent value," so it's a
//! single row, overwritten in place whenever the epoch changes (rotation,
//! pairing, or catch-up — see `stash_crdt::rotation`/`pairing`/`envelope`).

use std::sync::Mutex;

use rusqlite::{params, Connection};

/// See the identical comment on `ItemOpStore::conn` in `items.rs` — same
/// `Engine: Sync` requirement, same fix, same "not actually contended"
/// caveat.
pub struct EpochStore {
    conn: Mutex<Connection>,
}

impl EpochStore {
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
            "CREATE TABLE IF NOT EXISTS epoch_state (
                id     INTEGER PRIMARY KEY CHECK (id = 0),
                epoch  INTEGER NOT NULL,
                secret BLOB NOT NULL
            );",
        )?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// Overwrites the stored epoch. Idempotent to call repeatedly with the
    /// same value (e.g. re-saving after every mutation, unconditionally).
    pub fn save(&self, epoch: u64, secret: &[u8; 32]) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO epoch_state (id, epoch, secret) VALUES (0, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET epoch = excluded.epoch, secret = excluded.secret",
            params![epoch as i64, secret.to_vec()],
        )?;
        Ok(())
    }

    /// `None` if no epoch has ever been saved (a device that hasn't
    /// finished pairing yet).
    pub fn load(&self) -> rusqlite::Result<Option<(u64, [u8; 32])>> {
        self.conn
            .lock()
            .unwrap()
            .query_row("SELECT epoch, secret FROM epoch_state WHERE id = 0", [], |row| {
                let epoch: i64 = row.get(0)?;
                let secret: Vec<u8> = row.get(1)?;
                Ok((epoch as u64, secret.try_into().unwrap_or([0u8; 32])))
            })
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_before_any_save_is_none() {
        let store = EpochStore::open_in_memory().unwrap();
        assert_eq!(store.load().unwrap(), None);
    }

    #[test]
    fn save_then_load_roundtrips() {
        let store = EpochStore::open_in_memory().unwrap();
        store.save(3, &[7u8; 32]).unwrap();
        assert_eq!(store.load().unwrap(), Some((3, [7u8; 32])));
    }

    #[test]
    fn save_overwrites_the_previous_value() {
        let store = EpochStore::open_in_memory().unwrap();
        store.save(1, &[1u8; 32]).unwrap();
        store.save(2, &[2u8; 32]).unwrap();
        assert_eq!(store.load().unwrap(), Some((2, [2u8; 32])));
    }

    #[test]
    fn persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("epoch.sqlite3");

        {
            let store = EpochStore::open(&path).unwrap();
            store.save(5, &[9u8; 32]).unwrap();
        }

        let store = EpochStore::open(&path).unwrap();
        assert_eq!(store.load().unwrap(), Some((5, [9u8; 32])));
    }
}
