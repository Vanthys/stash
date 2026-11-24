//! Attachments encrypted in fixed-size chunks (technical.md section 4), so
//! sealing and opening one take memory bounded by `CHUNK`, whatever its size.
//!
//! A blob is `MAGIC`, then the chunks: each `CHUNK` bytes of plaintext sealed
//! with ChaCha20-Poly1305 under the attachment's key, the last one shorter,
//! possibly empty. The nonce is the chunk's index and whether it's the last,
//! so a reordered, truncated or extended blob fails to open. The key is new
//! per attachment, so the nonces never repeat under one key.

use std::io::{self, Read, Write};

use chacha20poly1305::{
    ChaCha20Poly1305, Key, Nonce,
    aead::{Aead, KeyInit},
};

/// Plaintext bytes per chunk.
pub const CHUNK: usize = 64 * 1024;
const TAG: usize = 16;
/// Starts every chunked blob. Older blobs are one AEAD over the whole file,
/// which looks random, so this tells them apart.
pub const MAGIC: [u8; 8] = *b"stash\x00c1";

/// The size of the blob sealing `plaintext_len` bytes makes.
pub fn sealed_len(plaintext_len: u64) -> u64 {
    let chunks = plaintext_len / CHUNK as u64 + 1;
    MAGIC.len() as u64 + plaintext_len + chunks * TAG as u64
}

/// Whether a blob starting with `head` is chunked.
pub fn is_chunked(head: &[u8]) -> bool {
    head.starts_with(&MAGIC)
}

fn nonce(index: u64, last: bool) -> Nonce {
    let mut nonce = [0u8; 12];
    nonce[..8].copy_from_slice(&index.to_be_bytes());
    nonce[8] = u8::from(last);
    Nonce::from(nonce)
}

/// Reads until `buf` is full or the reader ends. Returns how much it read.
fn fill(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Encrypts everything `plaintext` yields into `blob`. Returns the
/// plaintext's length.
pub fn seal(key: &[u8; 32], mut plaintext: impl Read, mut blob: impl Write) -> io::Result<u64> {
    let cipher = ChaCha20Poly1305::new(&Key::from(*key));
    blob.write_all(&MAGIC)?;
    let mut buf = vec![0u8; CHUNK];
    let mut total = 0u64;
    for index in 0u64.. {
        let n = fill(&mut plaintext, &mut buf)?;
        total += n as u64;
        // A full chunk is never the last: one that ends the plaintext exactly
        // is followed by an empty one, so the last is always shorter.
        let last = n < CHUNK;
        let sealed = cipher
            .encrypt(&nonce(index, last), &buf[..n])
            .map_err(|_| io::Error::other("encrypting an attachment chunk failed"))?;
        blob.write_all(&sealed)?;
        if last {
            break;
        }
    }
    Ok(total)
}

#[derive(Debug)]
pub enum OpenError {
    Io(io::Error),
    /// Not chunked, or tampered with, truncated, reordered or extended.
    Corrupt,
}

impl From<io::Error> for OpenError {
    fn from(e: io::Error) -> Self {
        OpenError::Io(e)
    }
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Io(e) => write!(f, "{e}"),
            OpenError::Corrupt => write!(f, "the attachment is damaged or incomplete"),
        }
    }
}

impl std::error::Error for OpenError {}

