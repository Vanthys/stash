//! Drives `Engine`'s seal/open helpers against real `stash_transport`
//! connections — mailbox relay (`pull_and_apply`/`broadcast`) and direct LAN
//! TCP (`send_over_direct`/`recv_over_direct`) — the thing `Engine`'s own
//! module doc calls "the async actor event loop." Intentionally small: pull
//! what's queued or receive what's sent, apply each envelope, push what
//! needs sending. No polling interval/scheduling policy lives here —
//! callers (eventually `bridge/`) decide when and who to sync with.
//!
//! `send_to_peer` is the one bit of actual *policy*: direct LAN is strictly
//! an optimization, never a requirement — correctness only needs *some*
//! path to work, not a specific one (technical.md's "zero internet" goal
//! means direct isn't just "faster than the relay" either; it's also the
//! only path that works with no WAN uplink at all). So it tries a direct
//! connection if an address is known, and falls back to the relay on
//! anything short of success — timeout, refused, unreachable. Peer
//! discovery (mDNS, or anything else that produces a `SocketAddr` to try)
//! is deliberately not this function's job; it just takes an
//! `Option<SocketAddr>` from wherever the caller got one.
//!
//! `broadcast_epoch_rotate`/`pull_and_apply_control` are the other bit of
//! policy: `EpochRotate` gets double-delivered, once regularly (reaching
//! members online right now) and once as a durable breadcrumb on every
//! member's *stable* control token (`Engine::seal_for_control`/
//! `open_from_control`, `stash_crdt::control`) — solving what used to be a
//! structural deadlock, where a device offline for a rotation could never
//! even learn one happened, since the message that would tell it was
//! itself sealed under the epoch it didn't have. `EpochCatchupRequest`/
//! `Response` ride the same control channel (there's no dedicated
//! send-a-request helper yet — `Engine::seal_for_control` plus a plain
//! `MailboxClient::push` covers it today), for the same underlying reason:
//! neither side of that exchange is on the same epoch by definition.

use std::net::SocketAddr;
use std::time::Duration;

use stash_schema::{wire, DeviceId, LogEntry, WireEnvelope};
use stash_transport::{DirectConnection, DirectError, MailboxClient, TransportError};

use crate::{Engine, EngineError};

#[derive(Debug)]
pub enum SyncError {
    Engine(EngineError),
    Transport(TransportError),
    Direct(DirectError),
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
        }
    }
}

impl std::error::Error for SyncError {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub applied: usize,
    /// Envelopes that failed to decode/decrypt/verify — dropped rather than
    /// treated as fatal, since a malformed or stale frame from the mailbox
    /// shouldn't take the whole pull down.
    pub rejected: usize,
}

/// Pulls everything currently queued in this device's own mailbox and
/// applies each envelope in order. Does not push anything — see
/// `broadcast` for the outbound half.
pub async fn pull_and_apply(
    engine: &mut Engine,
    client: &MailboxClient,
    now_ms: u64,
) -> Result<SyncSummary, SyncError> {
    let token = engine.own_mailbox_token()?;
    let raw = client.pull(&token).await?;

    let mut summary = SyncSummary::default();
    for bytes in raw {
        let Ok(envelope) = wire::decode::<WireEnvelope>(&bytes) else {
            summary.rejected += 1;
            continue;
        };
        match engine.open_from_mailbox(now_ms, &envelope) {
            Ok(_) => summary.applied += 1,
            Err(_) => summary.rejected += 1,
        }
    }
    Ok(summary)
}

/// Seals `entry` for every other active member and pushes each envelope to
/// that member's mailbox.
pub async fn broadcast(engine: &Engine, client: &MailboxClient, entry: &LogEntry) -> Result<(), SyncError> {
    for (token, envelope) in engine.seal_for_all_members(entry)? {
        let bytes = wire::encode(&envelope).expect("a freshly sealed WireEnvelope always encodes");
        client.push(&token, bytes).await?;
    }
    Ok(())
}

/// Broadcasts an `EpochRotate` *both* ways: the regular route (reaching
/// members who are online right now, same as `broadcast`) and as a durable
/// breadcrumb on every member's stable control token, so a member that was
/// offline for the regular delivery still finds it whenever it reconnects —
/// no matter how many rotations it missed while away. See
/// `Engine::open_from_control` and `stash_crdt::control`.
pub async fn broadcast_epoch_rotate(
    engine: &Engine,
    client: &MailboxClient,
    rotate: &stash_schema::EpochRotate,
) -> Result<(), SyncError> {
    let entry = LogEntry::EpochRotate(rotate.clone());
    broadcast(engine, client, &entry).await?;

    for envelope in engine.seal_for_control_all_members(&entry)? {
        let bytes = wire::encode(&envelope).expect("a freshly sealed ControlEnvelope always encodes");
        client.push(&envelope.control_token, bytes).await?;
    }
    Ok(())
}

