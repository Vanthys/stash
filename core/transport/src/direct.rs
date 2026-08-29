//! Direct peer-to-peer connection over plain TCP — the transport half of
//! technical.md section 6's "LAN Direct Sync." Each device acts as both
//! listener and dialer; this module only moves opaque, length-prefixed
//! frames — it has no idea what a `WireEnvelope` is, same as `mailbox`
//! doesn't parse mailbox payloads. `stash-engine::sync` seals/opens frames
//! and drives the actual send/receive loop.
//!
//! No TLS/mTLS yet (plain TCP) — deferred the same way the mailbox path
//! started on plain HTTP: `WireEnvelope`'s own AEAD + Ed25519 signature
//! already give confidentiality and authenticity at the application layer,
//! so this is missing defense-in-depth (traffic-analysis resistance,
//! endpoint authentication at the transport layer) rather than missing
//! security outright. mDNS discovery is a separate, not-yet-built piece —
//! see the crate-level doc comment.

use std::net::SocketAddr;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, ToSocketAddrs};

/// Sanity cap on a single frame — not a protocol limit, just a guard against
/// a corrupt or hostile peer claiming an absurd length and forcing an
/// unbounded allocation before we've even validated anything.
const MAX_FRAME_LEN: u32 = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum DirectError {
    Io(std::io::Error),
    FrameTooLarge(u32),
}

impl From<std::io::Error> for DirectError {
    fn from(e: std::io::Error) -> Self {
        DirectError::Io(e)
    }
}

impl std::fmt::Display for DirectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DirectError::Io(e) => write!(f, "LAN direct-sync I/O error: {e}"),
            DirectError::FrameTooLarge(n) => write!(f, "peer sent an oversized frame ({n} bytes)"),
        }
    }
}

impl std::error::Error for DirectError {}

pub struct DirectListener(TcpListener);

impl DirectListener {
    pub async fn bind(addr: impl ToSocketAddrs) -> Result<Self, DirectError> {
        Ok(Self(TcpListener::bind(addr).await?))
    }

    pub fn local_addr(&self) -> Result<SocketAddr, DirectError> {
        Ok(self.0.local_addr()?)
    }

    /// Blocks until a peer connects. Callers typically loop this in a
    /// background task, spawning a handler per connection.
    pub async fn accept(&self) -> Result<(DirectConnection, SocketAddr), DirectError> {
        let (stream, addr) = self.0.accept().await?;
        Ok((DirectConnection(stream), addr))
    }
}

pub struct DirectConnection(TcpStream);

impl DirectConnection {
    pub async fn connect(addr: impl ToSocketAddrs) -> Result<Self, DirectError> {
        Ok(Self(TcpStream::connect(addr).await?))
    }

    pub fn peer_addr(&self) -> Result<SocketAddr, DirectError> {
        Ok(self.0.peer_addr()?)
    }

    /// Sends one opaque, length-prefixed frame.
    pub async fn send_frame(&mut self, bytes: &[u8]) -> Result<(), DirectError> {
        self.0.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
        self.0.write_all(bytes).await?;
        Ok(())
    }

    /// Reads one frame. `Ok(None)` means the peer closed the connection
    /// cleanly at a frame boundary (not mid-frame, which is a real error).
    pub async fn recv_frame(&mut self) -> Result<Option<Vec<u8>>, DirectError> {
        let mut len_bytes = [0u8; 4];
        match self.0.read_exact(&mut len_bytes).await {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e.into()),
        }

        let len = u32::from_be_bytes(len_bytes);
        if len > MAX_FRAME_LEN {
            return Err(DirectError::FrameTooLarge(len));
        }

        let mut buf = vec![0u8; len as usize];
        self.0.read_exact(&mut buf).await?;
        Ok(Some(buf))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn connected_pair() -> (DirectConnection, DirectConnection) {
        let listener = DirectListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (client_res, accept_res) =
            tokio::join!(DirectConnection::connect(addr), listener.accept());
        (client_res.unwrap(), accept_res.unwrap().0)
    }

    #[tokio::test]
    async fn send_then_recv_frame_roundtrips() {
        let (mut a, mut b) = connected_pair().await;
        a.send_frame(b"hello over tcp").await.unwrap();
        assert_eq!(b.recv_frame().await.unwrap().unwrap(), b"hello over tcp");
    }

    #[tokio::test]
    async fn multiple_frames_arrive_in_order() {
        let (mut a, mut b) = connected_pair().await;
        a.send_frame(b"first").await.unwrap();
        a.send_frame(b"second").await.unwrap();
        assert_eq!(b.recv_frame().await.unwrap().unwrap(), b"first");
        assert_eq!(b.recv_frame().await.unwrap().unwrap(), b"second");
    }

    #[tokio::test]
    async fn clean_close_yields_none() {
        let (a, mut b) = connected_pair().await;
        drop(a);
        assert!(b.recv_frame().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn empty_frame_is_a_valid_frame() {
        let (mut a, mut b) = connected_pair().await;
        a.send_frame(b"").await.unwrap();
        assert_eq!(b.recv_frame().await.unwrap().unwrap(), Vec::<u8>::new());
    }

    #[tokio::test]
    async fn oversized_length_prefix_is_rejected() {
        let (mut a, mut b) = connected_pair().await;
        // Bypass send_frame to write a claimed length past MAX_FRAME_LEN
        // directly — simulating a corrupt or hostile peer.
        a.0.write_all(&(MAX_FRAME_LEN + 1).to_be_bytes()).await.unwrap();
        assert!(matches!(b.recv_frame().await, Err(DirectError::FrameTooLarge(_))));
    }
}