/// Decrypts a blob from `seal` into `plaintext`. Returns the plaintext's
/// length. On an error, part of the plaintext may have been written already.
pub fn open(key: &[u8; 32], mut blob: impl Read, mut plaintext: impl Write) -> Result<u64, OpenError> {
    let cipher = ChaCha20Poly1305::new(&Key::from(*key));
    let mut magic = [0u8; MAGIC.len()];
    if fill(&mut blob, &mut magic)? < MAGIC.len() || magic != MAGIC {
        return Err(OpenError::Corrupt);
    }
    let mut buf = vec![0u8; CHUNK + TAG];
    let mut total = 0u64;
    for index in 0u64.. {
        let n = fill(&mut blob, &mut buf)?;
        let last = n < CHUNK + TAG;
        let chunk = cipher
            .decrypt(&nonce(index, last), &buf[..n])
            .map_err(|_| OpenError::Corrupt)?;
        plaintext.write_all(&chunk)?;
        total += chunk.len() as u64;
        if last {
            break;
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7u8; 32];

    fn sealed(plaintext: &[u8]) -> Vec<u8> {
        let mut blob = Vec::new();
        assert_eq!(seal(&KEY, plaintext, &mut blob).unwrap(), plaintext.len() as u64);
        assert_eq!(blob.len() as u64, sealed_len(plaintext.len() as u64));
        blob
    }

    fn opened(blob: &[u8]) -> Result<Vec<u8>, OpenError> {
        let mut plaintext = Vec::new();
        open(&KEY, blob, &mut plaintext)?;
        Ok(plaintext)
    }

    /// Pins the format: a change here breaks every stored and relayed
    /// attachment, so it needs a `PROTOCOL_VERSION` bump.
    #[test]
    fn the_format_is_pinned() {
        let blob = sealed(&vec![5u8; CHUNK + 3]);
        let digest: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(&blob).into();
        assert_eq!(
            stash_hex(&digest),
            "c5cbede9f5993d583b20bcf07f7a22af25ac50164de7cb438efe899d344d90ec"
        );
    }

    fn stash_hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn roundtrips_at_every_size_around_a_chunk() {
        for len in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK, 3 * CHUNK + 5] {
            let plaintext: Vec<u8> = (0..len).map(|i| i as u8).collect();
            let blob = sealed(&plaintext);
            assert!(is_chunked(&blob));
            assert_eq!(opened(&blob).unwrap(), plaintext, "length {len}");
        }
    }

    #[test]
    fn a_truncated_blob_fails_to_open() {
        let blob = sealed(&vec![1u8; 2 * CHUNK + 10]);
        // At a chunk boundary, mid-chunk, and before the empty last chunk.
        for cut in [
            MAGIC.len() + CHUNK + TAG,
            blob.len() - 5,
            MAGIC.len() + 2 * (CHUNK + TAG),
        ] {
            assert!(matches!(opened(&blob[..cut]), Err(OpenError::Corrupt)), "cut at {cut}");
        }
        let exact = sealed(&vec![1u8; 2 * CHUNK]);
        assert!(matches!(opened(&exact[..exact.len() - TAG]), Err(OpenError::Corrupt)));
    }

    #[test]
    fn reordered_or_extended_chunks_fail_to_open() {
        let mut blob = sealed(&[vec![1u8; CHUNK], vec![2u8; CHUNK], vec![3u8; 10]].concat());
        let (first, second) = (MAGIC.len(), MAGIC.len() + CHUNK + TAG);
        let a = blob[first..second].to_vec();
        let b = blob[second..second + CHUNK + TAG].to_vec();
        blob[first..second].copy_from_slice(&b);
        blob[second..second + CHUNK + TAG].copy_from_slice(&a);
        assert!(matches!(opened(&blob), Err(OpenError::Corrupt)));

        let mut extended = sealed(b"short");
        extended.extend_from_slice(&[0u8; TAG]);
        assert!(matches!(opened(&extended), Err(OpenError::Corrupt)));
    }

    #[test]
    fn a_different_key_or_no_magic_fails_to_open() {
        let blob = sealed(b"secret");
        let mut plaintext = Vec::new();
        assert!(matches!(
            open(&[8u8; 32], &blob[..], &mut plaintext),
            Err(OpenError::Corrupt)
        ));
        assert!(matches!(opened(&blob[MAGIC.len()..]), Err(OpenError::Corrupt)));
    }

    /// 64 MiB through both, without holding it: only the chunk buffers are
    /// allocated.
    #[test]
    fn streams_without_holding_the_whole_file() {
        struct Pipe(std::sync::mpsc::SyncSender<Vec<u8>>);
        impl Write for Pipe {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.send(buf.to_vec()).map_err(io::Error::other)?;
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        struct Drain(std::sync::mpsc::Receiver<Vec<u8>>, Vec<u8>, usize);
        impl Read for Drain {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                while self.2 == self.1.len() {
                    match self.0.recv() {
                        Ok(next) => (self.1, self.2) = (next, 0),
                        Err(_) => return Ok(0),
                    }
                }
                let n = out.len().min(self.1.len() - self.2);
                out[..n].copy_from_slice(&self.1[self.2..self.2 + n]);
                self.2 += n;
                Ok(n)
            }
        }

        let len = 64 * 1024 * 1024u64;
        let (send, receive) = std::sync::mpsc::sync_channel(4);
        let sealer = std::thread::spawn(move || seal(&KEY, io::repeat(9).take(len), Pipe(send)).unwrap());
        let mut checked = 0u64;
        struct Check<'a>(&'a mut u64);
        impl Write for Check<'_> {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                assert!(buf.iter().all(|&b| b == 9));
                *self.0 += buf.len() as u64;
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let opened = open(&KEY, Drain(receive, Vec::new(), 0), Check(&mut checked)).unwrap();
        assert_eq!(sealer.join().unwrap(), len);
        assert_eq!((opened, checked), (len, len));
    }
}
