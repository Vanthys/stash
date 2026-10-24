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

#[tokio::test]
async fn item_sync_over_a_real_relay_converges_two_engines() {
    let (client, _dir) = spawn_test_relay().await;

    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    b.apply_membership_op(&a.own_join_op()).unwrap();
    a.apply_membership_op(&b.own_join_op()).unwrap();
    // Shortcut for pairing.
    b.epoch = a.current_epoch().cloned();

    let op = a.add_item(now(), "hello from A", Vec::new(), None).unwrap();
    let item_id = match &op {
        ItemOp::Add(item) => item.item_id,
        _ => unreachable!(),
    };

    broadcast(&a, &client, &LogEntry::Item(op)).await.unwrap();

    let summary = pull_and_apply(&mut b, &client, now()).await.unwrap();
    assert_eq!(
        summary,
        SyncSummary {
            applied: 1,
            rejected: 0,
            ..Default::default()
        }
    );
    assert_eq!(b.get_item(&item_id).unwrap().text, "hello from A");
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
    assert_eq!(
        summary,
        SyncSummary {
            applied: 0,
            rejected: 1,
            ..Default::default()
        }
    );
}

#[tokio::test]
async fn item_sync_over_a_direct_tcp_connection_converges_two_engines() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    b.apply_membership_op(&a.own_join_op()).unwrap();
    a.apply_membership_op(&b.own_join_op()).unwrap();
    b.epoch = a.current_epoch().cloned();

    let op = a.add_item(now(), "hello over LAN", Vec::new(), None).unwrap();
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
    assert_eq!(
        summary,
        SyncSummary {
            applied: 1,
            rejected: 0,
            ..Default::default()
        }
    );
    assert_eq!(b.get_item(&item_id).unwrap().text, "hello over LAN");
}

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

    let op = a.add_item(now(), "prefer direct", Vec::new(), None).unwrap();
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
    assert_eq!(b.get_item(&item_id).unwrap().text, "prefer direct");

    let summary = pull_and_apply(&mut b, &client, now()).await.unwrap();
    assert_eq!(summary, SyncSummary::default());
}

#[tokio::test]
async fn send_to_peer_falls_back_to_relay_with_no_known_address() {
    let (mut a, mut b, client, _dir) = paired_engines_with_relay().await;
    let b_device_id = b.device_id();

    let op = a.add_item(now(), "no address known", Vec::new(), None).unwrap();
    let item_id = match &op {
        ItemOp::Add(item) => item.item_id,
        _ => unreachable!(),
    };

    let path = send_to_peer(
        &a,
        b_device_id,
        &LogEntry::Item(op),
        None,
        &client,
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    assert_eq!(path, SendPath::Relay);

    let summary = pull_and_apply(&mut b, &client, now()).await.unwrap();
    assert_eq!(
        summary,
        SyncSummary {
            applied: 1,
            rejected: 0,
            ..Default::default()
        }
    );
    assert_eq!(b.get_item(&item_id).unwrap().text, "no address known");
}

#[tokio::test]
async fn send_to_peer_falls_back_to_relay_when_direct_is_refused() {
    let (mut a, mut b, client, _dir) = paired_engines_with_relay().await;
    let b_device_id = b.device_id();

    // A just-released port should refuse connections.
    let dead_addr = {
        let listener = stash_transport::DirectListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap()
    };

    let op = a.add_item(now(), "direct is stale", Vec::new(), None).unwrap();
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
    assert_eq!(
        summary,
        SyncSummary {
            applied: 1,
            rejected: 0,
            ..Default::default()
        }
    );
    assert_eq!(b.get_item(&item_id).unwrap().text, "direct is stale");
}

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

    let (_leave, rotate) = a.remove_device(c.device_id(), 2).unwrap();
    broadcast_epoch_rotate(&a, &client, &rotate).await.unwrap();

    // The epoch-2 copy went to D's epoch-2 mailbox, which D can't derive yet.
    let stale_summary = pull_and_apply(&mut d, &client, now()).await.unwrap();
    assert_eq!(stale_summary, SyncSummary::default());
    assert!(d.current_epoch() != a.current_epoch());

    let recovery_summary = pull_and_apply_control(&mut d, &client, now()).await.unwrap();
    assert_eq!(
        recovery_summary,
        SyncSummary {
            applied: 1,
            rejected: 0,
            ..Default::default()
        }
    );
    assert_eq!(d.current_epoch(), a.current_epoch());
}

