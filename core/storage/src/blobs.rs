//! Content-addressed blob store. `blob_id = BLAKE3(ciphertext)`, sharded by
//! the first byte of the hash.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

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

    /// Missing blobs are not an error.
    pub fn delete(&self, blob_id: &[u8; 32]) -> io::Result<()> {
        match fs::remove_file(self.path_for(blob_id)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// return every stored blob with its last write time
    pub fn list(&self) -> io::Result<Vec<([u8; 32], SystemTime)>> {
        let mut blobs = Vec::new();
        for shard in fs::read_dir(&self.root)? {
            let shard = shard?;
            if !shard.file_type()?.is_dir() {
                continue;
            }
            let prefix = shard.file_name().to_string_lossy().into_owned();
            for file in fs::read_dir(shard.path())? {
                let file = file?;
                let name = format!("{prefix}{}", file.file_name().to_string_lossy());
                let Some(blob_id) = stash_schema::hex::decode(&name).and_then(|b| <[u8; 32]>::try_from(b).ok()) else {
                    continue;
                };
                blobs.push((blob_id, file.metadata()?.modified()?));
            }
        }
        Ok(blobs)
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
    fn list_finds_every_blob_and_skips_other_files() {
        let (store, dir) = temp_store();
        let a = store.put(b"a").unwrap();
        let b = store.put(b"b").unwrap();
        fs::write(dir.path().join("stray.txt"), b"not a blob").unwrap();

        let mut ids: Vec<[u8; 32]> = store.list().unwrap().into_iter().map(|(id, _)| id).collect();
        ids.sort();
        let mut expected = vec![a, b];
        expected.sort();
        assert_eq!(ids, expected);
    }

    #[test]
    fn delete_then_get_is_none() {
        let (store, _dir) = temp_store();
        let blob_id = store.put(b"transient").unwrap();
        store.delete(&blob_id).unwrap();
        assert!(store.get(&blob_id).unwrap().is_none());
        store.delete(&blob_id).unwrap();
    }
}
