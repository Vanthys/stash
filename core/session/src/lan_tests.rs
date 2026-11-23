//! LAN sync between sessions on localhost. Peers are added by hand
//! (`start_lan_with(false)`), so these don't depend on multicast.

use std::net::SocketAddr;

use super::*;

async fn lan_on(session: &Arc<Session>) -> SocketAddr {
    session.start_lan_with(false).await.unwrap();
    SocketAddr::from(([127, 0, 0, 1], session.lan_port().await.unwrap()))
}

/// Pairs two sessions and has them find each other on the LAN.
async fn nearby(a: &Arc<Session>, b: &Arc<Session>) {
    pair(a, b).await;
    nearby_again(a, b).await;
}

/// `nearby` for two sessions that are paired already.
async fn nearby_again(a: &Arc<Session>, b: &Arc<Session>) {
    let (a_addr, b_addr) = (lan_on(a).await, lan_on(b).await);
    a.peer_found(b.device_id().await, vec![b_addr], None);
    b.peer_found(a.device_id().await, vec![a_addr], None);
}

/// Waits for `condition`, since a catch-up runs in the background.
async fn eventually<F: std::future::Future<Output = bool>>(condition: impl Fn() -> F) {
    // Generous: these run next to every other test.
    for _ in 0..200 {
        if condition().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("condition not met in time");
}

#[tokio::test]
async fn two_devices_with_no_relay_sync_items_both_ways() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    nearby(&a, &b).await;

    let from_a = add_text(&a, "from A").await;
    let from_b = add_text(&b, "from B").await;
    assert!(from_a.synced && from_b.synced, "both went out over the LAN");
    assert!(texts(&b.items().await).contains(&"from A"));
    assert!(texts(&a.items().await).contains(&"from B"));
    assert!(a.lan_status(&b.device_id().await).nearby);
}

#[tokio::test]
async fn an_attachment_is_fetched_from_a_device_on_the_lan() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    nearby(&a, &b).await;

    let added = add_file(&a, "note.txt", "text/plain", b"hello over the LAN").await;
    // Items with attachments go out after the add returns.
    eventually(|| {
        let b = Arc::clone(&b);
        async move { !b.items().await.is_empty() }
    })
    .await;
    let blob_id = added.item.attachments[0].blob_id;
    let fetched = b.attachment(id(&added), blob_id).await.unwrap();
    assert_eq!(fetched.as_deref(), Some(&b"hello over the LAN"[..]));
}

#[tokio::test]
async fn with_a_relay_a_nearby_device_is_reached_directly() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    nearby(&a, &b).await;
    // Pairing put the join on the relay; take it off first.
    b.sync_now().await.unwrap();

    add_text(&a, "direct").await;
    assert_eq!(texts(&b.items().await), ["direct"]);
    assert_eq!(b.sync_now().await.unwrap().applied, 0, "nothing went to the relay");
}

#[tokio::test]
async fn a_peer_that_does_not_sign_for_a_delivery_falls_back_to_the_relay() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    // Something at B's address that hangs up without answering.
    let sink = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sink_addr = sink.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((conn, _)) = sink.accept().await {
            drop(conn);
        }
    });
    lan_on(&a).await;
    let b_id = b.device_id().await;
    a.peer_found(b_id, vec![sink_addr], None);

    let added = add_text(&a, "via the relay").await;
    assert!(added.synced);
    assert!(!a.lan_status(&b_id).nearby, "a peer that didn't sign is passed over");
    b.sync_now().await.unwrap();
    assert!(texts(&b.items().await).contains(&"via the relay"));
}

#[tokio::test]
async fn a_device_that_comes_back_is_caught_up() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    pair(&a, &b).await;

    let missed = add_text(&a, "while B was away").await;
    assert!(!missed.synced, "nobody to send it to");

    nearby(&a, &b).await;
    eventually(|| {
        let b = Arc::clone(&b);
        async move { texts(&b.items().await).contains(&"while B was away") }
    })
    .await;

    // A removal made while B is away again reaches it on the next catch-up.
    b.stop_lan().await;
    a.stop_lan().await;
    a.remove_items(&[id(&missed)]).await;
    nearby_again(&a, &b).await;
    eventually(|| {
        let b = Arc::clone(&b);
        async move { b.items().await.is_empty() }
    })
    .await;
}

