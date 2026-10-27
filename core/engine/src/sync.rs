//! Runs `Engine`'s seal/open over the relay mailbox and direct LAN TCP.
//! Callers decide when and with whom to sync.
//!
//! `EpochRotate` is delivered twice: on the regular mailbox and on each
//! member's stable control token. A device that missed a rotation can't read
//! the regular copy, since it's sealed under the epoch it lacks. Catch-up
//! requests and responses use the control channel for the same reason.

use std::net::SocketAddr;
use std::time::Duration;

use stash_schema::version::{self, Received, VersionError};
use stash_schema::{ControlEnvelope, DeviceId, LogEntry, MailboxToken, WireEnvelope};
use stash_transport::{DirectConnection, DirectError, MailboxClient, TransportError};
use tokio::sync::Mutex as AsyncMutex;

use crate::{Engine, EngineError};

#[derive(Debug)]
pub enum SyncError {
    Engine(EngineError),
    Transport(TransportError),
    Direct(DirectError),
    /// The other device speaks another protocol version.
    Incompatible(VersionError),
}

impl From<EngineError> for SyncError {
    fn from(e: EngineError) -> Self {
        SyncError::Engine(e)
    }
}

impl From<TransportError> for SyncError {
    fn from(e: TransportError) -> Self {
        SyncError::Transport(e)
    }
}

