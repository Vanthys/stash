//! Exchanges with a LAN peer over one `DirectConnection` each (technical.md
//! section 6). The sender writes its frames and closes its side; the receiver
//! applies them and MACs an ack if all of them applied, or answers a blob
//! request.
//!
//! Frames are the same sealed envelopes the relay carries, so they need no
//! transport security. The ack is what tells the sender they reached the
//! device it meant, and not whoever answered at its advertised address.

use std::net::SocketAddr;
use std::time::Duration;

use stash_crypto::{hmac_sha256, hmac_sha256_parts_matches};
use stash_schema::version::{self, Received};
use stash_schema::{BlobId, ControlEnvelope, DeviceId, DirectFrame, WireEnvelope, direct_ack_bytes};
use stash_transport::{DirectConnection, DirectError};
use tokio::io::AsyncReadExt;
use tokio::sync::Mutex as AsyncMutex;

use crate::Engine;
use crate::sync::{SyncError, SyncSummary};

/// Blobs go out in pieces this size: attachments have no size cap, frames do.
const BLOB_CHUNK: usize = 1024 * 1024;

pub fn mailbox_frame(envelope: WireEnvelope) -> Vec<u8> {
    version::encode(&DirectFrame::Mailbox(envelope))
}

pub fn control_frame(envelope: ControlEnvelope) -> Vec<u8> {
    version::encode(&DirectFrame::Control(envelope))
}

/// Sends `frames` to the member at `addr` that shares `ack_key` with this
/// device (`Engine::direct_ack_key`). `Ok` only once that member acked them;
/// anything else means use the relay.
pub async fn deliver(
    addr: SocketAddr,
    ack_key: &[u8; 32],
    frames: &[Vec<u8>],
    timeout: Duration,
) -> Result<(), SyncError> {
    let exchange = async {
        let mut conn = DirectConnection::connect(addr).await?;
        for frame in frames {
            conn.send_frame(frame).await?;
        }
        conn.finish().await?;
        conn.recv_frame().await
    };
    let answer = tokio::time::timeout(timeout, exchange)
        .await
        .map_err(|_| timed_out())??;
    let tag = match answer.map(|bytes| version::decode::<DirectFrame>(&bytes)) {
        Some(Received::Message(DirectFrame::Ack(tag))) => tag,
        Some(Received::Incompatible(e)) => return Err(SyncError::Incompatible(e)),
        _ => return Err(SyncError::NoAck),
    };
    if hmac_sha256_parts_matches(ack_key, &[&direct_ack_bytes(frames)], &tag) {
        Ok(())
    } else {
        Err(SyncError::NoAck)
    }
}

/// Asks the peer at `addr` for an encrypted blob, handing each piece to
/// `sink` as it arrives. `Ok(false)` if it doesn't have it. Unauthenticated:
/// the caller checks the blob's hash, and the blob key in the item catches a
/// wrong blob. `idle` bounds the wait for each piece, not the whole transfer.
pub async fn fetch_blob(
    addr: SocketAddr,
    blob_id: &BlobId,
    idle: Duration,
    mut sink: impl FnMut(&[u8]) -> std::io::Result<()>,
) -> Result<bool, SyncError> {
    let mut conn = tokio::time::timeout(idle, DirectConnection::connect(addr))
        .await
        .map_err(|_| timed_out())??;
    conn.send_frame(&version::encode(&DirectFrame::BlobRequest(*blob_id)))
        .await?;
    conn.finish().await?;
    loop {
        let frame = tokio::time::timeout(idle, conn.recv_frame())
            .await
            .map_err(|_| timed_out())??;
        match frame.map(|bytes| version::decode::<DirectFrame>(&bytes)) {
            Some(Received::Message(DirectFrame::BlobChunk(chunk))) => {
                sink(&chunk).map_err(|e| SyncError::Direct(DirectError::Io(e)))?
            }
            Some(Received::Message(DirectFrame::BlobEnd { found })) => return Ok(found),
            Some(Received::Incompatible(e)) => return Err(SyncError::Incompatible(e)),
            _ => return Err(SyncError::NoAck),
        }
    }
}

/// What one accepted connection brought.
#[derive(Debug, Default)]
pub struct Served {
    pub summary: SyncSummary,
    /// Senders of the envelopes that applied, to mark them seen on the LAN.
    pub senders: Vec<DeviceId>,
}

