//! 7-day TTL blob store & ACK handler for BLOB_PUT/BLOB_GET/BLOB_ACK
//! (technical.md section 7). Wraps `stash_storage::BlobStore` (the same
//! content-addressed disk store a device uses locally) with the relay-only
//! bookkeeping: last-touch time for TTL expiry, and immediate purge on ACK.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use stash_storage::BlobStore;

pub struct BlobRelay {
    store: BlobStore,
    uploaded_at: HashMap<[u8; 32], Instant>,
}

impl BlobRelay {
    pub fn open(root: impl Into<std::path::PathBuf>) -> std::io::Result<Self> {
        Ok(Self {
            store: BlobStore::open(root)?,
            uploaded_at: HashMap::new(),
        })
    }

    pub fn put(&mut self, ciphertext: &[u8]) -> std::io::Result<[u8; 32]> {
        let blob_id = self.store.put(ciphertext)?;
        self.uploaded_at.insert(blob_id, Instant::now());
        Ok(blob_id)
    }

    /// Returns `None` if the blob was never uploaded, was already ACKed, or
    /// has expired (`sweep_expired` removes it either way).
    pub fn get(&self, blob_id: &[u8; 32]) -> std::io::Result<Option<Vec<u8>>> {
        self.store.get(blob_id)
    }

    /// Confirms delivery — purges the payload immediately rather than
    /// waiting for TTL expiry (technical.md section 7: `BLOB_ACK`).
    pub fn ack(&mut self, blob_id: &[u8; 32]) -> std::io::Result<()> {
        self.uploaded_at.remove(blob_id);
        self.store.delete(blob_id)
    }

    /// Purges blobs uploaded more than `ttl` ago and never ACKed
    /// (technical.md section 4/8: bounded TTL, default 7 days).
    pub fn sweep_expired(&mut self, ttl: Duration) -> std::io::Result<()> {
        let now = Instant::now();
        let expired: Vec<[u8; 32]> = self
            .uploaded_at
            .iter()
            .filter(|(_, uploaded_at)| now.duration_since(**uploaded_at) >= ttl)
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
    fn ack_purges_immediately() {
        let (mut relay, _dir) = temp_relay();
        let id = relay.put(b"ciphertext").unwrap();
        relay.ack(&id).unwrap();
        assert!(relay.get(&id).unwrap().is_none());
    }

    #[test]
    fn sweep_expired_purges_only_old_unacked_blobs() {
        let (mut relay, _dir) = temp_relay();
        let old = relay.put(b"old").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let fresh = relay.put(b"fresh").unwrap();

        relay.sweep_expired(Duration::from_millis(10)).unwrap();

        assert!(relay.get(&old).unwrap().is_none(), "old blob should have expired");
        assert!(relay.get(&fresh).unwrap().is_some(), "fresh blob should survive");
    }
}
