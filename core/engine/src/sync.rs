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
mod tests {
    use super::*;
    use stash_crypto::DeviceIdentity;
    use stash_schema::ItemOp;

    async fn spawn_test_relay() -> (MailboxClient, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let state = stash_server::AppState::open(dir.path()).unwrap();
        let router = stash_server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (MailboxClient::new(format!("http://{addr}")), dir)
    }

    fn now() -> u64 {
        1_700_000_000_000
    }

    /// The capstone test: two independent `Engine`s, a real HTTP relay, and
    /// nothing mocked. A adds an item, broadcasts it for real, and B — after
    /// pulling from its own mailbox over the actual socket — has it too.
    #[tokio::test]
    async fn item_sync_over_a_real_relay_converges_two_engines() {
        let (client, _dir) = spawn_test_relay().await;

        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let mut b = Engine::new_genesis(DeviceIdentity::generate());
        b.apply_membership_op(&a.own_join_op()).unwrap();
        a.apply_membership_op(&b.own_join_op()).unwrap();
        // Pairing (PAIR_REQUEST/RESPONSE) establishes the shared epoch 1 out
        // of band — not modeled here, so just copy it directly (same
        // shortcut engine's own tests already use).
        b.epoch = a.current_epoch().cloned();

        let op = a.add_item(now(), "text/plain", b"hello from A".to_vec());
        let item_id = match &op {
            ItemOp::Add(item) => item.item_id,
            _ => unreachable!(),
        };

        broadcast(&a, &client, &LogEntry::Item(op)).await.unwrap();

        let summary = pull_and_apply(&mut b, &client, now()).await.unwrap();
        assert_eq!(summary, SyncSummary { applied: 1, rejected: 0 });
        assert_eq!(b.get_item(&item_id).unwrap().inline_payload, b"hello from A");
    }

    #[tokio::test]
    async fn pulling_an_empty_mailbox_applies_nothing() {
        let (client, _dir) = spawn_test_relay().await;
        let mut engine = Engine::new_genesis(DeviceIdentity::generate());

        let summary = pull_and_apply(&mut engine, &client, now()).await.unwrap();
        assert_eq!(summary, SyncSummary::default());
    }

    #[tokio::test]
    async fn a_stray_garbage_frame_is_rejected_not_fatal() {
        let (client, _dir) = spawn_test_relay().await;
        let mut engine = Engine::new_genesis(DeviceIdentity::generate());
        let token = engine.own_mailbox_token().unwrap();

        client.push(&token, b"not a wire envelope".to_vec()).await.unwrap();

        let summary = pull_and_apply(&mut engine, &client, now()).await.unwrap();
        assert_eq!(summary, SyncSummary { applied: 0, rejected: 1 });
    }

    /// The direct-LAN analog of `item_sync_over_a_real_relay_converges_two_engines`:
    /// same two `Engine`s, same real crypto, but the bytes travel over a
    /// plain TCP socket between them instead of through a relay.
    #[tokio::test]
    async fn item_sync_over_a_direct_tcp_connection_converges_two_engines() {
        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let mut b = Engine::new_genesis(DeviceIdentity::generate());
        b.apply_membership_op(&a.own_join_op()).unwrap();
        a.apply_membership_op(&b.own_join_op()).unwrap();
        b.epoch = a.current_epoch().cloned();

        let op = a.add_item(now(), "text/plain", b"hello over LAN".to_vec());
        let item_id = match &op {
            ItemOp::Add(item) => item.item_id,
            _ => unreachable!(),
        };

        let listener = stash_transport::DirectListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let b_device_id = b.device_id();

        let (dialer_conn, accepted_conn) =
            tokio::join!(stash_transport::DirectConnection::connect(addr), listener.accept());
        let mut dialer_conn = dialer_conn.unwrap();
        let (mut accepted_conn, _peer_addr) = accepted_conn.unwrap();

        send_over_direct(&mut dialer_conn, &a, b_device_id, &LogEntry::Item(op))
            .await
            .unwrap();
        drop(dialer_conn); // close the write side so recv_over_direct's read loop terminates

        let summary = recv_over_direct(&mut accepted_conn, &mut b, now()).await.unwrap();
        assert_eq!(summary, SyncSummary { applied: 1, rejected: 0 });
        assert_eq!(b.get_item(&item_id).unwrap().inline_payload, b"hello over LAN");
    }

