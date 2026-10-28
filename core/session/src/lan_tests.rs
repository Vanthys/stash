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
    a.peer_found(b.device_id().await, b_addr, None);
    b.peer_found(a.device_id().await, a_addr, None);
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
    a.peer_found(b_id, sink_addr, None);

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
