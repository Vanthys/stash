use std::sync::Arc;

use super::*;
use stash_crypto::DeviceIdentity;
use stash_schema::{ItemOp, LogEntry};
use stash_transport::DirectListener;

const TIMEOUT: Duration = Duration::from_secs(2);
/// Long enough that the caps, not the clock, end a large delivery.
const SERVE_TIMEOUT: Duration = Duration::from_secs(60);

fn now() -> u64 {
    1_700_000_000_000
}

/// Two members on the same epoch, without pairing.
fn group(a: Engine, b: Engine) -> (Engine, Engine) {
    let (mut a, mut b) = (a, b);
    a.apply_membership_op(&b.own_join_op()).unwrap();
    b.apply_membership_op(&a.own_join_op()).unwrap();
    b.epoch = a.current_epoch().cloned();
    (a, b)
}

/// Serves every connection to the returned address with `engine`.
async fn serving(engine: Arc<AsyncMutex<Engine>>) -> SocketAddr {
    let listener = DirectListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut conn, _)) = listener.accept().await {
            let engine = Arc::clone(&engine);
            tokio::spawn(async move { serve(&mut conn, &engine, now(), SERVE_TIMEOUT).await });
        }
    });
    addr
}

fn item_frame(from: &mut Engine, to: DeviceId, text: &str) -> (Vec<u8>, stash_schema::ItemId) {
    let op = from.add_item(now(), text, Vec::new(), None).unwrap();
    let ItemOp::Add(item) = &op else { unreachable!() };
    let item_id = item.item_id;
    let (_token, envelope) = from.seal_for(to, &LogEntry::Item(op)).unwrap();
    (mailbox_frame(envelope), item_id)
}

#[tokio::test]
async fn a_delivery_is_applied_and_acked_by_the_recipient() {
    let (mut a, b) = group(
        Engine::new_genesis(DeviceIdentity::generate()),
        Engine::new_genesis(DeviceIdentity::generate()),
    );
    let b_id = b.device_id();
    let b_key = a.direct_ack_key(&b_id, false).unwrap();
    let b = Arc::new(AsyncMutex::new(b));
    let addr = serving(Arc::clone(&b)).await;

    let (frame, item_id) = item_frame(&mut a, b_id, "over the LAN");
    deliver(addr, &b_key, &[frame], TIMEOUT).await.unwrap();
    assert_eq!(b.lock().await.get_item(&item_id).unwrap().text, "over the LAN");
}

#[tokio::test]
async fn an_ack_from_another_device_is_not_a_delivery() {
    let (mut a, b) = group(
        Engine::new_genesis(DeviceIdentity::generate()),
        Engine::new_genesis(DeviceIdentity::generate()),
    );
    let b_id = b.device_id();
    let b_key = a.direct_ack_key(&b_id, false).unwrap();
    // Someone else answers at the address B advertised.
    let stranger = Arc::new(AsyncMutex::new(Engine::new_genesis(DeviceIdentity::generate())));
    let addr = serving(stranger).await;

    let (frame, _) = item_frame(&mut a, b_id, "misdirected");
    assert!(matches!(
        deliver(addr, &b_key, &[frame], TIMEOUT).await,
        Err(SyncError::NoAck)
    ));
}

/// Another member can open what it's sent, but its ack isn't keyed to the
/// member the delivery was meant for.
#[tokio::test]
async fn an_ack_from_another_member_is_not_a_delivery() {
    let (a, b) = group(
        Engine::new_genesis(DeviceIdentity::generate()),
        Engine::new_genesis(DeviceIdentity::generate()),
    );
    let (mut a, c) = group(a, Engine::new_genesis(DeviceIdentity::generate()));
    let b_key = a.direct_ack_key(&b.device_id(), false).unwrap();
    let c_id = c.device_id();
    let c = Arc::new(AsyncMutex::new(c));
    let addr = serving(Arc::clone(&c)).await;

    let (frame, item_id) = item_frame(&mut a, c_id, "for C");
    assert!(matches!(
        deliver(addr, &b_key, &[frame], TIMEOUT).await,
        Err(SyncError::NoAck)
    ));
    assert!(c.lock().await.get_item(&item_id).is_some(), "C did apply it");
}