    /// Sets up two paired engines and a real relay; returns everything a
    /// `send_to_peer` test needs. `b`'s `DirectListener` is left unbound —
    /// tests that want a live direct path bind + accept it themselves.
    async fn paired_engines_with_relay() -> (Engine, Engine, MailboxClient, tempfile::TempDir) {
        let (client, dir) = spawn_test_relay().await;
        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let mut b = Engine::new_genesis(DeviceIdentity::generate());
        b.apply_membership_op(&a.own_join_op()).unwrap();
        a.apply_membership_op(&b.own_join_op()).unwrap();
        b.epoch = a.current_epoch().cloned();
        (a, b, client, dir)
    }

    #[tokio::test]
    async fn send_to_peer_prefers_direct_when_a_live_address_is_known() {
        let (mut a, mut b, client, _dir) = paired_engines_with_relay().await;
        let b_device_id = b.device_id();

        let listener = stash_transport::DirectListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let op = a.add_item(now(), "text/plain", b"prefer direct".to_vec());
        let item_id = match &op {
            ItemOp::Add(item) => item.item_id,
            _ => unreachable!(),
        };
        let entry = LogEntry::Item(op);

        let (send_result, accept_result) = tokio::join!(
            send_to_peer(&a, b_device_id, &entry, Some(addr), &client, Duration::from_secs(2)),
            listener.accept(),
        );
        let path = send_result.unwrap();
        let (mut accepted_conn, _peer_addr) = accept_result.unwrap();

        assert_eq!(path, SendPath::Direct);
        recv_over_direct(&mut accepted_conn, &mut b, now()).await.unwrap();
        assert_eq!(b.get_item(&item_id).unwrap().inline_payload, b"prefer direct");

        // Nothing should have gone through the relay too.
        let summary = pull_and_apply(&mut b, &client, now()).await.unwrap();
        assert_eq!(summary, SyncSummary::default());
    }

