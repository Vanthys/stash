//! Runs `Engine`'s seal/open over the relay mailbox; `direct` does the same
//! over the LAN. Callers decide when and with whom to sync.
//!
//! `EpochRotate` is delivered twice: on the regular mailbox and on each
//! member's stable control token. A device that missed a rotation can't read
//! the regular copy, since it's sealed under the epoch it lacks. Digests
//! and the epoch they bring back use the control channel for the same reason.

use stash_schema::version::{self, Received, VersionError};
use stash_schema::{DeviceId, LogEntry, WireEnvelope};
use stash_transport::{DirectError, MailboxClient, TransportError};
use tokio::sync::Mutex as AsyncMutex;

use crate::{ControlFor, Engine, EngineError, SealedFor};

#[derive(Debug)]
pub enum SyncError {
    Engine(EngineError),
    Transport(TransportError),
    Direct(DirectError),
    /// The other device speaks another protocol version.
    Incompatible(VersionError),
    /// A LAN peer didn't sign for what it was sent, so it may not have it.
    NoAck,
    /// A LAN peer sent more than one connection may carry.
    OverLimit,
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
            SyncError::NoAck => write!(f, "the LAN peer didn't confirm the delivery"),
            SyncError::OverLimit => write!(f, "the LAN peer sent more than one connection may carry"),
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
pub async fn push_sealed(client: &MailboxClient, sealed: Vec<SealedFor>) -> Result<(), SyncError> {
    for (_, token, envelope) in sealed {
        let bytes = version::encode(&envelope);
        client.push(&token, bytes).await?;
    }
    Ok(())
}

/// Pushes control envelopes, see `push_sealed`.
pub async fn push_control(client: &MailboxClient, sealed: Vec<ControlFor>) -> Result<(), SyncError> {
    for (_, envelope) in sealed {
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
) -> Result<Vec<ControlFor>, EngineError> {
    [
        LogEntry::Membership(leave.clone()),
        LogEntry::EpochRotate(rotate.clone()),
    ]
    .iter()
    .map(|entry| Ok((removed, engine.seal_for_control(removed, entry)?)))
    .collect()
}

/// Recovery path for a stale or epoch-less device. Needs no current epoch.
/// Pulls every member's control token for this device in one request.
pub async fn pull_and_apply_control(
    engine: &mut Engine,
    client: &MailboxClient,
    now_ms: u64,
) -> Result<SyncSummary, SyncError> {
    let raw = client.pull_many(&engine.own_control_tokens()).await?;
    Ok(apply_control_frames(engine, now_ms, raw.concat()))
}

/// `pull_and_apply_control` for a shared engine, see `pull_and_apply_shared`.
pub async fn pull_and_apply_control_shared(
    engine: &AsyncMutex<Engine>,
    client: &MailboxClient,
    now_ms: u64,
) -> Result<SyncSummary, SyncError> {
    let tokens = engine.lock().await.own_control_tokens();
    let raw = client.pull_many(&tokens).await?;
    Ok(apply_control_frames(&mut *engine.lock().await, now_ms, raw.concat()))
}

/// Leaves the response where the request's secret says, sealed under it, so
/// the relay sees no device id. See `stash_crdt::seal_pair_response`.
pub async fn deliver_pair_response(
    client: &MailboxClient,
    request: &stash_schema::PairRequest,
    response: &stash_schema::PairResponse,
) -> Result<(), SyncError> {
    let sealed = stash_crdt::seal_pair_response(&request.secret, response).map_err(EngineError::from)?;
    client
        .push(
            &stash_crdt::pair_response_token(&request.secret),
            version::encode(&sealed),
        )
        .await?;
    Ok(())
}

/// Returns every response to this run's `pair_request` that opens, in order:
/// the pull drains the mailbox, so the caller picks one. Unverified; see
/// `Engine::check_pair_response`.
pub async fn poll_pair_responses(
    engine: &AsyncMutex<Engine>,
    client: &MailboxClient,
) -> Result<Vec<stash_schema::PairResponse>, SyncError> {
    let token = engine.lock().await.pair_response_token();
    let raw = client.pull(&token).await?;
    let engine = engine.lock().await;
    let mut responses = Vec::new();
    let mut incompatible = None;
    for bytes in &raw {
        match version::decode::<stash_schema::SealedBytes>(bytes) {
            Received::Message(sealed) => responses.extend(engine.open_relayed_pair_response(&sealed)),
            Received::Incompatible(e) => incompatible = Some(e),
            Received::Malformed => {}
        }
    }
    match incompatible {
        Some(e) if responses.is_empty() => Err(SyncError::Incompatible(e)),
        _ => Ok(responses),
    }
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