/// Waits until `a` knows how `b` syncs, which `b` announces in the background.
async fn knows_relay_use(a: &Arc<Session>, b: &Arc<Session>, relay: RelayUse) {
    let b_id = b.device_id().await;
    eventually(|| {
        let a = Arc::clone(a);
        async move {
            // Pulls the control channel, where the announcement went.
            if a.has_relay() {
                a.sync_now().await.unwrap();
            }
            a.engine.lock().await.member_transports(&b_id).map(|t| t.relay) == Some(relay)
        }
    })
    .await;
}

#[tokio::test]
async fn a_change_for_a_device_without_a_relay_waits_for_it_on_the_lan() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    // Their first catch-up tells A that B has no relay.
    nearby(&a, &b).await;
    knows_relay_use(&a, &b, RelayUse::None).await;
    b.stop_lan().await;
    a.stop_lan().await;
    let mut events = a.subscribe();

    let added = add_text(&a, "for B").await;
    assert!(!added.synced, "held for B, not left on a relay it never reads");

    nearby_again(&a, &b).await;
    synced_upsert(&mut events, id(&added)).await;
    assert_eq!(texts(&b.items().await), ["for B"]);
}

#[tokio::test]
async fn a_device_that_starts_polling_gets_what_was_held_through_the_relay() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    b.sync_now().await.unwrap();
    b.stop_sync().await;
    knows_relay_use(&a, &b, RelayUse::Configured).await;
    let added = add_text(&a, "held").await;
    assert!(!added.synced, "B doesn't poll");

    let mut events = a.subscribe();
    b.start_sync().await.unwrap();
    knows_relay_use(&a, &b, RelayUse::Polling).await;
    synced_upsert(&mut events, id(&added)).await;
    b.sync_now().await.unwrap();
    assert_eq!(texts(&b.items().await), ["held"]);
}

/// B doesn't poll and isn't on the LAN, say on a network that blocks it. It
/// gets the copy left on the relay by syncing by hand, and its digest tells A.
#[tokio::test]
async fn an_item_a_member_fetched_from_the_relay_counts_as_synced() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    b.sync_now().await.unwrap();
    b.stop_sync().await;
    knows_relay_use(&a, &b, RelayUse::Configured).await;
    let added = add_text(&a, "held").await;
    assert!(!added.synced, "B doesn't poll");
    let mut events = a.subscribe();

    // A digest from before B has it releases nothing.
    b.send_digests().await;
    a.sync_now().await.unwrap();
    assert!(!a.is_synced(&id(&added)));

    b.sync_now().await.unwrap();
    assert_eq!(texts(&b.items().await), ["held"]);
    a.sync_now().await.unwrap();
    synced_upsert(&mut events, id(&added)).await;
    assert!(a.is_synced(&id(&added)));
}

