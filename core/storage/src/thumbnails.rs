//! Thumbnail cache, one file per attachment, sealed under the `StorageKey`.
//! A file is the nonce followed by the ciphertext.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use stash_schema::BlobId;

use crate::{StorageError, StorageKey};

const NONCE_LEN: usize = 12;

pub struct ThumbnailStore {
    root: PathBuf,
    key: StorageKey,
}

impl ThumbnailStore {
    pub fn open(root: impl Into<PathBuf>, key: StorageKey) -> io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        Ok(Self { root, key })
    }

    pub fn put(&self, blob_id: &BlobId, thumbnail: &[u8]) -> Result<(), StorageError> {
        let (nonce, ciphertext) = crate::seal(&self.key, thumbnail)?;
        let mut file = nonce.to_vec();
        file.extend_from_slice(&ciphertext);
        fs::write(self.path_for(blob_id), file).map_err(StorageError::Io)
    }

    pub fn get(&self, blob_id: &BlobId) -> Result<Option<Vec<u8>>, StorageError> {
        let file = match fs::read(self.path_for(blob_id)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(StorageError::Io(e)),
        };
        if file.len() < NONCE_LEN {
            return Err(StorageError::Malformed);
        }
        let (nonce, ciphertext) = file.split_at(NONCE_LEN);
        crate::open(&self.key, nonce, ciphertext).map(Some)
    }

    /// Missing thumbnails are not an error.
    pub fn delete(&self, blob_id: &BlobId) -> io::Result<()> {
        match fs::remove_file(self.path_for(blob_id)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn path_for(&self, blob_id: &BlobId) -> PathBuf {
        Path::new(&self.root).join(stash_schema::hex::encode(blob_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: StorageKey = [3u8; 32];
    const ID: BlobId = [1u8; 32];

    #[test]
    fn put_get_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = ThumbnailStore::open(dir.path(), KEY).unwrap();
        assert_eq!(store.get(&ID).unwrap(), None);
        store.put(&ID, b"webp bytes").unwrap();
        assert_eq!(store.get(&ID).unwrap().unwrap(), b"webp bytes");
    }

    #[test]
    fn file_on_disk_is_not_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let store = ThumbnailStore::open(dir.path(), KEY).unwrap();
        store.put(&ID, b"webp bytes").unwrap();
        let raw = fs::read(store.path_for(&ID)).unwrap();
        assert!(!raw.windows(10).any(|w| w == b"webp bytes"));
    }

    #[test]
    fn wrong_key_fails_to_open() {
        let dir = tempfile::tempdir().unwrap();
        ThumbnailStore::open(dir.path(), KEY)
            .unwrap()
            .put(&ID, b"webp bytes")
            .unwrap();
        let other = ThumbnailStore::open(dir.path(), [4u8; 32]).unwrap();
        assert!(matches!(other.get(&ID), Err(StorageError::Crypto(_))));
    }

    #[test]
    fn delete_removes_and_tolerates_missing() {
        let dir = tempfile::tempdir().unwrap();
        let store = ThumbnailStore::open(dir.path(), KEY).unwrap();
        store.put(&ID, b"webp bytes").unwrap();
        store.delete(&ID).unwrap();
        assert_eq!(store.get(&ID).unwrap(), None);
        store.delete(&ID).unwrap();
    }
}