/// Caps on what one accepted connection may send. A catch-up goes out in
/// runs of a few hundred KiB, and an item's text is at most 64 KiB, so these
/// are far above what a member sends.
pub const MAX_SERVED_FRAME: usize = 4 * 1024 * 1024;
pub const MAX_SERVED_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_SERVED_FRAMES: usize = 4096;

/// Answers one accepted connection: applies its frames and acks them, or
/// sends the blob it asked for. Each frame is opened as it arrives, and the
/// first that doesn't, say from a stranger or an epoch this device hasn't
/// caught up to, ends the connection without an ack, so the sender uses the
/// relay. So does going past the caps above. The peer decides when it
/// closes, so this gives up after `timeout`.
pub async fn serve(
    conn: &mut DirectConnection,
    engine: &AsyncMutex<Engine>,
    now_ms: u64,
    timeout: Duration,
) -> Result<Served, SyncError> {
    let deadline = tokio::time::Instant::now() + timeout;
    let recv = async |conn: &mut DirectConnection| {
        tokio::time::timeout_at(deadline, conn.recv_frame_within(MAX_SERVED_FRAME))
            .await
            .map_err(|_| timed_out())?
            .map_err(SyncError::from)
    };

    let mut served = Served::default();
    let mut frames = Vec::new();
    let mut total = 0;
    while let Some(bytes) = recv(conn).await? {
        total += bytes.len();
        if frames.len() == MAX_SERVED_FRAMES || total > MAX_SERVED_BYTES {
            return Err(SyncError::OverLimit);
        }
        let applied = match version::decode::<DirectFrame>(&bytes) {
            Received::Message(DirectFrame::BlobRequest(blob_id)) if frames.is_empty() => {
                // A blob request comes alone.
                if recv(conn).await?.is_some() {
                    return Err(SyncError::NoAck);
                }
                let blob = engine
                    .lock()
                    .await
                    .blob_store()
                    .ok()
                    .and_then(|store| store.reader(&blob_id).ok().flatten());
                send_blob(conn, blob.map(|(file, _)| file)).await?;
                return Ok(Served::default());
            }
            Received::Message(DirectFrame::Mailbox(envelope)) => {
                let opened = engine.lock().await.open_from_mailbox(now_ms, &envelope);
                opened.ok().map(|(sender, _)| sender)
            }
            Received::Message(DirectFrame::Control(envelope)) => {
                let opened = engine.lock().await.open_from_control(now_ms, &envelope);
                opened.ok().map(|(sender, _)| sender)
            }
            Received::Incompatible(_) => {
                served.summary.incompatible += 1;
                None
            }
            _ => None,
        };
        let Some(sender) = applied else {
            if served.summary.incompatible == 0 {
                served.summary.rejected += 1;
            }
            conn.finish().await?;
            return Ok(served);
        };
        served.summary.applied += 1;
        if !served.senders.contains(&sender) {
            served.senders.push(sender);
        }
        frames.push(bytes);
    }

    // Every frame is sealed by the member that connected, so there is one
    // sender, and the ack is keyed to it.
    let key = match served.senders[..] {
        [sender] => engine.lock().await.direct_ack_key(&sender, true),
        _ => None,
    };
    let Some(key) = key else {
        conn.finish().await?;
        return Ok(served);
    };
    let tag = hmac_sha256(&key, &direct_ack_bytes(&frames));
    conn.send_frame(&version::encode(&DirectFrame::Ack(tag))).await?;
    conn.finish().await?;
    Ok(served)
}

/// Sends the blob a piece at a time from disk, so it isn't held in memory.
async fn send_blob(conn: &mut DirectConnection, blob: Option<std::fs::File>) -> Result<(), SyncError> {
    let found = blob.is_some();
    if let Some(file) = blob {
        let mut file = tokio::fs::File::from_std(file);
        let mut buf = vec![0u8; BLOB_CHUNK];
        loop {
            let n = read_full(&mut file, &mut buf)
                .await
                .map_err(|e| SyncError::Direct(DirectError::Io(e)))?;
            if n == 0 {
                break;
            }
            conn.send_frame(&version::encode(&DirectFrame::BlobChunk(buf[..n].to_vec())))
                .await?;
        }
    }
    conn.send_frame(&version::encode(&DirectFrame::BlobEnd { found }))
        .await?;
    conn.finish().await?;
    Ok(())
}

/// Reads until `buf` is full or the file ends.
async fn read_full(file: &mut tokio::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]).await? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

fn timed_out() -> SyncError {
    SyncError::Direct(DirectError::Io(std::io::ErrorKind::TimedOut.into()))
}

#[cfg(test)]
#[path = "direct_tests.rs"]
mod tests;