    #[tokio::test]
    async fn send_to_peer_falls_back_to_relay_with_no_known_address() {
        let (mut a, mut b, client, _dir) = paired_engines_with_relay().await;
        let b_device_id = b.device_id();

        let op = a.add_item(now(), "text/plain", b"no address known".to_vec());
        let item_id = match &op {
            ItemOp::Add(item) => item.item_id,
            _ => unreachable!(),
        };

        let path = send_to_peer(&a, b_device_id, &LogEntry::Item(op), None, &client, Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(path, SendPath::Relay);

        let summary = pull_and_apply(&mut b, &client, now()).await.unwrap();
        assert_eq!(summary, SyncSummary { applied: 1, rejected: 0 });
        assert_eq!(b.get_item(&item_id).unwrap().inline_payload, b"no address known");
    }

    #[tokio::test]
    async fn send_to_peer_falls_back_to_relay_when_direct_is_refused() {
        let (mut a, mut b, client, _dir) = paired_engines_with_relay().await;
        let b_device_id = b.device_id();

        // Bind then immediately drop the listener: the port is very likely
        // to still refuse connections (nothing accepting on it), simulating
        // "the address I knew for this peer is no longer live."
        let dead_addr = {
            let listener = stash_transport::DirectListener::bind("127.0.0.1:0").await.unwrap();
            listener.local_addr().unwrap()
        };

        let op = a.add_item(now(), "text/plain", b"direct is stale".to_vec());
        let item_id = match &op {
            ItemOp::Add(item) => item.item_id,
            _ => unreachable!(),
        };

        let path = send_to_peer(
            &a,
            b_device_id,
            &LogEntry::Item(op),
            Some(dead_addr),
            &client,
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        assert_eq!(path, SendPath::Relay);

        let summary = pull_and_apply(&mut b, &client, now()).await.unwrap();
        assert_eq!(summary, SyncSummary { applied: 1, rejected: 0 });
        assert_eq!(b.get_item(&item_id).unwrap().inline_payload, b"direct is stale");
    }

    /// The full recovery story over a real relay: D is offline for a
    /// rotation, `broadcast_epoch_rotate` double-delivers it (regular +
    /// control channel), D's regular mailbox has nothing it can use, but
    /// `pull_and_apply_control` against its own stable token finds the
    /// breadcrumb and brings it current — no re-pairing.
    #[tokio::test]
    async fn device_offline_during_rotation_recovers_by_polling_its_control_token() {
        let (client, _dir) = spawn_test_relay().await;

        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let c = Engine::new_genesis(DeviceIdentity::generate());
        let mut d = Engine::new_genesis(DeviceIdentity::generate());
        a.apply_membership_op(&c.own_join_op()).unwrap();
        a.apply_membership_op(&d.own_join_op()).unwrap();
        d.apply_membership_op(&a.own_join_op()).unwrap();
        d.apply_membership_op(&c.own_join_op()).unwrap();
        d.epoch = a.current_epoch().cloned();

        // D goes offline; A removes C and rotates while D can't be reached.
        let (_leave, rotate) = a.remove_device(c.device_id(), 2).unwrap();
        broadcast_epoch_rotate(&a, &client, &rotate).await.unwrap();

        // D's regular mailbox (still addressed under its stale epoch 1) has
        // nothing usable — the epoch-2 delivery went to a different address
        // entirely and wouldn't decrypt for D even if it found it.
        let stale_summary = pull_and_apply(&mut d, &client, now()).await.unwrap();
        assert_eq!(stale_summary, SyncSummary::default());
        assert!(d.current_epoch() != a.current_epoch());

        // D comes back online and checks its stable control token instead.
        let recovery_summary = pull_and_apply_control(&mut d, &client, now()).await.unwrap();
        assert_eq!(recovery_summary, SyncSummary { applied: 1, rejected: 0 });
        assert_eq!(d.current_epoch(), a.current_epoch());
    }

    /// `deliver_pair_response`/`poll_pair_response` round-trip over a real
    /// relay, and — the reason they use a dedicated token instead of
    /// `stash_crdt::control_token` — a `pull_and_apply_control` against the
    /// same device in between doesn't consume (or choke on) the response
    /// sitting there, because it lives at a different address entirely.
    #[tokio::test]
    async fn pair_response_delivered_via_relay_survives_an_unrelated_control_poll() {
        let (client, _dir) = spawn_test_relay().await;

        let mut existing = Engine::new_genesis(DeviceIdentity::generate());
        let mut new_device = Engine::new_genesis(DeviceIdentity::generate());

        let request = new_device.pair_request();
        let response = existing.accept_pair_request(&request).unwrap();
        deliver_pair_response(&client, &new_device.device_id(), &response).await.unwrap();

        // An unrelated poll of the new device's general control token
        // shouldn't see (or discard) the pairing response.
        let control_summary = pull_and_apply_control(&mut new_device, &client, now()).await.unwrap();
        assert_eq!(control_summary, SyncSummary::default());

        let polled = poll_pair_response(&client, &new_device.device_id()).await.unwrap();
        assert_eq!(polled, Some(response));
    }

    /// D misses *two* rotations in a row while offline — not just one. Both
    /// breadcrumbs accumulate at D's control token (it's a real queue, not
    /// a single overwritten slot), and a single poll on reconnect walks
    /// through both, landing D on the latest epoch — not stuck one behind,
    /// and not requiring D to reconnect between each individual rotation.
    #[tokio::test]
    async fn device_offline_across_multiple_rotations_catches_up_in_one_poll() {
        let (client, _dir) = spawn_test_relay().await;

        let mut a = Engine::new_genesis(DeviceIdentity::generate());
        let c = Engine::new_genesis(DeviceIdentity::generate());
        let e = Engine::new_genesis(DeviceIdentity::generate());
        let mut d = Engine::new_genesis(DeviceIdentity::generate());
        for other in [&c, &e, &d] {
            a.apply_membership_op(&other.own_join_op()).unwrap();
        }
        for other in [&a, &c, &e] {
            d.apply_membership_op(&other.own_join_op()).unwrap();
        }
        d.epoch = a.current_epoch().cloned();
        let epoch_1 = d.current_epoch().cloned();

        // D goes offline for both of these.
        let (_leave1, rotate1) = a.remove_device(c.device_id(), 2).unwrap();
        broadcast_epoch_rotate(&a, &client, &rotate1).await.unwrap();
        let (_leave2, rotate2) = a.remove_device(e.device_id(), 3).unwrap();
        broadcast_epoch_rotate(&a, &client, &rotate2).await.unwrap();

        // Sanity: D is still exactly where it started — nothing updates it
        // behind its back just because A rotated twice.
        assert_eq!(d.current_epoch(), epoch_1.as_ref());

        // One reconnect, one poll — both breadcrumbs were queued.
        let recovery_summary = pull_and_apply_control(&mut d, &client, now()).await.unwrap();
        assert_eq!(recovery_summary, SyncSummary { applied: 2, rejected: 0 });
        assert_eq!(d.current_epoch(), a.current_epoch());
        assert_eq!(d.current_epoch().unwrap().epoch, 3);
    }
}
