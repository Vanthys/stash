//! Content-addressed local blob disk store. `blob_id = BLAKE3(ciphertext)`,
//! matching `AttachmentRef::blob_id` (technical.md section 3/4) — hashing the
//! *ciphertext*, not the plaintext, so nothing outside this device (including
//! this device's own relay uploads) can use the address to confirm two blobs
//! hold the same plaintext.
//!
//! Sharded one level deep (first byte of the hash as a subdirectory) so a
//! large stash doesn't dump thousands of files into one directory.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    /// Writes `ciphertext` under its content address, returning that address.
    /// Writing the same ciphertext twice is a harmless no-op (same path,
    /// same bytes).
    pub fn put(&self, ciphertext: &[u8]) -> io::Result<[u8; 32]> {
        let blob_id: [u8; 32] = blake3::hash(ciphertext).into();
        let path = self.path_for(&blob_id);
        fs::create_dir_all(path.parent().expect("path_for always has a parent"))?;
        fs::write(path, ciphertext)?;
        Ok(blob_id)
    }

    pub fn get(&self, blob_id: &[u8; 32]) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.path_for(blob_id)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn contains(&self, blob_id: &[u8; 32]) -> bool {
        self.path_for(blob_id).is_file()
    }

    /// Deletes a blob. Not finding it is not an error — deleting an
    /// already-gone (or never-existing) blob is a no-op.
    pub fn delete(&self, blob_id: &[u8; 32]) -> io::Result<()> {
        match fs::remove_file(self.path_for(blob_id)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn path_for(&self, blob_id: &[u8; 32]) -> PathBuf {
        let hex = stash_schema::hex::encode(blob_id);
        Path::new(&self.root).join(&hex[0..2]).join(&hex[2..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (BlobStore, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (BlobStore::open(dir.path()).unwrap(), dir)
    }

    #[test]
    fn put_get_roundtrip() {
        let (store, _dir) = temp_store();
        let blob_id = store.put(b"hello stash").unwrap();
        assert_eq!(store.get(&blob_id).unwrap().unwrap(), b"hello stash");
        assert!(store.contains(&blob_id));
    }

    #[test]
    fn blob_id_is_content_addressed() {
        let (store, _dir) = temp_store();
        let id1 = store.put(b"same content").unwrap();
        let id2 = store.put(b"same content").unwrap();
        assert_eq!(id1, id2, "identical ciphertext must land at the identical address");

        let id3 = store.put(b"different content").unwrap();
        assert_ne!(id1, id3);
    }

    #[test]
    fn missing_blob_is_none_not_error() {
        let (store, _dir) = temp_store();
        assert!(store.get(&[0u8; 32]).unwrap().is_none());
        assert!(!store.contains(&[0u8; 32]));
    }

    #[test]
    fn delete_then_get_is_none() {
        let (store, _dir) = temp_store();
        let blob_id = store.put(b"transient").unwrap();
        store.delete(&blob_id).unwrap();
        assert!(store.get(&blob_id).unwrap().is_none());
        // deleting again is a no-op, not an error
        store.delete(&blob_id).unwrap();
    }
}