/// A digest that lands while the held sends are being retried still releases them.
#[tokio::test]
async fn a_confirmation_while_held_sends_are_retried_sticks() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    b.sync_now().await.unwrap();
    b.stop_sync().await;
    knows_relay_use(&a, &b, RelayUse::Configured).await;
    let added = add_text(&a, "held").await;

    // B seems to be on the LAN, at an address that never answers, so the
    // retry waits there.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok((conn, _)) = listener.accept().await {
            open.push(conn);
        }
    });
    let b_id = b.device_id().await;
    a.peers.lock().unwrap().insert(b_id, crate::lan::Peer::new(vec![addr]));
    let retrying = {
        let a = Arc::clone(&a);
        tokio::spawn(async move { a.flush_held(b_id).await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;

    a.confirm_held(b_id, |item_id| *item_id == id(&added));
    retrying.await.unwrap();
    assert!(a.is_synced(&id(&added)), "not put back by the retry");
}

#[tokio::test]
async fn what_is_held_for_a_member_with_a_relay_is_left_there_once() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    b.sync_now().await.unwrap();
    b.stop_sync().await;
    knows_relay_use(&a, &b, RelayUse::Configured).await;
    add_text(&a, "one").await;
    add_text(&a, "two").await;

    let b_id = b.device_id().await;
    a.flush_held(b_id).await;
    a.flush_held(b_id).await;
    {
        let held = a.held.lock().unwrap();
        let sends = &held[&b_id].sends;
        // The two items, and announcements.
        assert!(sends.len() >= 2, "each kept");
        assert!(sends.iter().all(|send| send.on_relay), "and not sent again");
    }
    b.sync_now().await.unwrap();
    let items = b.items().await;
    let mut got = texts(&items);
    got.sort();
    assert_eq!(got, ["one", "two"]);
}

#[tokio::test]
async fn what_is_held_for_a_removed_member_is_dropped() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    nearby(&a, &b).await;
    knows_relay_use(&a, &b, RelayUse::None).await;
    b.stop_lan().await;
    let added = add_text(&a, "for B").await;
    assert!(!added.synced);

    let b_id = b.device_id().await;
    a.remove_member(b_id).await.unwrap();
    assert!(a.is_synced(&id(&added)), "no member waits for it");
    assert!(!a.peers.lock().unwrap().contains_key(&b_id));
}

#[tokio::test]
async fn a_member_that_missed_a_rotation_is_found_and_brought_back_on_the_lan() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let (c, _c_dir) = open_session(Start::Unpaired, None, None).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    let b_id = b.device_id().await;
    let b_token = b.own_presence_token().await.unwrap();

    // B is away: the leave and rotation are held for it.
    a.remove_member(c.device_id().await).await.unwrap();
    assert_ne!(b.epoch().await, a.epoch().await);
    assert_eq!(
        a.member_for_token(&b_token).await,
        Some(b_id),
        "found by its old advert"
    );

    nearby_again(&a, &b).await;
    eventually(|| {
        let (a, b) = (Arc::clone(&a), Arc::clone(&b));
        async move { a.epoch().await == b.epoch().await }
    })
    .await;
    assert_eq!(b.members().await.len(), 2);
    add_text(&b, "after the rotation").await;
    assert_eq!(texts(&a.items().await), ["after the rotation"]);
}

#[tokio::test]
async fn sync_now_without_a_relay_catches_up_nearby_peers() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    pair(&a, &b).await;
    add_text(&a, "while B was away").await;
    lan_on(&a).await;
    let b_addr = lan_on(&b).await;
    // Known without the catch-up that finding it starts.
    let b_id = b.device_id().await;
    a.peers
        .lock()
        .unwrap()
        .insert(b_id, crate::lan::Peer::new(vec![b_addr]));

    assert_eq!(a.sync_now().await.unwrap(), SyncSummary::default());
    assert_eq!(texts(&b.items().await), ["while B was away"]);
}

#[tokio::test]
async fn every_advertised_address_is_tried() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    pair(&a, &b).await;
    // Something at B's first address that hangs up without answering.
    let sink = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sink_addr = sink.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((conn, _)) = sink.accept().await {
            drop(conn);
        }
    });
    lan_on(&a).await;
    let b_addr = lan_on(&b).await;
    a.peer_found(b.device_id().await, vec![sink_addr, b_addr], None);

    assert!(add_text(&a, "second address").await.synced);
    assert_eq!(texts(&b.items().await), ["second address"]);
}

#[test]
fn a_catch_up_is_split_by_size_and_never_empty() {
    let frames = vec![vec![0u8; 40], vec![0u8; 40], vec![0u8; 40], vec![0u8; 200]];
    let sizes: Vec<usize> = crate::lan::chunks(&frames, 100).iter().map(|c| c.len()).collect();
    assert_eq!(sizes, [2, 1, 1]);
    assert_eq!(crate::lan::chunks(&[], 100).len(), 1);
}