impl From<DirectError> for SyncError {
    fn from(e: DirectError) -> Self {
        SyncError::Direct(e)
    }
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::Engine(e) => write!(f, "{e}"),
            SyncError::Transport(e) => write!(f, "{e}"),
            SyncError::Direct(e) => write!(f, "{e}"),
            SyncError::Incompatible(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SyncError {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub applied: usize,
    /// Envelopes that failed to decode, decrypt or verify. Dropped, not fatal.
    pub rejected: usize,
    /// Messages from devices on another protocol version. Dropped: they can't be read.
    pub incompatible: usize,
}

/// Decodes each frame and hands it to `open`, which returns whether it applied.
fn apply_frames<T>(
    frames: Vec<Vec<u8>>,
    decode: impl Fn(&[u8]) -> Received<T>,
    mut open: impl FnMut(&T) -> bool,
) -> SyncSummary {
    let mut summary = SyncSummary::default();
    for bytes in frames {
        match decode(&bytes) {
            Received::Message(message) if open(&message) => summary.applied += 1,
            Received::Message(_) | Received::Malformed => summary.rejected += 1,
            Received::Incompatible(_) => summary.incompatible += 1,
        }
    }
    summary
}

fn apply_mailbox_frames(engine: &mut Engine, now_ms: u64, frames: Vec<Vec<u8>>) -> SyncSummary {
    apply_frames(frames, version::decode::<WireEnvelope>, |envelope| {
        engine.open_from_mailbox(now_ms, envelope).is_ok()
    })
}

fn apply_control_frames(engine: &mut Engine, now_ms: u64, frames: Vec<Vec<u8>>) -> SyncSummary {
    apply_frames(frames, version::decode::<stash_schema::ControlEnvelope>, |envelope| {
        engine.open_from_control(now_ms, envelope).is_ok()
    })
}

pub async fn pull_and_apply(
    engine: &mut Engine,
    client: &MailboxClient,
    now_ms: u64,
) -> Result<SyncSummary, SyncError> {
    let raw = client.pull(&engine.own_mailbox_token()?).await?;
    Ok(apply_mailbox_frames(engine, now_ms, raw))
}

/// `pull_and_apply` for a shared engine: locks it only to read the token and
/// to apply, not during the pull.
pub async fn pull_and_apply_shared(
    engine: &AsyncMutex<Engine>,
    client: &MailboxClient,
    now_ms: u64,
) -> Result<SyncSummary, SyncError> {
    let token = engine.lock().await.own_mailbox_token()?;
    let raw = client.pull(&token).await?;
    Ok(apply_mailbox_frames(&mut *engine.lock().await, now_ms, raw))
}

pub async fn broadcast(engine: &Engine, client: &MailboxClient, entry: &LogEntry) -> Result<(), SyncError> {
    push_sealed(client, engine.seal_for_all_members(entry)?).await
}

/// Pushes the output of `Engine::seal_for_all_members`. Needs no engine, so
/// callers can release the engine lock before the network calls.
pub async fn push_sealed(client: &MailboxClient, sealed: Vec<(MailboxToken, WireEnvelope)>) -> Result<(), SyncError> {
    for (token, envelope) in sealed {
        let bytes = version::encode(&envelope);
        client.push(&token, bytes).await?;
    }
    Ok(())
}

/// Pushes control envelopes, see `push_sealed`.
pub async fn push_control(client: &MailboxClient, sealed: Vec<ControlEnvelope>) -> Result<(), SyncError> {
    for envelope in sealed {
        let bytes = version::encode(&envelope);
        client.push(&envelope.control_token, bytes).await?;
    }
    Ok(())
}

/// Sends via `broadcast` and also leaves a copy on each member's control
/// token, so members offline for the rotation still find it later.
pub async fn broadcast_epoch_rotate(
    engine: &Engine,
    client: &MailboxClient,
    rotate: &stash_schema::EpochRotate,
) -> Result<(), SyncError> {
    let entry = LogEntry::EpochRotate(rotate.clone());
    broadcast(engine, client, &entry).await?;
    push_control(client, engine.seal_for_control_all_members(&entry)?).await
}

/// Tells a removed device about its removal, on its control token: the
/// regular broadcasts skip it, since it's no longer a member. Applying the
/// leave persists the removal on that device. Push it with `push_control`.
pub fn seal_removal_notice(
    engine: &Engine,
    removed: DeviceId,
    leave: &stash_schema::MembershipOp,
    rotate: &stash_schema::EpochRotate,
) -> Result<Vec<ControlEnvelope>, EngineError> {
    [
        LogEntry::Membership(leave.clone()),
        LogEntry::EpochRotate(rotate.clone()),
    ]
    .iter()
    .map(|entry| engine.seal_for_control(removed, entry))
    .collect()
}

/// Recovery path for a stale or epoch-less device. Needs no current epoch.
pub async fn pull_and_apply_control(
    engine: &mut Engine,
    client: &MailboxClient,
    now_ms: u64,
) -> Result<SyncSummary, SyncError> {
    let raw = client.pull(&engine.own_control_token()).await?;
    Ok(apply_control_frames(engine, now_ms, raw))
}

/// `pull_and_apply_control` for a shared engine, see `pull_and_apply_shared`.
pub async fn pull_and_apply_control_shared(
    engine: &AsyncMutex<Engine>,
    client: &MailboxClient,
    now_ms: u64,
) -> Result<SyncSummary, SyncError> {
    let token = engine.lock().await.own_control_token();
    let raw = client.pull(&token).await?;
    Ok(apply_control_frames(&mut *engine.lock().await, now_ms, raw))
}

/// Uses a dedicated pairing token, not the control token: `pull_and_apply_control`
/// drains that one and would discard the response. Safe before `recipient` is
/// trusted because `PairResponse` is signed and its secret is X25519-wrapped.
pub async fn deliver_pair_response(
    client: &MailboxClient,
    recipient: &DeviceId,
    response: &stash_schema::PairResponse,
) -> Result<(), SyncError> {
    let token = stash_crdt::pair_response_token(recipient);
    let bytes = version::encode(response);
    client.push(&token, bytes).await?;
    Ok(())
}

/// Returns every entry that decodes, in order: the pull drains the mailbox,
/// so the caller picks one. Unverified; see `Engine::check_pair_response`.
pub async fn poll_pair_responses(
    client: &MailboxClient,
    own_device_id: &DeviceId,
) -> Result<Vec<stash_schema::PairResponse>, SyncError> {
    let token = stash_crdt::pair_response_token(own_device_id);
    let raw = client.pull(&token).await?;
    let mut responses = Vec::new();
    let mut incompatible = None;
    for bytes in &raw {
        match version::decode::<stash_schema::PairResponse>(bytes) {
            Received::Message(response) => responses.push(response),
            Received::Incompatible(e) => incompatible = Some(e),
            Received::Malformed => {}
        }
    }
    match incompatible {
        Some(e) if responses.is_empty() => Err(SyncError::Incompatible(e)),
        _ => Ok(responses),
    }
}

pub async fn send_over_direct(
    conn: &mut DirectConnection,
    engine: &Engine,
    recipient: DeviceId,
    entry: &LogEntry,
) -> Result<(), SyncError> {
    let (_token, envelope) = engine.seal_for(recipient, entry)?;
    let bytes = version::encode(&envelope);
    conn.send_frame(&bytes).await?;
    Ok(())
}

/// Applies frames until the peer closes its write side.
pub async fn recv_over_direct(
    conn: &mut DirectConnection,
    engine: &mut Engine,
    now_ms: u64,
) -> Result<SyncSummary, SyncError> {
    let frames = recv_frames(conn).await?;
    Ok(apply_mailbox_frames(engine, now_ms, frames))
}

/// `recv_over_direct` for a shared engine: reads every frame first and locks
/// only to apply them. The peer decides when it closes, so this gives up
/// after `timeout`.
pub async fn recv_over_direct_shared(
    conn: &mut DirectConnection,
    engine: &AsyncMutex<Engine>,
    now_ms: u64,
    timeout: Duration,
) -> Result<SyncSummary, SyncError> {
    let frames = tokio::time::timeout(timeout, recv_frames(conn))
        .await
        .map_err(|_| DirectError::Io(std::io::ErrorKind::TimedOut.into()))??;
    Ok(apply_mailbox_frames(&mut *engine.lock().await, now_ms, frames))
}

async fn recv_frames(conn: &mut DirectConnection) -> Result<Vec<Vec<u8>>, SyncError> {
    let mut frames = Vec::new();
    while let Some(bytes) = conn.recv_frame().await? {
        frames.push(bytes);
    }
    Ok(frames)
}

/// Informational only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendPath {
    Direct,
    Relay,
}

/// Tries direct LAN first if `known_addr` is set, falling back to the relay
/// on any failure or timeout. Errors only if the relay also fails.
pub async fn send_to_peer(
    engine: &Engine,
    recipient: DeviceId,
    entry: &LogEntry,
    known_addr: Option<SocketAddr>,
    mailbox_client: &MailboxClient,
    direct_timeout: Duration,
) -> Result<SendPath, SyncError> {
    if let Some(addr) = known_addr {
        let attempt = async {
            let mut conn = DirectConnection::connect(addr).await?;
            send_over_direct(&mut conn, engine, recipient, entry).await
        };
        if tokio::time::timeout(direct_timeout, attempt)
            .await
            .is_ok_and(|r| r.is_ok())
        {
            return Ok(SendPath::Direct);
        }
    }

    let (token, envelope) = engine.seal_for(recipient, entry)?;
    let bytes = version::encode(&envelope);
    mailbox_client.push(&token, bytes).await?;
    Ok(SendPath::Relay)
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
