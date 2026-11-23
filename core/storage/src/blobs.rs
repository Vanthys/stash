//! Content-addressed blob store. `blob_id = BLAKE3(ciphertext)`, sharded by
//! the first byte of the hash. Blobs go in and out as streams, so a large one
//! is never held in memory.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Where a blob is written until its id is known. Not a shard, so `list`
/// skips it.
const INCOMING: &str = "incoming";

/// Cheap to clone: it's a path. Callers do their I/O on a clone, without
/// holding whatever owns the store.
#[derive(Debug, Clone)]
pub struct BlobStore {
    root: PathBuf,
}

/// A blob being written. `finish` names it by its hash; dropped unfinished,
/// it leaves nothing behind.
pub struct BlobWriter {
    file: Option<File>,
    path: PathBuf,
    hasher: blake3::Hasher,
    root: PathBuf,
}

impl Write for BlobWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.file.as_mut().expect("open until finish").write(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.as_mut().expect("open until finish").flush()
    }
}

impl BlobWriter {
    /// Stores what was written under `BLAKE3` of it, and returns that.
    pub fn finish(self) -> io::Result<[u8; 32]> {
        let blob_id: [u8; 32] = self.hasher.finalize().into();
        self.publish(blob_id)?;
        Ok(blob_id)
    }

    /// Stores what was written only if it hashes to `expected`, e.g. for a
    /// download that may not be the blob asked for. Otherwise drops it and
    /// leaves the store as it was. Returns whether it matched.
    pub fn finish_as(self, expected: &[u8; 32]) -> io::Result<bool> {
        let blob_id: [u8; 32] = self.hasher.finalize().into();
        if blob_id != *expected {
            return Ok(false);
        }
        self.publish(blob_id)?;
        Ok(true)
    }

    fn publish(mut self, blob_id: [u8; 32]) -> io::Result<()> {
        let file = self.file.take().expect("open until finish");
        file.sync_all()?;
        drop(file);
        let path = path_for(&self.root, &blob_id);
        fs::create_dir_all(path.parent().expect("path_for always has a parent"))?;
        // Content-addressed: one already there holds the same bytes.
        if let Err(e) = fs::rename(&self.path, &path) {
            let _ = fs::remove_file(&self.path);
            return Err(e);
        }
        Ok(())
    }
}

impl Drop for BlobWriter {
    fn drop(&mut self) {
        if self.file.take().is_some() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl BlobStore {
    /// Removes blobs a crash left half written.
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        let incoming = root.join(INCOMING);
        match fs::remove_dir_all(&incoming) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        fs::create_dir_all(&incoming)?;
        Ok(Self { root })
    }

    /// Starts a blob, see `BlobWriter`.
    pub fn writer(&self) -> io::Result<BlobWriter> {
        let name = stash_crypto::random_nonce();
        let path = self.root.join(INCOMING).join(stash_schema::hex::encode(&name));
        Ok(BlobWriter {
            file: Some(File::create_new(&path)?),
            path,
            hasher: blake3::Hasher::new(),
            root: self.root.clone(),
        })
    }

    /// Stores a blob held in memory, for small ones and tests.
    pub fn put(&self, ciphertext: &[u8]) -> io::Result<[u8; 32]> {
        let mut writer = self.writer()?;
        writer.write_all(ciphertext)?;
        writer.finish()
    }

    /// The whole blob in memory. Use `reader` for one that may be large.
    pub fn get(&self, blob_id: &[u8; 32]) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.path_for(blob_id)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The blob to read as a stream, and its size.
    pub fn reader(&self, blob_id: &[u8; 32]) -> io::Result<Option<(File, u64)>> {
        match File::open(self.path_for(blob_id)) {
            Ok(file) => {
                let len = file.metadata()?.len();
                Ok(Some((file, len)))
            }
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
            if prefix == INCOMING {
                continue;
            }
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
        path_for(&self.root, blob_id)
    }
}

fn path_for(root: &Path, blob_id: &[u8; 32]) -> PathBuf {
    let hex = stash_schema::hex::encode(blob_id);
    root.join(&hex[0..2]).join(&hex[2..])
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
    fn a_streamed_blob_is_named_by_its_hash_and_read_back_as_a_stream() {
        let (store, _dir) = temp_store();
        let mut writer = store.writer().unwrap();
        for _ in 0..4 {
            writer.write_all(&[5u8; 1000]).unwrap();
        }
        let blob_id = writer.finish().unwrap();
        assert_eq!(blob_id, <[u8; 32]>::from(blake3::hash(&[5u8; 4000])));

        let (mut file, len) = store.reader(&blob_id).unwrap().unwrap();
        assert_eq!(len, 4000);
        let mut read = Vec::new();
        io::Read::read_to_end(&mut file, &mut read).unwrap();
        assert_eq!(read, vec![5u8; 4000]);
        assert!(store.reader(&[0u8; 32]).unwrap().is_none());
    }

    #[test]
    fn a_blob_that_isnt_the_one_expected_is_dropped_and_the_store_kept() {
        let (store, dir) = temp_store();
        let cached = store.put(b"cached").unwrap();
        let mut writer = store.writer().unwrap();
        writer.write_all(b"cached").unwrap();
        assert!(!writer.finish_as(&[1u8; 32]).unwrap());
        assert_eq!(store.get(&cached).unwrap().unwrap(), b"cached", "the cached one stays");
        assert_eq!(fs::read_dir(dir.path().join(INCOMING)).unwrap().count(), 0);

        let mut writer = store.writer().unwrap();
        writer.write_all(b"wanted").unwrap();
        let wanted: [u8; 32] = blake3::hash(b"wanted").into();
        assert!(writer.finish_as(&wanted).unwrap());
        assert!(store.contains(&wanted));
    }

    #[test]
    fn an_unfinished_blob_leaves_nothing() {
        let (store, dir) = temp_store();
        let mut writer = store.writer().unwrap();
        writer.write_all(b"half").unwrap();
        drop(writer);
        assert!(store.list().unwrap().is_empty());
        assert_eq!(fs::read_dir(dir.path().join(INCOMING)).unwrap().count(), 0);
    }

    #[test]
    fn opening_clears_what_a_crash_left_half_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = BlobStore::open(dir.path()).unwrap();
        let writer = store.writer().unwrap();
        std::mem::forget(writer);
        BlobStore::open(dir.path()).unwrap();
        assert_eq!(fs::read_dir(dir.path().join(INCOMING)).unwrap().count(), 0);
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
