//! The newest `Transports` each member announced, so a restart doesn't forget
//! which members never read the relay.

use std::sync::Mutex;

use rusqlite::{Connection, params};
use stash_schema::{DeviceId, RelayUse, Transports};

use crate::StorageError;

pub struct TransportsStore {
    conn: Mutex<Connection>,
}

impl TransportsStore {
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, StorageError> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, StorageError> {
        crate::ensure_columns(&conn, "transports", &["device_id", "lan", "relay", "updated_ms"])?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS transports (
                device_id  BLOB PRIMARY KEY,
                lan        INTEGER NOT NULL,
                relay      INTEGER NOT NULL,
                updated_ms INTEGER NOT NULL
            );",
        )?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn save(&self, device_id: &DeviceId, transports: &Transports) -> Result<(), StorageError> {
        let relay = match transports.relay {
            RelayUse::None => 0,
            RelayUse::Configured => 1,
            RelayUse::Polling => 2,
        };
        self.conn.lock().unwrap().execute(
            "INSERT INTO transports (device_id, lan, relay, updated_ms) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(device_id) DO UPDATE SET lan = excluded.lan, relay = excluded.relay, updated_ms = excluded.updated_ms",
            params![
                device_id.to_vec(),
                transports.lan,
                relay,
                transports.updated_ms as i64
            ],
        )?;
        Ok(())
    }

    pub fn all(&self) -> Result<Vec<(DeviceId, Transports)>, StorageError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT device_id, lan, relay, updated_ms FROM transports")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, bool>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(device_id, lan, relay, updated_ms)| {
                let device_id: DeviceId = device_id.try_into().map_err(|_| StorageError::Malformed)?;
                let relay = match relay {
                    0 => RelayUse::None,
                    1 => RelayUse::Configured,
                    2 => RelayUse::Polling,
                    _ => return Err(StorageError::Malformed),
                };
                Ok((
                    device_id,
                    Transports {
                        lan,
                        relay,
                        updated_ms: updated_ms as u64,
                    },
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_save_per_device_is_kept() {
        let store = TransportsStore::open_in_memory().unwrap();
        let polling = Transports {
            lan: true,
            relay: RelayUse::Polling,
            updated_ms: 1,
        };
        let lan_only = Transports {
            lan: true,
            relay: RelayUse::None,
            updated_ms: 2,
        };
        store.save(&[1u8; 32], &polling).unwrap();
        store.save(&[1u8; 32], &lan_only).unwrap();
        store.save(&[2u8; 32], &polling).unwrap();
        let mut all = store.all().unwrap();
        all.sort_by_key(|(id, _)| *id);
        assert_eq!(all, [([1u8; 32], lan_only), ([2u8; 32], polling)]);
    }
}
