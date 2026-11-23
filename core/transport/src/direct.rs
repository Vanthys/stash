//! LAN direct sync over plain TCP with length-prefixed opaque frames.
//!
//! No TLS yet. Frames are already encrypted and signed `WireEnvelope`s.

use std::net::SocketAddr;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream, ToSocketAddrs};

/// Guards against a peer claiming a huge length to force a large allocation.
const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum DirectError {
    Io(std::io::Error),
    FrameTooLarge(usize),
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
            DirectError::FrameTooLarge(n) => write!(f, "frame over the size limit ({n} bytes)"),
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

    pub async fn send_frame(&mut self, bytes: &[u8]) -> Result<(), DirectError> {
        write_frame(&mut self.0, bytes).await
    }

    /// Closes the write side, so the peer sees the end of the frames and can answer.
    pub async fn finish(&mut self) -> Result<(), DirectError> {
        self.0.shutdown().await?;
        Ok(())
    }

    /// `Ok(None)` means the peer closed cleanly at a frame boundary.
    pub async fn recv_frame(&mut self) -> Result<Option<Vec<u8>>, DirectError> {
        read_frame(&mut self.0, MAX_FRAME_LEN).await
    }

    /// `recv_frame` with a lower size limit, for frames from unknown peers.
    pub async fn recv_frame_within(&mut self, max_len: usize) -> Result<Option<Vec<u8>>, DirectError> {
        read_frame(&mut self.0, max_len.min(MAX_FRAME_LEN)).await
    }

    /// For an exchange that reads and writes at the same time, e.g. to see
    /// the peer give up while waiting on the user.
    pub fn split(self) -> (FrameReader, FrameWriter) {
        let (read, write) = self.0.into_split();
        (FrameReader(read), FrameWriter(write))
    }
}

pub struct FrameReader(OwnedReadHalf);

impl FrameReader {
    /// Like `DirectConnection::recv_frame`.
    pub async fn recv_frame(&mut self) -> Result<Option<Vec<u8>>, DirectError> {
        read_frame(&mut self.0, MAX_FRAME_LEN).await
    }
}

pub struct FrameWriter(OwnedWriteHalf);

impl FrameWriter {
    pub async fn send_frame(&mut self, bytes: &[u8]) -> Result<(), DirectError> {
        write_frame(&mut self.0, bytes).await
    }
}

async fn write_frame(stream: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> Result<(), DirectError> {
    // The receiver would refuse it anyway.
    if bytes.len() > MAX_FRAME_LEN {
        return Err(DirectError::FrameTooLarge(bytes.len()));
    }
    stream.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
    stream.write_all(bytes).await?;
    Ok(())
}

async fn read_frame(stream: &mut (impl AsyncRead + Unpin), max_len: usize) -> Result<Option<Vec<u8>>, DirectError> {
    let mut len_bytes = [0u8; 4];
    match stream.read_exact(&mut len_bytes).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }

    let len = u32::from_be_bytes(len_bytes) as usize;
    if len > max_len {
        return Err(DirectError::FrameTooLarge(len));
    }

    // Grows as bytes arrive, so a claimed length alone allocates nothing.
    let mut buf = Vec::new();
    stream.take(len as u64).read_to_end(&mut buf).await?;
    if buf.len() < len {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    }
    Ok(Some(buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn connected_pair() -> (DirectConnection, DirectConnection) {
        let listener = DirectListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (client_res, accept_res) = tokio::join!(DirectConnection::connect(addr), listener.accept());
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
    async fn split_halves_carry_frames_both_ways() {
        let (a, mut b) = connected_pair().await;
        let (mut reader, mut writer) = a.split();
        writer.send_frame(b"ping").await.unwrap();
        assert_eq!(b.recv_frame().await.unwrap().unwrap(), b"ping");
        b.send_frame(b"pong").await.unwrap();
        assert_eq!(reader.recv_frame().await.unwrap().unwrap(), b"pong");
        drop(b);
        assert!(reader.recv_frame().await.unwrap().is_none());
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
        a.0.write_all(&(MAX_FRAME_LEN as u32 + 1).to_be_bytes()).await.unwrap();
        assert!(matches!(b.recv_frame().await, Err(DirectError::FrameTooLarge(_))));
    }

    #[tokio::test]
    async fn a_lower_limit_rejects_a_frame_the_default_allows() {
        let (mut a, mut b) = connected_pair().await;
        a.send_frame(&[0u8; 100]).await.unwrap();
        assert!(matches!(
            b.recv_frame_within(99).await,
            Err(DirectError::FrameTooLarge(100))
        ));
    }

    #[tokio::test]
    async fn a_frame_cut_short_is_an_error() {
        let (mut a, mut b) = connected_pair().await;
        a.0.write_all(&10u32.to_be_bytes()).await.unwrap();
        a.0.write_all(b"short").await.unwrap();
        drop(a);
        assert!(matches!(b.recv_frame().await, Err(DirectError::Io(_))));
    }

    #[tokio::test]
    async fn oversized_frame_is_refused_before_sending() {
        let (mut a, _b) = connected_pair().await;
        let too_big = vec![0u8; MAX_FRAME_LEN + 1];
        assert!(matches!(
            a.send_frame(&too_big).await,
            Err(DirectError::FrameTooLarge(_))
        ));
    }
}
