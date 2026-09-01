//! Unit tests for the sync coordinator (split out of sync.rs for
//! readability — see sync.rs's `#[path]` mod declaration).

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
