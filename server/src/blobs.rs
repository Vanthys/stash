//! Relay blob store with TTL expiry (technical.md section 7).

use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use stash_storage::{BlobStore, BlobWriter};

pub struct BlobRelay {
    store: BlobStore,
    uploaded_at: HashMap<[u8; 32], SystemTime>,
}

impl BlobRelay {
    /// Blobs left from before a restart count from their file's write time,
    /// so they still expire.
    pub fn open(root: impl Into<std::path::PathBuf>) -> std::io::Result<Self> {
        let store = BlobStore::open(root)?;
        let uploaded_at = store.list()?.into_iter().collect();
        Ok(Self { store, uploaded_at })
    }

    pub fn put(&mut self, ciphertext: &[u8]) -> std::io::Result<[u8; 32]> {
        let blob_id = self.store.put(ciphertext)?;
        self.uploaded_at.insert(blob_id, SystemTime::now());
        Ok(blob_id)
    }

    /// Starts an upload, which streams to disk without holding the relay.
    /// `uploaded` records it once finished.
    pub fn writer(&self) -> std::io::Result<BlobWriter> {
        self.store.writer()
    }

    /// Starts the blob's retention, for one stored through `writer`.
    pub fn uploaded(&mut self, blob_id: [u8; 32]) {
        self.uploaded_at.insert(blob_id, SystemTime::now());
    }

    pub fn get(&self, blob_id: &[u8; 32]) -> std::io::Result<Option<Vec<u8>>> {
        self.store.get(blob_id)
    }

    /// The blob to send as a stream, and its size.
    pub fn reader(&self, blob_id: &[u8; 32]) -> std::io::Result<Option<(std::fs::File, u64)>> {
        self.store.reader(blob_id)
    }

    pub fn contains(&self, blob_id: &[u8; 32]) -> bool {
        self.store.contains(blob_id)
    }

    pub fn sweep_expired(&mut self, ttl: Duration) -> std::io::Result<()> {
        let now = SystemTime::now();
        let expired: Vec<[u8; 32]> = self
            .uploaded_at
            .iter()
            .filter(|(_, uploaded_at)| now.duration_since(**uploaded_at).unwrap_or_default() >= ttl)
            .map(|(id, _)| *id)
            .collect();
        for blob_id in expired {
            self.uploaded_at.remove(&blob_id);
            self.store.delete(&blob_id)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_relay() -> (BlobRelay, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (BlobRelay::open(dir.path()).unwrap(), dir)
    }

    #[test]
    fn put_get_roundtrip() {
        let (mut relay, _dir) = temp_relay();
        let id = relay.put(b"ciphertext").unwrap();
        assert_eq!(relay.get(&id).unwrap().unwrap(), b"ciphertext");
    }

    #[test]
    fn sweep_expired_purges_only_old_blobs() {
        let (mut relay, _dir) = temp_relay();
        let old = relay.put(b"old").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let fresh = relay.put(b"fresh").unwrap();

        relay.sweep_expired(Duration::from_millis(10)).unwrap();

        assert!(relay.get(&old).unwrap().is_none(), "old blob should have expired");
        assert!(relay.get(&fresh).unwrap().is_some(), "fresh blob should survive");
    }

    #[test]
    fn blobs_from_before_a_restart_still_expire() {
        let dir = tempfile::tempdir().unwrap();
        let id = BlobRelay::open(dir.path()).unwrap().put(b"old").unwrap();
        std::thread::sleep(Duration::from_millis(20));

        let mut reopened = BlobRelay::open(dir.path()).unwrap();
        reopened.sweep_expired(Duration::from_millis(10)).unwrap();
        assert!(reopened.get(&id).unwrap().is_none());
    }
}