#[tokio::test]
async fn pair_response_delivered_via_relay_survives_an_unrelated_control_poll() {
    let (client, _dir) = spawn_test_relay().await;

    let mut existing = Engine::new_genesis(DeviceIdentity::generate());
    let mut new_device = Engine::new_genesis(DeviceIdentity::generate());

    let request = new_device.pair_request();
    let response = existing.accept_pair_request(&request).unwrap();
    deliver_pair_response(&client, &new_device.device_id(), &response)
        .await
        .unwrap();

    let control_summary = pull_and_apply_control(&mut new_device, &client, now()).await.unwrap();
    assert_eq!(control_summary, SyncSummary::default());

    let polled = poll_pair_response(&client, &new_device.device_id()).await.unwrap();
    assert_eq!(polled, Some(response));
}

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

    let (_leave1, rotate1) = a.remove_device(c.device_id(), 2).unwrap();
    broadcast_epoch_rotate(&a, &client, &rotate1).await.unwrap();
    let (_leave2, rotate2) = a.remove_device(e.device_id(), 3).unwrap();
    broadcast_epoch_rotate(&a, &client, &rotate2).await.unwrap();

    assert_eq!(d.current_epoch(), epoch_1.as_ref());

    let recovery_summary = pull_and_apply_control(&mut d, &client, now()).await.unwrap();
    assert_eq!(
        recovery_summary,
        SyncSummary {
            applied: 2,
            rejected: 0,
            ..Default::default()
        }
    );
    assert_eq!(d.current_epoch(), a.current_epoch());
    assert_eq!(d.current_epoch().unwrap().epoch, 3);
}

/// What a device on another protocol version would push.
fn from_another_version(payload: &[u8]) -> Vec<u8> {
    let mut bytes = version::frame(payload);
    bytes[..4].copy_from_slice(&(stash_schema::PROTOCOL_VERSION + 1).to_be_bytes());
    bytes
}

#[tokio::test]
async fn messages_from_another_protocol_version_are_counted_not_mistaken_for_garbage() {
    let (client, _dir) = spawn_test_relay().await;
    let mut engine = Engine::new_genesis(DeviceIdentity::generate());
    let token = engine.own_mailbox_token().unwrap();

    client
        .push(&token, from_another_version(b"whatever the new format is"))
        .await
        .unwrap();
    client.push(&token, b"not a wire envelope".to_vec()).await.unwrap();

    let summary = pull_and_apply(&mut engine, &client, now()).await.unwrap();
    assert_eq!(
        summary,
        SyncSummary {
            applied: 0,
            rejected: 1,
            incompatible: 1
        }
    );
}

#[tokio::test]
async fn a_pair_response_from_another_protocol_version_is_reported_as_such() {
    let (client, _dir) = spawn_test_relay().await;
    let new_device = Engine::new_genesis(DeviceIdentity::generate());
    let token = stash_crdt::pair_response_token(&new_device.device_id());
    client.push(&token, from_another_version(b"x")).await.unwrap();

    let result = poll_pair_response(&client, &new_device.device_id()).await;
    match result {
        Err(SyncError::Incompatible(VersionError::Mismatch { ours, theirs })) => {
            assert_eq!(ours, stash_schema::PROTOCOL_VERSION);
            assert_eq!(theirs, ours + 1);
        }
        other => panic!("expected an incompatible error, got {other:?}"),
    }
}