/// The two ends derive the same key, and no other pair does.
#[test]
fn only_the_two_ends_share_an_ack_key() {
    let (a, b) = group(
        Engine::new_genesis(DeviceIdentity::generate()),
        Engine::new_genesis(DeviceIdentity::generate()),
    );
    let (a, c) = group(a, Engine::new_genesis(DeviceIdentity::generate()));
    let (a_id, b_id) = (a.device_id(), b.device_id());
    let sent = a.direct_ack_key(&b_id, false).unwrap();
    assert_eq!(b.direct_ack_key(&a_id, true), Some(sent));
    assert_ne!(a.direct_ack_key(&b_id, true), Some(sent), "the directions differ");
    assert_ne!(c.direct_ack_key(&a_id, true), Some(sent));
}

#[tokio::test]
async fn a_frame_that_does_not_apply_gets_no_ack() {
    let (mut a, b) = group(
        Engine::new_genesis(DeviceIdentity::generate()),
        Engine::new_genesis(DeviceIdentity::generate()),
    );
    let b_id = b.device_id();
    let b_key = a.direct_ack_key(&b_id, false).unwrap();
    // B doesn't know this sender, so it can't open what it sealed.
    let mut stranger = Engine::new_genesis(DeviceIdentity::generate());
    stranger.apply_membership_op(&b.own_join_op()).unwrap();
    let b = Arc::new(AsyncMutex::new(b));
    let addr = serving(Arc::clone(&b)).await;

    let (good, item_id) = item_frame(&mut a, b_id, "applies");
    let (bad, _) = item_frame(&mut stranger, b_id, "doesn't");
    assert!(matches!(
        deliver(addr, &b_key, &[good, bad], TIMEOUT).await,
        Err(SyncError::NoAck)
    ));
    assert!(
        b.lock().await.get_item(&item_id).is_some(),
        "what applied stays applied"
    );
}

#[tokio::test]
async fn a_peer_that_never_answers_is_not_a_delivery() {
    let (mut a, b) = group(
        Engine::new_genesis(DeviceIdentity::generate()),
        Engine::new_genesis(DeviceIdentity::generate()),
    );
    let b_id = b.device_id();
    let b_key = a.direct_ack_key(&b_id, false).unwrap();
    // Takes the frames and keeps the connection open without answering.
    let listener = DirectListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut conn, _) = listener.accept().await.unwrap();
        while let Ok(Some(_)) = conn.recv_frame().await {}
        tokio::time::sleep(Duration::from_secs(60)).await;
    });

    let (frame, _) = item_frame(&mut a, b_id, "into the void");
    let result = deliver(addr, &b_key, &[frame], Duration::from_millis(300)).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn a_blob_is_fetched_in_pieces_and_a_missing_one_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let b = Engine::new_genesis_with_storage(DeviceIdentity::generate(), dir.path(), [7u8; 32]).unwrap();
    // Over one chunk, to cover reassembly.
    let plaintext = vec![42u8; BLOB_CHUNK + 10];
    let attachment = b
        .store_attachment("big.bin", "application/octet-stream", &plaintext, None)
        .unwrap();
    let ciphertext = b.blob_store().unwrap().get(&attachment.blob_id).unwrap().unwrap();
    let addr = serving(Arc::new(AsyncMutex::new(b))).await;

    let mut fetched = Vec::new();
    let found = fetch_blob(addr, &attachment.blob_id, TIMEOUT, |chunk| {
        fetched.extend_from_slice(chunk);
        Ok(())
    })
    .await
    .unwrap();
    assert!(found);
    assert_eq!(fetched, ciphertext);
    let missing = fetch_blob(addr, &[0u8; 32], TIMEOUT, |_| Ok(())).await.unwrap();
    assert!(!missing);
}

