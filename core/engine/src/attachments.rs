//! Sealing and opening attachments in the blob store (technical.md section 4).
//! They work on a `BlobStore` handle, not the engine, so a large file is
//! encrypted or decrypted without holding the engine, a chunk at a time.

use std::io::{self, Read, Write};

use stash_crypto::chunked;
use stash_schema::Attachment;
use stash_storage::BlobStore;

use crate::AttachmentError;

/// Blobs from before attachments were chunked are one AEAD under this nonce.
/// Their keys are each used once, so a fixed nonce was safe.
const LEGACY_NONCE: [u8; 12] = [0u8; 12];

/// Encrypts `plaintext` in chunks under a fresh key into `store`.
pub fn seal(
    store: &BlobStore,
    name: impl Into<String>,
    mime_type: impl Into<String>,
    plaintext: impl Read,
    preview: Option<Vec<u8>>,
) -> Result<Attachment, AttachmentError> {
    let blob_key = stash_crypto::random_secret();
    let mut writer = store.writer()?;
    let size_bytes = chunked::seal(&blob_key, plaintext, &mut writer)?;
    let blob_id = writer.finish()?;
    Ok(Attachment {
        name: name.into(),
        mime_type: mime_type.into(),
        size_bytes,
        blob_id,
        blob_key,
        preview,
    })
}

/// Decrypts the attachment into `plaintext`. `BlobMissing` until its blob is
/// fetched. A blob from before chunking is opened whole.
pub fn open(store: &BlobStore, attachment: &Attachment, mut plaintext: impl Write) -> Result<u64, AttachmentError> {
    let (mut blob, _) = store.reader(&attachment.blob_id)?.ok_or(AttachmentError::BlobMissing)?;
    let mut head = [0u8; chunked::MAGIC.len()];
    let read = read_up_to(&mut blob, &mut head)?;
    let blob = io::Cursor::new(head[..read].to_vec()).chain(blob);
    if chunked::is_chunked(&head[..read]) {
        return chunked::open(&attachment.blob_key, blob, plaintext).map_err(|e| match e {
            chunked::OpenError::Io(e) => AttachmentError::Io(e),
            chunked::OpenError::Corrupt => AttachmentError::Corrupt,
        });
    }
    let mut ciphertext = Vec::new();
    { blob }.read_to_end(&mut ciphertext)?;
    let opened = stash_crypto::aead_open(&attachment.blob_key, &LEGACY_NONCE, &ciphertext)?;
    plaintext.write_all(&opened)?;
    Ok(opened.len() as u64)
}

fn read_up_to(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (BlobStore, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (BlobStore::open(dir.path()).unwrap(), dir)
    }

    #[test]
    fn a_sealed_attachment_opens_to_its_plaintext() {
        let (store, _dir) = store();
        let plaintext = vec![3u8; 3 * chunked::CHUNK + 7];
        let attachment = seal(&store, "a.bin", "application/octet-stream", &plaintext[..], None).unwrap();
        assert_eq!(attachment.size_bytes, plaintext.len() as u64);
        let (_, len) = store.reader(&attachment.blob_id).unwrap().unwrap();
        assert_eq!(len, chunked::sealed_len(plaintext.len() as u64));

        let mut opened = Vec::new();
        open(&store, &attachment, &mut opened).unwrap();
        assert_eq!(opened, plaintext);
    }

    #[test]
    fn a_blob_from_before_chunking_still_opens() {
        let (store, _dir) = store();
        let blob_key = [4u8; 32];
        let ciphertext = stash_crypto::aead_seal(&blob_key, &LEGACY_NONCE, b"older").unwrap();
        let attachment = Attachment {
            name: "old.txt".into(),
            mime_type: "text/plain".into(),
            size_bytes: 5,
            blob_id: store.put(&ciphertext).unwrap(),
            blob_key,
            preview: None,
        };
        let mut opened = Vec::new();
        open(&store, &attachment, &mut opened).unwrap();
        assert_eq!(opened, b"older");
    }

    #[test]
    fn a_damaged_blob_fails_to_open() {
        let (store, _dir) = store();
        let mut attachment = seal(&store, "a", "b", &[1u8; 100][..], None).unwrap();
        let mut ciphertext = store.get(&attachment.blob_id).unwrap().unwrap();
        ciphertext.truncate(ciphertext.len() - 1);
        attachment.blob_id = store.put(&ciphertext).unwrap();
        assert!(matches!(
            open(&store, &attachment, io::sink()),
            Err(AttachmentError::Corrupt)
        ));
    }

    #[test]
    fn a_missing_blob_says_so() {
        let (store, _dir) = store();
        let mut attachment = seal(&store, "a", "b", &[1u8; 10][..], None).unwrap();
        attachment.blob_id = [0u8; 32];
        assert!(matches!(
            open(&store, &attachment, io::sink()),
            Err(AttachmentError::BlobMissing)
        ));
    }
}