/// Pulls everything queued at this device's *stable* control token and
/// applies each — the recovery path for a device that's stale or has no
/// epoch at all yet (an `EpochRotate` breadcrumb, or a
/// `EpochCatchupRequest`/`Response` in transit), which is exactly why this
/// doesn't require a current epoch the way `pull_and_apply` does.
pub async fn pull_and_apply_control(
    engine: &mut Engine,
    client: &MailboxClient,
    now_ms: u64,
) -> Result<SyncSummary, SyncError> {
    let token = engine.own_control_token();
    let raw = client.pull(&token).await?;

    let mut summary = SyncSummary::default();
    for bytes in raw {
        let Ok(envelope) = wire::decode::<stash_schema::ControlEnvelope>(&bytes) else {
            summary.rejected += 1;
            continue;
        };
        match engine.open_from_control(now_ms, &envelope) {
            Ok(_) => summary.applied += 1,
            Err(_) => summary.rejected += 1,
        }
    }
    Ok(summary)
}

/// Pushes a pairing response to `recipient`'s stable pairing-response token
/// (`stash_crdt::pair_response_token` — deliberately *not* the general
/// control token: that one's drained wholesale by `pull_and_apply_control`,
/// which would silently discard a `PairResponse` sitting there) — usable
/// even though `recipient` isn't a member of anything yet, since the token
/// needs nothing but a public device id. Content-blind to the relay, safe to
/// send before `recipient` is trusted because `PairResponse` carries its own
/// signature and X25519-wrapped secret (see `stash_crdt::pairing`) — this
/// function makes no trust decisions of its own, it just moves bytes.
pub async fn deliver_pair_response(
    client: &MailboxClient,
    recipient: &DeviceId,
    response: &stash_schema::PairResponse,
) -> Result<(), SyncError> {
    let token = stash_crdt::pair_response_token(recipient);
    let bytes = wire::encode(response).expect("a freshly built PairResponse always encodes");
    client.push(&token, bytes).await?;
    Ok(())
}

/// Polls this device's own pairing-response token for a `PairResponse` left
/// by `deliver_pair_response`, returning the first entry that decodes as
/// one. `None` just means nothing's arrived yet (accepting device hasn't run,
/// is using manual QR/paste instead, or the relay is unreachable) — same
/// decode-or-skip approach as `pull_and_apply_control`, and just as much not
/// this function's job to verify the signature or wrap — that's
/// `stash_crdt::pairing::apply_pair_response`'s.
pub async fn poll_pair_response(
    client: &MailboxClient,
    own_device_id: &DeviceId,
) -> Result<Option<stash_schema::PairResponse>, SyncError> {
    let token = stash_crdt::pair_response_token(own_device_id);
    let raw = client.pull(&token).await?;
    Ok(raw.iter().find_map(|bytes| wire::decode::<stash_schema::PairResponse>(bytes).ok()))
}

/// Seals `entry` for `recipient` and sends it over an already-connected
/// direct LAN connection — the transport-agnostic counterpart to a single
/// mailbox `push`, minus the relay. Who `recipient` is and how `conn` got
/// connected (dialing a known address today; mDNS discovery eventually) is
/// the caller's problem.
pub async fn send_over_direct(
    conn: &mut DirectConnection,
    engine: &Engine,
    recipient: DeviceId,
    entry: &LogEntry,
) -> Result<(), SyncError> {
    let (_token, envelope) = engine.seal_for(recipient, entry)?;
    let bytes = wire::encode(&envelope).expect("a freshly sealed WireEnvelope always encodes");
    conn.send_frame(&bytes).await?;
    Ok(())
}

/// Reads and applies frames from a direct LAN connection until the peer
/// closes its write side (clean EOF). There's no request/response or
/// anti-entropy phase here — this is "apply whatever the peer chooses to
/// send," same scope as `pull_and_apply`.
pub async fn recv_over_direct(
    conn: &mut DirectConnection,
    engine: &mut Engine,
    now_ms: u64,
) -> Result<SyncSummary, SyncError> {
    let mut summary = SyncSummary::default();
    while let Some(bytes) = conn.recv_frame().await? {
        let Ok(envelope) = wire::decode::<WireEnvelope>(&bytes) else {
            summary.rejected += 1;
            continue;
        };
        match engine.open_from_mailbox(now_ms, &envelope) {
            Ok(_) => summary.applied += 1,
            Err(_) => summary.rejected += 1,
        }
    }
    Ok(summary)
}

/// Which path `send_to_peer` actually used — purely informational (logging,
/// tests, a "synced via LAN" indicator); nothing should branch on it for
/// correctness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendPath {
    Direct,
    Relay,
}

/// Sends `entry` to `recipient`, preferring a direct LAN connection when
/// `known_addr` is given, and falling back to the mailbox relay on anything
/// short of success (no address known, connect refused/unreachable, or the
/// attempt doesn't finish within `direct_timeout`). Only errors if *both*
/// fail — a `known_addr` that doesn't pan out is never itself an error.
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
        if tokio::time::timeout(direct_timeout, attempt).await.is_ok_and(|r| r.is_ok()) {
            return Ok(SendPath::Direct);
        }
        // Timed out, refused, unreachable, or the peer rejected the
        // envelope — all equally "direct didn't work this time," so fall
        // through to the relay rather than surfacing any of them.
    }

    let (token, envelope) = engine.seal_for(recipient, entry)?;
    let bytes = wire::encode(&envelope).expect("a freshly sealed WireEnvelope always encodes");
    mailbox_client.push(&token, bytes).await?;
    Ok(SendPath::Relay)
}


#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