#[tokio::test]
async fn a_peer_that_stays_open_does_not_hold_the_engine() {
    let b = Arc::new(AsyncMutex::new(Engine::new_genesis(DeviceIdentity::generate())));
    let addr = serving(Arc::clone(&b)).await;

    let _open = DirectConnection::connect(addr).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert!(
        tokio::time::timeout(Duration::from_secs(1), b.lock()).await.is_ok(),
        "an idle LAN peer must not block every other engine call"
    );
}

/// A and B as members, with B served on the LAN.
async fn served_pair() -> (Engine, DeviceId, [u8; 32], Arc<AsyncMutex<Engine>>, SocketAddr) {
    let (a, b) = group(
        Engine::new_genesis(DeviceIdentity::generate()),
        Engine::new_genesis(DeviceIdentity::generate()),
    );
    let b_id = b.device_id();
    let b_key = a.direct_ack_key(&b_id, false).unwrap();
    let b = Arc::new(AsyncMutex::new(b));
    let addr = serving(Arc::clone(&b)).await;
    (a, b_id, b_key, b, addr)
}

#[tokio::test]
async fn a_large_delivery_under_the_caps_is_acked() {
    let (mut a, b_id, b_key, b, addr) = served_pair().await;
    let text = "x".repeat(60_000);
    let frames: Vec<_> = (0..100).map(|_| item_frame(&mut a, b_id, &text).0).collect();
    deliver(addr, &b_key, &frames, SERVE_TIMEOUT).await.unwrap();
    assert_eq!(b.lock().await.active_items().count(), 100);
}

#[tokio::test]
async fn a_connection_past_the_byte_cap_gets_no_ack() {
    let (mut a, b_id, b_key, b, addr) = served_pair().await;
    let text = "x".repeat(60_000);
    let count = MAX_SERVED_BYTES / 60_000 + 1;
    let frames: Vec<_> = (0..count).map(|_| item_frame(&mut a, b_id, &text).0).collect();
    assert!(deliver(addr, &b_key, &frames, SERVE_TIMEOUT).await.is_err());
    let mut total = 0;
    let under_cap = frames
        .iter()
        .take_while(|f| {
            total += f.len();
            total <= MAX_SERVED_BYTES
        })
        .count();
    assert!(under_cap < count);
    assert_eq!(b.lock().await.active_items().count(), under_cap);
}

#[tokio::test]
async fn a_connection_past_the_frame_cap_gets_no_ack() {
    let (mut a, b_id, b_key, b, addr) = served_pair().await;
    let frames: Vec<_> = (0..=MAX_SERVED_FRAMES)
        .map(|_| item_frame(&mut a, b_id, "small").0)
        .collect();
    assert!(deliver(addr, &b_key, &frames, SERVE_TIMEOUT).await.is_err());
    assert_eq!(b.lock().await.active_items().count(), MAX_SERVED_FRAMES);
}

#[tokio::test]
async fn nothing_after_a_frame_that_does_not_open_is_applied() {
    let (mut a, b_id, b_key, b, addr) = served_pair().await;
    let (bad, _) = item_frame(&mut Engine::new_genesis(DeviceIdentity::generate()), b_id, "stranger");
    let (good, item_id) = item_frame(&mut a, b_id, "after");
    assert!(deliver(addr, &b_key, &[bad, good], TIMEOUT).await.is_err());
    assert!(b.lock().await.get_item(&item_id).is_none());
}

#[tokio::test]
async fn a_frame_over_the_size_cap_gets_no_ack() {
    let (_a, _b_id, b_key, _b, addr) = served_pair().await;
    let frame = vec![0u8; MAX_SERVED_FRAME + 1];
    assert!(deliver(addr, &b_key, &[frame], TIMEOUT).await.is_err());
}
