use std::sync::Arc;
use std::time::Duration;

use stash_crypto::DeviceIdentity;
use stash_schema::{GroupId, ItemId};
use stash_search::{GroupBy, ItemKind, Query, SortOrder};
use tokio::sync::mpsc;

use super::*;

async fn spawn_relay(tokens: Option<HashSet<[u8; 32]>>) -> (String, tempfile::TempDir) {
    spawn_relay_with(tokens, stash_server::RelayConfig::default()).await
}

async fn spawn_relay_with(
    tokens: Option<HashSet<[u8; 32]>>,
    config: stash_server::RelayConfig,
) -> (String, tempfile::TempDir) {
    let (relay_url, _state, dir) = spawn_relay_state(tokens, config).await;
    (relay_url, dir)
}

/// Also returns the relay's state, to expire what it holds with `sweep_all`.
async fn spawn_relay_state(
    tokens: Option<HashSet<[u8; 32]>>,
    config: stash_server::RelayConfig,
) -> (String, stash_server::AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let state = stash_server::AppState::open_with(dir.path(), tokens, config).unwrap();
    let router = stash_server::build_router(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (format!("http://{addr}"), state, dir)
}

/// A relay address where every request fails at once: it hangs up on each connection.
async fn spawn_failing_relay() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            drop(conn);
        }
    });
    format!("http://{addr}")
}

async fn spawn_test_relay() -> (String, tempfile::TempDir) {
    spawn_relay(None).await
}

async fn spawn_test_relay_private(passphrase: &str) -> (String, tempfile::TempDir) {
    spawn_relay(Some(HashSet::from([stash_crypto::derive_relay_token(
        passphrase.as_bytes(),
    )])))
    .await
}

const TEST_STORAGE_KEY: [u8; 32] = [7u8; 32];

fn relay(url: &str, passphrase: Option<&str>) -> Relay {
    Relay {
        url: url.to_string(),
        passphrase: passphrase.map(str::to_string),
    }
}

async fn open_session(
    start: Start,
    relay_url: Option<&str>,
    relay_passphrase: Option<&str>,
) -> (Arc<Session>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let config = SessionConfig {
        identity: DeviceIdentity::generate(),
        data_dir: dir.path().to_path_buf(),
        storage_key: TEST_STORAGE_KEY,
        relay: relay_url.map(|url| relay(url, relay_passphrase)),
    };
    (Arc::new(Session::open(config, start).await.unwrap()), dir)
}

async fn new_session(relay_url: &str) -> (Arc<Session>, tempfile::TempDir) {
    open_session(Start::Genesis, Some(relay_url), None).await
}

async fn new_unpaired_session(relay_url: &str) -> (Arc<Session>, tempfile::TempDir) {
    open_session(Start::Unpaired, Some(relay_url), None).await
}

async fn pair(existing: &Session, new_device: &Session) {
    let request = new_device.pairing_request().await;
    let response = existing.accept_pairing(&request).await.unwrap().response_bytes;
    new_device.apply_pair_response(&response).await.unwrap();
}

async fn add_text(session: &Session, text: &str) -> ItemSnapshot {
    add_text_in(session, text, None).await
}

async fn add_text_in(session: &Session, text: &str, group_id: Option<GroupId>) -> ItemSnapshot {
    session.add_item(text.to_string(), &[], group_id, None).await.unwrap()
}

/// Stages one file and adds it as an item of its own, unsynced.
async fn add_file(session: &Session, name: &str, mime_type: &str, bytes: &[u8]) -> ItemSnapshot {
    let staged = session
        .stage_attachment(name.to_string(), mime_type.to_string(), bytes, None)
        .await
        .unwrap();
    session
        .add_item(String::new(), &[staged.blob_id], None, None)
        .await
        .unwrap()
}

fn id(snapshot: &ItemSnapshot) -> ItemId {
    snapshot.item.item_id
}

fn texts(items: &[ItemSnapshot]) -> Vec<&str> {
    items.iter().map(|s| s.item.text.as_str()).collect()
}

fn query(text: &str) -> Query {
    Query {
        text: text.to_string(),
        kinds: Vec::new(),
        created_after_ms: None,
        created_before_ms: None,
        group_id: None,
        only: None,
        sort: SortOrder::CreatedDesc,
        group_by: GroupBy::None,
        now_ms: now_ms(),
        utc_offset_ms: 0,
    }
}

/// The item's next upsert that reads as synced, skipping others.
async fn synced_upsert(events: &mut mpsc::UnboundedReceiver<SessionEvent>, item_id: ItemId) -> ItemSnapshot {
    next_event(events, |e| match e {
        SessionEvent::ItemUpsert(s) if s.item.item_id == item_id && s.synced => Some(s),
        _ => None,
    })
    .await
}

/// The next event matching `pick`, skipping others.
async fn next_event<T>(
    events: &mut mpsc::UnboundedReceiver<SessionEvent>,
    pick: impl Fn(SessionEvent) -> Option<T>,
) -> T {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(found) = pick(events.recv().await.unwrap()) {
                return found;
            }
        }
    })
    .await
    .expect("expected event did not arrive in time")
}

/// A single-device stash broadcasts nothing, so pair first to get a real relay request.
#[tokio::test]
async fn item_add_against_a_private_relay_syncs_with_the_right_passphrase() {
    const CORRECT: &str = "correct horse battery staple";
    let (relay_url, _relay_dir) = spawn_test_relay_private(CORRECT).await;
    let (a, _a_dir) = open_session(Start::Genesis, Some(&relay_url), Some(CORRECT)).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    let added = add_text(&a, "should sync").await;
    assert!(added.synced, "the matching passphrase must authenticate successfully");
}

#[tokio::test]
async fn create_new_then_add_item_lists_it() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (session, _dir) = new_session(&relay_url).await;

    let added = add_text(&session, "hello").await;
    assert_eq!(added.item.text, "hello");
    assert!(added.item.attachments.is_empty());
    assert_eq!(added.kind, ItemKind::Text);
    assert_eq!(session.items().await, vec![added]);
}

#[tokio::test]
async fn create_new_with_no_relay_still_works_as_a_local_item_store() {
    let (session, _dir) = open_session(Start::Genesis, None, None).await;

    let added = add_text(&session, "local only").await;
    assert!(
        added.synced,
        "single-device broadcast is a no-op (no fellow member), so this counts as synced"
    );
    assert_eq!(session.items().await, vec![added]);
}

#[tokio::test]
async fn item_add_with_no_relay_against_a_real_group_marks_the_item_unsynced_not_an_error() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;

    let accepted = a.accept_pairing(&b.pairing_request().await).await.unwrap();
    b.apply_pair_response(&accepted.response_bytes).await.unwrap();

    let added = add_text(&a, "no relay").await;
    assert!(
        !added.synced,
        "no relay configured means broadcasting to a real fellow member fails"
    );
}

/// Items added within the same millisecond must still order by full HLC.
#[tokio::test]
async fn items_are_always_newest_first() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (session, _dir) = new_session(&relay_url).await;

    let mut added = Vec::new();
    for i in 0..8 {
        added.push(add_text(&session, &format!("item {i}")).await);
    }
    added.reverse();
    assert_eq!(session.items().await, added);
}

#[tokio::test]
async fn pairing_then_sync_now_converges_two_sessions() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    let added = add_text(&a, "via relay").await;

    // The Join broadcast from `accept_pairing` also counts as applied.
    let summary = b.sync_now().await.unwrap();
    assert_eq!(
        summary,
        SyncSummary {
            applied: 2,
            rejected: 0,
            incompatible: 0
        }
    );
    assert_eq!(b.items().await, vec![added]);
}

#[tokio::test]
async fn a_response_code_moves_the_new_device_to_the_inviters_relay() {
    let (relay_url, _relay_dir) = spawn_test_relay_private("secret").await;
    let (a, _a_dir) = open_session(Start::Genesis, Some(&relay_url), Some("secret")).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;

    let accepted = a.accept_pairing(&b.pairing_request().await).await.unwrap();
    assert_eq!(accepted.device_id, Some(b.device_id().await));
    let passphrase = b"secret";
    assert!(
        !accepted
            .response_bytes
            .windows(passphrase.len())
            .any(|w| w == passphrase),
        "the passphrase is sealed"
    );
    b.join(&accepted.response_bytes).await.unwrap();

    let added = add_text(&a, "after the join").await;
    b.sync_now().await.unwrap();
    assert_eq!(b.items().await, vec![added]);
}

#[tokio::test]
async fn a_response_code_for_another_request_is_refused() {
    let (a, _a_dir) = open_session(Start::Genesis, None, None).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let (other, _other_dir) = open_session(Start::Unpaired, None, None).await;

    let accepted = a.accept_pairing(&other.pairing_request().await).await.unwrap();
    assert!(matches!(
        b.apply_pair_response(&accepted.response_bytes).await,
        Err(SessionError::WrongPairingCode)
    ));
}

#[tokio::test]
async fn an_expired_request_code_is_refused() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    let current = b.pairing_request().await;
    let old = |minutes: i64| {
        let mut request = match stash_schema::version::decode::<stash_schema::PairRequest>(&current) {
            stash_schema::version::Received::Message(request) => request,
            _ => unreachable!(),
        };
        request.created_at = now_ms().saturating_add_signed(minutes * 60_000);
        stash_schema::version::encode(&request)
    };

    for request in [old(-16), old(16)] {
        assert!(matches!(
            a.accept_pairing(&request).await,
            Err(SessionError::PairingCodeExpired)
        ));
        assert!(matches!(
            a.code_pair(&request, "Phone".to_string()),
            Err(SessionError::PairingCodeExpired)
        ));
    }
    assert!(a.accept_pairing(&old(-14)).await.is_ok());
}

#[tokio::test]
async fn a_join_announcement_the_relay_missed_goes_out_with_the_next_sync() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&spawn_failing_relay().await).await;
    let response = a.accept_pairing(&b.pairing_request().await).await.unwrap();
    b.join(&response.response_bytes).await.unwrap();

    b.set_relay(Some(relay(&relay_url, None))).await.unwrap();
    b.sync_now().await.unwrap();
    a.sync_now().await.unwrap();
    assert!(a.heard_from(&b.device_id().await).await);
}

#[tokio::test]
async fn attachment_add_then_get_roundtrips() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (session, _dir) = new_session(&relay_url).await;

    let added = add_file(&session, "fake.png", "image/png", b"fake png").await;
    assert_eq!(added.item.attachments.len(), 1);
    assert_eq!(added.kind, ItemKind::Image);
    assert!(added.item.text.is_empty());

    let plaintext = session
        .attachment(id(&added), added.item.attachments[0].blob_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(plaintext, b"fake png");
}

#[tokio::test]
async fn a_synced_peer_can_fetch_an_attachment_it_never_uploaded() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    let added = add_file(&a, "photo.png", "image/png", b"real bytes").await;
    assert!(!added.synced, "adding only stores locally");

    b.sync_now().await.unwrap();
    assert!(
        b.items().await.is_empty(),
        "peers shouldn't see the item before its blob is uploaded"
    );

    let synced = a.sync_item(id(&added)).await.unwrap();
    assert!(
        synced.synced,
        "upload succeeded against a real relay, should read as synced"
    );

    b.sync_now().await.unwrap();
    let received = b.items().await;
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].item.attachments.len(), 1);

    let plaintext = b
        .attachment(id(&added), added.item.attachments[0].blob_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(plaintext, b"real bytes");
}

/// Two paired sessions on one relay, and a client to look at the relay with.
async fn pair_on(
    relay_url: &str,
) -> (
    Arc<Session>,
    Arc<Session>,
    MailboxClient,
    (tempfile::TempDir, tempfile::TempDir),
) {
    let (a, a_dir) = new_session(relay_url).await;
    let (b, b_dir) = new_unpaired_session(relay_url).await;
    pair(&a, &b).await;
    (a, b, MailboxClient::new(relay_url), (a_dir, b_dir))
}

/// A relay that loses every message it holds when `lose_everything` is called.
async fn spawn_forgetful_relay() -> (String, stash_server::AppState, tempfile::TempDir) {
    let config = stash_server::RelayConfig {
        mailbox_retention: Duration::from_millis(1),
        ..Default::default()
    };
    spawn_relay_state(None, config).await
}

async fn lose_everything(relay: &stash_server::AppState) {
    tokio::time::sleep(Duration::from_millis(20)).await;
    relay.sweep_all().unwrap();
}

/// Syncs both by hand, as their polling would, until `done` or too many rounds.
async fn sync_until(a: &Session, b: &Session, done: impl AsyncFn() -> bool) -> usize {
    for round in 0..60 {
        if done().await {
            return round;
        }
        a.sync_now().await.unwrap();
        b.sync_now().await.unwrap();
    }
    panic!("the devices didn't converge");
}

fn sorted_texts(items: &[ItemSnapshot]) -> Vec<String> {
    let mut texts: Vec<String> = items.iter().map(|s| s.item.text.clone()).collect();
    texts.sort();
    texts
}

#[tokio::test]
async fn relay_only_devices_converge_after_one_missed_more_than_a_mailbox_holds() {
    let config = stash_server::RelayConfig {
        max_mailbox_messages: 8,
        ..Default::default()
    };
    let (relay_url, _relay_dir) = spawn_relay_with(None, config).await;
    let (a, b, _relay, _dirs) = pair_on(&relay_url).await;

    let gone = add_text(&a, "gone").await;
    let edited = add_text(&a, "before the edit").await;
    let from_b = add_text(&b, "from b").await;
    a.sync_now().await.unwrap();
    b.sync_now().await.unwrap();
    assert_eq!(b.items().await.len(), 3);

    // While B is away, A removes, edits and adds more than B's mailbox
    // holds, so the relay drops the oldest: the removal and the edit.
    a.remove_items(&[id(&gone)]).await;
    a.edit_item_and_sync(id(&edited), "after the edit".to_string())
        .await
        .unwrap();
    for i in 0..30 {
        add_text(&a, &format!("note {i:02}")).await;
    }
    b.sync_now().await.unwrap();
    let before = b.items().await;
    assert!(before.len() < 32, "the mailbox can't have held all of it");
    assert!(sorted_texts(&before).contains(&"gone".to_string()));

    a.send_digests().await;
    let rounds = sync_until(&a, &b, async || {
        sorted_texts(&a.items().await) == sorted_texts(&b.items().await)
    })
    .await;
    assert!(rounds > 2, "asked for a few at a time, not all at once");

    let texts = sorted_texts(&b.items().await);
    assert_eq!(texts.len(), 32);
    assert!(!texts.contains(&"gone".to_string()));
    assert!(texts.contains(&"after the edit".to_string()));
    assert!(texts.contains(&"from b".to_string()));
    assert!(b.items().await.iter().any(|s| s.item.item_id == id(&from_b)));
}

#[tokio::test]
async fn a_device_offline_past_the_relays_retention_converges_with_the_next_digest() {
    let (relay_url, relay, _relay_dir) = spawn_forgetful_relay().await;
    let (a, b, _client, _dirs) = pair_on(&relay_url).await;
    let named = GroupId::from([4u8; 16]);

    for text in ["one", "two", "three"] {
        add_text_in(&a, text, Some(named)).await;
    }
    a.rename_group(named, "trip").await;
    add_text(&b, "from b").await;
    // Both were away for longer than the relay keeps messages.
    lose_everything(&relay).await;
    a.sync_now().await.unwrap();
    b.sync_now().await.unwrap();
    assert_eq!(a.items().await.len(), 3);
    assert_eq!(b.items().await.len(), 1);

    // Nothing is resent by hand: only A's digest goes out.
    a.send_digests().await;
    sync_until(&a, &b, async || {
        a.items().await.len() == 4 && b.items().await.len() == 4
    })
    .await;
    assert_eq!(sorted_texts(&a.items().await), sorted_texts(&b.items().await));
    let on_b = b.items().await;
    let one = on_b.iter().find(|s| s.item.text == "one").unwrap();
    assert_eq!(one.group_name.as_deref(), Some("trip"));
}

#[tokio::test]
async fn devices_that_hold_the_same_send_nothing_but_digests() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, b, _relay, _dirs) = pair_on(&relay_url).await;
    add_text(&a, "shared").await;
    sync_until(&a, &b, async || b.items().await.len() == 1).await;
    // Settle: the first digests and what pairing left behind.
    for _ in 0..3 {
        a.sync_now().await.unwrap();
        b.sync_now().await.unwrap();
    }

    a.send_digests().await;
    b.send_digests().await;
    let digests_only = SyncSummary {
        applied: 1,
        ..Default::default()
    };
    assert_eq!(a.sync_now().await.unwrap(), digests_only);
    assert_eq!(b.sync_now().await.unwrap(), digests_only);
    // Neither had anything to answer.
    assert_eq!(a.sync_now().await.unwrap(), SyncSummary::default());
    assert_eq!(b.sync_now().await.unwrap(), SyncSummary::default());
}

#[tokio::test]
async fn a_device_that_missed_a_rotation_gets_the_epoch_over_the_relay() {
    let (relay_url, relay, _relay_dir) = spawn_forgetful_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    for session in [&a, &b, &c, &a, &c] {
        session.sync_now().await.unwrap();
    }
    let b_id = b.device_id().await;
    assert!(c.members().await.contains(&b_id));
    let old_epoch = c.epoch().await;

    // C is away for the rotation, and for longer than the relay keeps it.
    a.remove_member(b_id).await.unwrap();
    assert_ne!(a.epoch().await, old_epoch);
    lose_everything(&relay).await;
    c.sync_now().await.unwrap();
    assert_eq!(c.epoch().await, old_epoch);
    add_text(&a, "after the rotation").await;
    c.sync_now().await.unwrap();
    assert!(c.items().await.is_empty(), "C can't open the new epoch yet");

    // C's digest shows A it's behind.
    c.send_digests().await;
    sync_until(&a, &c, async || c.epoch().await == a.epoch().await).await;
    assert!(!c.members().await.contains(&b_id));
    sync_until(&a, &c, async || c.items().await.len() == 1).await;

    // The removed device learns nothing from sending its own.
    b.send_digests().await;
    a.sync_now().await.unwrap();
    b.sync_now().await.unwrap();
    assert_eq!(b.epoch().await, old_epoch);
}

#[tokio::test]
async fn an_attachment_over_the_upload_limit_is_uploaded_only_when_a_device_asks() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, b, relay, _dirs) = pair_on(&relay_url).await;
    a.set_upload_limit(Some(1000));

    let bytes = vec![7u8; 5000];
    let added = add_file(&a, "big.bin", "application/octet-stream", &bytes).await;
    let (item_id, blob_id) = (id(&added), added.item.attachments[0].blob_id);
    assert!(
        a.sync_item(item_id).await.unwrap().synced,
        "the item goes out without its blob"
    );
    assert!(!relay.has_blob(&blob_id).await.unwrap());
    assert_eq!(
        a.attachment_locations(item_id).await,
        vec![(blob_id, BlobLocation::ThisDevice)]
    );

    b.sync_now().await.unwrap();
    assert_eq!(b.items().await.len(), 1);
    assert_eq!(
        b.attachment_locations(item_id).await,
        vec![(blob_id, BlobLocation::OtherDevice)]
    );
    // Looking without asking, as a thumbnail does, doesn't get it uploaded.
    assert!(matches!(
        b.attachment_if_available(item_id, blob_id).await,
        Err(SessionError::BlobElsewhere)
    ));
    a.sync_now().await.unwrap();
    assert!(!relay.has_blob(&blob_id).await.unwrap());
    assert!(matches!(
        b.attachment(item_id, blob_id).await,
        Err(SessionError::BlobRequested)
    ));
    assert!(
        !relay.has_blob(&blob_id).await.unwrap(),
        "nobody has seen the request yet"
    );

    // A gets the request and uploads.
    a.sync_now().await.unwrap();
    assert_eq!(
        b.attachment_locations(item_id).await,
        vec![(blob_id, BlobLocation::Relay)]
    );

    // B's next sync brings it in and tells the app.
    let mut events = b.subscribe();
    b.sync_now().await.unwrap();
    next_event(&mut events, |e| match e {
        SessionEvent::ItemUpsert(s) if s.item.item_id == item_id => Some(()),
        _ => None,
    })
    .await;
    assert_eq!(
        b.attachment_locations(item_id).await,
        vec![(blob_id, BlobLocation::ThisDevice)]
    );
    assert_eq!(b.attachment(item_id, blob_id).await.unwrap().unwrap(), bytes);
}

/// A file staged from disk and opened into a file on another device, both a
/// chunk at a time.
#[tokio::test]
async fn a_file_staged_from_disk_opens_into_a_file_elsewhere() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, b, _relay, _dirs) = pair_on(&relay_url).await;
    let files = tempfile::tempdir().unwrap();
    let source = files.path().join("video.mp4");
    let bytes: Vec<u8> = (0..300_000u32).map(|i| i as u8).collect();
    std::fs::write(&source, &bytes).unwrap();

    let staged = a
        .stage_attachment_file("video.mp4".into(), "video/mp4".into(), source, None)
        .await
        .unwrap();
    assert_eq!(staged.size_bytes, bytes.len() as u64);
    let added = a.add_item(String::new(), &[staged.blob_id], None, None).await.unwrap();
    assert!(a.sync_item(id(&added)).await.unwrap().synced);
    b.sync_now().await.unwrap();

    let opened = files.path().join("opened.mp4");
    assert!(
        b.attachment_to_file(id(&added), staged.blob_id, opened.clone(), true)
            .await
            .unwrap()
    );
    assert_eq!(std::fs::read(&opened).unwrap(), bytes);
    let names: Vec<_> = std::fs::read_dir(files.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(!names.iter().any(|n| n.to_string_lossy().ends_with(".part")));

    assert!(
        !b.attachment_to_file([9u8; 16], staged.blob_id, files.path().join("gone"), true)
            .await
            .unwrap(),
        "an item that's gone"
    );
}

#[tokio::test]
async fn an_attachment_within_the_upload_limit_is_uploaded_right_away() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _b, relay, _dirs) = pair_on(&relay_url).await;
    a.set_upload_limit(Some(stash_crypto::chunked::sealed_len(5000)));

    let added = add_file(&a, "fits.bin", "application/octet-stream", &vec![7u8; 5000]).await;
    a.sync_item(id(&added)).await.unwrap();
    assert!(relay.has_blob(&added.item.attachments[0].blob_id).await.unwrap());
}

#[tokio::test]
async fn the_relays_own_limit_caps_the_upload_limit() {
    let config = stash_server::RelayConfig {
        max_blob_bytes: 1000,
        ..Default::default()
    };
    let (relay_url, _relay_dir) = spawn_relay_with(None, config).await;
    let (a, b, relay, _dirs) = pair_on(&relay_url).await;
    a.set_upload_limit(None);

    let mut events = a.subscribe();
    let added = add_file(&a, "big.bin", "application/octet-stream", &vec![7u8; 5000]).await;
    let (item_id, blob_id) = (id(&added), added.item.attachments[0].blob_id);
    assert!(a.sync_item(item_id).await.unwrap().synced);
    assert!(!relay.has_blob(&blob_id).await.unwrap());
    // Not tried, so nothing to report.
    while let Ok(event) = events.try_recv() {
        eprintln!("EV {event:?}");
        assert!(!matches!(event, SessionEvent::SyncError(_)), "{event:?}");
    }

    // Asking doesn't get it there either: it stays on the other device.
    b.sync_now().await.unwrap();
    assert!(matches!(
        b.attachment(item_id, blob_id).await,
        Err(SessionError::BlobRequested)
    ));
    a.sync_now().await.unwrap();
    assert_eq!(
        b.attachment_locations(item_id).await,
        vec![(blob_id, BlobLocation::OtherDevice)]
    );
}

#[tokio::test]
async fn a_blob_the_relay_dropped_is_uploaded_again_when_a_device_asks() {
    let (relay_url, relay_dir) = spawn_test_relay().await;
    let (a, b, relay, _dirs) = pair_on(&relay_url).await;

    let added = add_file(&a, "photo.png", "image/png", b"real bytes").await;
    let (item_id, blob_id) = (id(&added), added.item.attachments[0].blob_id);
    a.sync_item(item_id).await.unwrap();
    assert!(relay.has_blob(&blob_id).await.unwrap());

    // The relay loses it, as after its retention.
    let hex = stash_schema::hex::encode(&blob_id);
    std::fs::remove_file(relay_dir.path().join(&hex[..2]).join(&hex[2..])).unwrap();

    b.sync_now().await.unwrap();
    assert!(matches!(
        b.attachment(item_id, blob_id).await,
        Err(SessionError::BlobRequested)
    ));
    a.sync_now().await.unwrap();
    assert!(relay.has_blob(&blob_id).await.unwrap());
    b.sync_now().await.unwrap();
    assert_eq!(b.attachment(item_id, blob_id).await.unwrap().unwrap(), b"real bytes");
}

/// The relay serves another blob's bytes for one this device asks for, a
/// blob this device already has.
#[tokio::test]
async fn a_wrong_download_leaves_the_blobs_already_here() {
    let (relay_url, relay_dir) = spawn_test_relay().await;
    let (a, b, _relay, _dirs) = pair_on(&relay_url).await;
    let kept = add_file(&a, "kept.bin", "application/octet-stream", b"kept").await;
    let asked = add_file(&a, "asked.bin", "application/octet-stream", b"asked").await;
    for added in [&kept, &asked] {
        a.sync_item(id(added)).await.unwrap();
    }
    b.sync_now().await.unwrap();
    let kept_blob = kept.item.attachments[0].blob_id;
    let asked_blob = asked.item.attachments[0].blob_id;
    assert_eq!(b.attachment(id(&kept), kept_blob).await.unwrap().unwrap(), b"kept");

    let path = |blob_id: &BlobId| {
        let hex = stash_schema::hex::encode(blob_id);
        relay_dir.path().join(&hex[..2]).join(&hex[2..])
    };
    std::fs::copy(path(&kept_blob), path(&asked_blob)).unwrap();

    assert!(matches!(
        b.attachment(id(&asked), asked_blob).await,
        Err(SessionError::Attachment(AttachmentError::Corrupt))
    ));
    assert_eq!(
        b.attachment_locations(id(&kept)).await,
        vec![(kept_blob, BlobLocation::ThisDevice)],
        "still here, not fetched again"
    );
}

/// Two opens of one attachment into one file at once, as when two screens
/// want it.
#[tokio::test]
async fn opening_an_attachment_twice_at_once_writes_it_whole() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _b, _relay, _dirs) = pair_on(&relay_url).await;
    let bytes: Vec<u8> = (0..1_000_000u32).map(|i| (i % 251) as u8).collect();
    let added = add_file(&a, "big.bin", "application/octet-stream", &bytes).await;
    let blob_id = added.item.attachments[0].blob_id;
    let files = tempfile::tempdir().unwrap();
    let out = files.path().join("big.bin");

    let (first, second) = tokio::join!(
        a.attachment_to_file(id(&added), blob_id, out.clone(), true),
        a.attachment_to_file(id(&added), blob_id, out.clone(), true),
    );
    assert!(first.unwrap() && second.unwrap());
    assert_eq!(std::fs::read(&out).unwrap(), bytes);
    assert_eq!(std::fs::read_dir(files.path()).unwrap().count(), 1, "no part file left");
}

#[tokio::test]
async fn a_slow_attachment_download_does_not_hold_up_other_calls() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    let added = add_file(&a, "photo.png", "image/png", b"real bytes").await;
    a.sync_item(id(&added)).await.unwrap();
    b.sync_now().await.unwrap();

    // A relay that accepts connections and never answers.
    let stalled = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stalled_url = format!("http://{}", stalled.local_addr().unwrap());
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((conn, _)) = stalled.accept().await {
            held.push(conn);
        }
    });
    b.set_relay(Some(relay(&stalled_url, None))).await.unwrap();

    let download = {
        let b = Arc::clone(&b);
        let blob_id = added.item.attachments[0].blob_id;
        tokio::spawn(async move { b.attachment(id(&added), blob_id).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!download.is_finished(), "the stalled relay should hold the download");

    let items = tokio::time::timeout(Duration::from_secs(1), b.items()).await;
    assert_eq!(items.expect("items() waited on the download").len(), 1);
    download.abort();
}

#[tokio::test]
async fn uploading_a_large_attachment_emits_progress_reaching_full_size() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (session, _dir) = new_session(&relay_url).await;

    let mut events = session.subscribe();
    // Larger than one progress chunk.
    let payload = vec![9u8; 200 * 1024];
    let added = add_file(&session, "big.bin", "application/octet-stream", &payload).await;
    // Shows up before the upload starts.
    match events.recv().await.unwrap() {
        SessionEvent::ItemUpsert(upsert) => assert!(upsert.item.item_id == id(&added) && !upsert.synced),
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(session.sync_item(id(&added)).await.unwrap().synced);

    let mut progress = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            SessionEvent::TransferProgress {
                direction,
                sent_bytes,
                total_bytes,
                ..
            } => {
                assert_eq!(direction, TransferDirection::Upload);
                progress.push((sent_bytes, total_bytes));
            }
            SessionEvent::ItemUpsert(_) => break, // the upload always finishes before this fires
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert!(progress.len() > 1, "expected more than one progress event");
    // Ciphertext is larger than the plaintext by the header and a tag per chunk.
    let ciphertext_len = progress[0].1;
    assert_eq!(ciphertext_len, stash_crypto::chunked::sealed_len(payload.len() as u64));
    assert!(progress.iter().all(|&(_, t)| t == ciphertext_len));
    assert_eq!(progress.last().unwrap().0, ciphertext_len);
}

/// Starts on a relay that fails every request, so the first upload fails.
#[tokio::test]
async fn resync_all_recovers_an_item_whose_blob_upload_initially_failed() {
    let (session, _dir) = new_session(&spawn_failing_relay().await).await;
    let added = add_file(&session, "photo.png", "image/png", b"bytes").await;
    let attempt = session.sync_item(id(&added)).await.unwrap();
    assert!(!attempt.synced, "the relay failed it, the upload should have failed");

    let (relay_url, _relay_dir) = spawn_test_relay().await;
    session.set_relay(Some(relay(&relay_url, None))).await.unwrap();

    session.resync_all().await.unwrap();
    let items = session.items().await;
    assert_eq!(items.len(), 1);
    assert_eq!(id(&items[0]), id(&added));
    assert!(
        items[0].synced,
        "resync_all should retry the failed blob upload and succeed now the relay is up"
    );
}

#[tokio::test]
async fn item_edit_then_remove_updates_the_list() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (session, _dir) = new_session(&relay_url).await;

    let added = add_text(&session, "v1").await;
    let edited = session.edit_item(id(&added), "v2".to_string()).await.unwrap().unwrap();
    assert_eq!(edited.item.text, "v2");
    assert_eq!(session.items().await, vec![edited]);

    session.remove_items(&[id(&added)]).await;
    assert!(session.items().await.is_empty());
}

#[tokio::test]
async fn remove_member_broadcasts_leave_and_rotation_to_the_third_member() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    let (d, _d_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &c).await;
    pair(&a, &d).await;

    let c_id = c.device_id().await;
    a.remove_member(c_id).await.unwrap();
    assert!(!a.members().await.contains(&c_id));

    // The leave is sealed under the new epoch, which D only gets from the
    // rotation on the control channel, in the same pull.
    d.sync_now().await.unwrap();
    assert!(!d.members().await.contains(&c_id));
}

#[tokio::test]
async fn a_device_that_leaves_is_dropped_and_a_remaining_member_rotates() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    b.sync_now().await.unwrap();
    let epoch = |s: &Arc<Session>| {
        let s = Arc::clone(s);
        async move { s.engine.lock().await.current_epoch().map(|e| e.epoch) }
    };
    let before = epoch(&a).await;

    let c_id = c.device_id().await;
    c.leave().await.unwrap();
    // The first sync drops C and has the lowest-id member rotate. The second
    // brings the rotation to the other one.
    for _ in 0..2 {
        a.sync_now().await.unwrap();
        b.sync_now().await.unwrap();
    }
    for session in [&a, &b] {
        assert!(!session.members().await.contains(&c_id));
    }
    assert!(epoch(&a).await > before);
    assert_eq!(epoch(&a).await, epoch(&b).await);
    assert_eq!(epoch(&c).await, before, "C isn't given the new epoch");

    add_text(&a, "after C left").await;
    b.sync_now().await.unwrap();
    c.sync_now().await.unwrap();
    assert_eq!(texts(&b.items().await), ["after C left"]);
    assert!(c.items().await.is_empty());
}

#[tokio::test]
async fn leaving_without_a_reachable_relay_errors_and_stays_a_member() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &c).await;

    c.set_relay(Some(relay(&spawn_failing_relay().await, None)))
        .await
        .unwrap();
    assert!(c.leave().await.is_err());
    assert!(c.members().await.contains(&c.device_id().await));
    assert!(!c.is_removed().await);
}

#[tokio::test]
async fn the_only_device_leaves_without_a_relay() {
    let (session, _dir) = open_session(Start::Genesis, None, None).await;
    session.leave().await.unwrap();
}

#[tokio::test]
async fn resync_all_lets_a_late_joining_member_see_a_pre_existing_item() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let added = add_text(&a, "added before c existed").await;

    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &c).await;

    // Only the Join broadcast is waiting.
    assert_eq!(c.sync_now().await.unwrap().applied, 1);
    assert!(c.items().await.is_empty());

    assert_eq!(a.resync_all().await.unwrap(), 1);
    assert_eq!(
        c.sync_now().await.unwrap(),
        SyncSummary {
            applied: 1,
            rejected: 0,
            incompatible: 0
        }
    );
    assert_eq!(c.items().await, vec![added]);
}

#[tokio::test]
async fn an_added_item_is_announced_as_an_upsert() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (session, _dir) = new_session(&relay_url).await;

    let mut events = session.subscribe();
    let added = add_text(&session, "observed").await;
    let event = next_event(&mut events, Some).await;
    assert!(matches!(event, SessionEvent::ItemUpsert(s) if s == added));
}

#[tokio::test]
async fn background_sync_with_a_wrong_passphrase_says_the_relay_rejected_it() {
    let (relay_url, _relay_dir) = spawn_test_relay_private("right").await;
    let (session, _dir) = open_session(Start::Genesis, Some(&relay_url), Some("wrong")).await;

    let mut events = session.subscribe();
    session.start_sync().await.unwrap();
    next_event(&mut events, |e| match e {
        SessionEvent::RelayPassphraseRejected => Some(()),
        SessionEvent::SyncError(message) => panic!("a generic sync error instead: {message}"),
        _ => None,
    })
    .await;
    session.stop_sync().await;
}

#[tokio::test]
async fn start_then_stop_sync_does_not_error() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (session, _dir) = new_session(&relay_url).await;

    session.start_sync().await.unwrap();
    session.stop_sync().await;
}

#[tokio::test]
async fn query_items_searches_filters_and_groups() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (session, _dir) = new_session(&relay_url).await;

    let note = add_text(&session, "Rust sync design notes").await;
    let link = add_text(&session, "https://docs.rs/rusqlite").await;
    assert_eq!(note.kind, ItemKind::Text);
    assert_eq!(link.kind, ItemKind::Link);

    let groups = session.query_items(query("rus"), false).await;
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].0.id(), "all");
    assert_eq!(groups[0].1, vec![link.clone(), note.clone()]);

    let only_notes = Query {
        kinds: vec![ItemKind::Text],
        ..query("rus")
    };
    assert_eq!(session.query_items(only_notes, false).await[0].1, vec![note]);

    let by_kind = Query {
        group_by: GroupBy::Kind,
        ..query("")
    };
    let labels: Vec<_> = session
        .query_items(by_kind, false)
        .await
        .iter()
        .map(|(key, _)| key.label())
        .collect();
    assert_eq!(labels, ["Notes", "Links"]);

    assert!(session.query_items(query("nomatch"), false).await.is_empty());
}

#[tokio::test]
async fn unsynced_only_lists_the_items_that_failed_to_broadcast() {
    let (session, _dir) = open_session(Start::Genesis, None, None).await;
    let staged = add_file(&session, "photo.png", "image/png", b"bytes").await;
    add_text(&session, "synced").await;

    let groups = session.query_items(query(""), true).await;
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].1, vec![staged]);
}

#[tokio::test]
async fn the_group_filter_combines_with_unsynced_only() {
    let (session, _dir) = open_session(Start::Genesis, None, None).await;
    let unsynced = add_file(&session, "photo.png", "image/png", b"bytes").await;
    let synced = add_text(&session, "in the group").await;
    add_file(&session, "other.png", "image/png", b"others").await;
    let group = [7; 16];
    session
        .set_items_group(&[id(&unsynced), id(&synced)], Some(group))
        .await;

    let in_group = Query {
        group_id: Some(group),
        ..query("")
    };
    let ids = |groups: Vec<(GroupKey, Vec<ItemSnapshot>)>| -> Vec<ItemId> {
        groups.iter().flat_map(|(_, items)| items.iter().map(id)).collect()
    };
    assert_eq!(
        ids(session.query_items(in_group.clone(), false).await),
        [id(&synced), id(&unsynced)]
    );
    assert_eq!(ids(session.query_items(in_group, true).await), [id(&unsynced)]);
}

#[tokio::test]
async fn a_slow_broadcast_does_not_bring_back_an_undone_move() {
    let dir = tempfile::tempdir().unwrap();
    let state = stash_server::AppState::open_with(dir.path(), None, Default::default()).unwrap();
    let hold_next = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hold = hold_next.clone();
    let router = stash_server::build_router(state).layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let held = hold.swap(false, std::sync::atomic::Ordering::SeqCst);
            async move {
                if held {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                next.run(request).await
            }
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let (a, _b, _client, _dirs) = pair_on(&url).await;
    let item = id(&add_text(&a, "moved").await);

    let mut events = a.subscribe();
    hold_next.store(true, std::sync::atomic::Ordering::SeqCst);
    let ids = [item];
    tokio::join!(a.set_items_group(&ids, Some([7; 16])), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        a.set_items_group(&ids, None).await;
    });
    let mut upserts = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let SessionEvent::ItemUpsert(snapshot) = event {
            upserts.push((snapshot.item.group_id, snapshot.synced));
        }
    }
    assert_eq!(upserts, [(None, true)]);
}

/// The #43 acceptance test: two files plus a note as one item, synced,
/// opened on the other device, and found by the note or either file name.
#[tokio::test]
async fn two_files_and_a_note_sync_as_one_item_and_are_searchable() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    let first = a
        .stage_attachment("notes-part1.pdf".into(), "application/pdf".into(), b"first", None)
        .await
        .unwrap();
    let second = a
        .stage_attachment("scan.png".into(), "image/png".into(), b"second", Some(vec![1, 2, 3]))
        .await
        .unwrap();
    let added = a
        .add_item(
            "homework for monday".into(),
            &[first.blob_id, second.blob_id],
            None,
            None,
        )
        .await
        .unwrap();
    assert!(!added.synced, "items with attachments sync separately");
    assert_eq!(added.kind, ItemKind::File);
    assert!(a.sync_item(id(&added)).await.unwrap().synced);

    b.sync_now().await.unwrap();
    let items = b.items().await;
    assert_eq!(items.len(), 1);
    let received = &items[0].item;
    assert_eq!(received.text, "homework for monday");
    assert_eq!(received.attachments, vec![first.clone(), second.clone()]);
    assert_eq!(received.attachments[1].preview, Some(vec![1, 2, 3]));
    for (attachment, bytes) in [(&first, b"first".as_slice()), (&second, b"second".as_slice())] {
        let fetched = b
            .attachment(received.item_id, attachment.blob_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fetched, bytes);
    }

    for text in ["homework", "notes-part1", "scan"] {
        let groups = b.query_items(query(text), false).await;
        assert_eq!(groups.len(), 1, "searching {text:?}");
        assert_eq!(id(&groups[0].1[0]), id(&added));
    }
    let images = Query {
        kinds: vec![ItemKind::Image],
        ..query("")
    };
    assert_eq!(id(&b.query_items(images, false).await[0].1[0]), id(&added));
}

#[tokio::test]
async fn items_sharing_a_group_id_keep_it_across_sync() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    let group = stash_crdt::new_item_id();
    let first = add_text_in(&a, "first", Some(group)).await;
    let second = add_text_in(&a, "second", Some(group)).await;
    assert_eq!(first.item.group_id, Some(group));

    b.sync_now().await.unwrap();
    let items = b.items().await;
    assert_eq!(items, vec![second, first]);
    assert!(items.iter().all(|s| s.item.group_id == Some(group)));
}

#[tokio::test]
async fn add_item_refuses_an_attachment_that_was_never_staged() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (session, _dir) = new_session(&relay_url).await;
    let result = session.add_item(String::new(), &[[0u8; 32]], None, None).await;
    assert!(matches!(result, Err(SessionError::NotStaged)));
    assert!(session.items().await.is_empty());
}

/// #48 over a real relay: C is invited by B, and everyone's items reach everyone.
#[tokio::test]
async fn a_device_invited_by_a_second_member_syncs_with_everyone() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    b.sync_now().await.unwrap();
    pair(&b, &c).await;
    c.announce_join().await.unwrap();
    a.sync_now().await.unwrap();

    for session in [&a, &b, &c] {
        assert_eq!(session.members().await.len(), 3);
    }

    let from_a = add_text(&a, "from A").await;
    let from_c = add_text(&c, "from C").await;
    assert!(from_a.synced && from_c.synced);
    for session in [&a, &b, &c] {
        session.sync_now().await.unwrap();
        let items = session.items().await;
        let texts = texts(&items);
        assert!(texts.contains(&"from A") && texts.contains(&"from C"));
    }
}

#[tokio::test]
async fn a_removed_device_is_told_once() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &c).await;
    assert!(!c.is_removed().await);

    let mut events = c.subscribe();
    a.remove_member(c.device_id().await).await.unwrap();

    c.sync_now().await.unwrap();
    assert!(c.is_removed().await);
    let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(event, SessionEvent::RemovedFromGroup));

    c.sync_now().await.unwrap();
    let again = tokio::time::timeout(Duration::from_millis(200), events.recv()).await;
    assert!(again.is_err(), "the removal is only reported once");
}

#[tokio::test]
async fn a_group_name_syncs_and_reaches_a_late_joiner_through_resync() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    let group = stash_crdt::new_item_id();
    add_text_in(&a, "photo", Some(group)).await;
    a.rename_group(group, "  Japan trip ").await;
    assert_eq!(a.items().await[0].group_name.as_deref(), Some("Japan trip"));

    b.sync_now().await.unwrap();
    assert_eq!(b.items().await[0].group_name.as_deref(), Some("Japan trip"));

    // C joins after the rename went out, and only gets it from the resync.
    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &c).await;
    a.resync_all().await.unwrap();
    c.sync_now().await.unwrap();
    let items = c.items().await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].group_name.as_deref(), Some("Japan trip"));
}

#[tokio::test]
async fn an_item_with_a_ttl_expires_and_the_app_is_told() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (session, _dir) = new_session(&relay_url).await;

    let burning = session
        .add_item("burn".to_string(), &[], None, Some(1_000))
        .await
        .unwrap();
    let kept = add_text(&session, "keep").await;
    let expires_at = burning.item.expires_at.expect("a ttl sets an expiry");
    let (created_ms, _, _) = stash_crdt::hlc::unpack(burning.item.created_at);
    assert!(expires_at >= created_ms + 1_000);
    assert_eq!(kept.item.expires_at, None);

    assert_eq!(session.purge_expired().await, 0);

    let mut events = session.subscribe();
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    assert_eq!(session.purge_expired().await, 1);

    let removed = next_event(&mut events, |e| match e {
        SessionEvent::ItemRemoved(id) => Some(id),
        _ => None,
    })
    .await;
    assert_eq!(removed, id(&burning));
    assert_eq!(session.items().await, vec![kept]);
}

#[tokio::test]
async fn pairing_with_a_device_on_another_protocol_version_says_so() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (session, _dir) = new_session(&relay_url).await;

    let mut request = session.pairing_request().await;
    // The first four bytes are the sender's protocol version.
    let other_version = stash_schema::PROTOCOL_VERSION + 1;
    request[..4].copy_from_slice(&other_version.to_be_bytes());

    let error = session.accept_pairing(&request).await.unwrap_err().to_string();
    assert!(error.contains("protocol version"), "{error}");
    assert!(error.contains(&other_version.to_string()), "{error}");

    let error = session.apply_pair_response(&request).await.unwrap_err().to_string();
    assert!(error.contains("protocol version"), "{error}");

    let error = session.accept_pairing(b"hello").await.unwrap_err().to_string();
    assert!(error.contains("not a stash pairing code"), "{error}");
}

#[tokio::test]
async fn changes_from_a_peer_arrive_as_events() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    let mut events = b.subscribe();

    let added = add_text(&a, "from A").await;
    b.sync_now().await.unwrap();
    let upsert = next_event(&mut events, |e| match e {
        SessionEvent::ItemUpsert(s) => Some(s),
        _ => None,
    })
    .await;
    assert_eq!(upsert, added);

    let edited = a.edit_item(id(&added), "edited".into()).await.unwrap().unwrap();
    b.sync_now().await.unwrap();
    let upsert = next_event(&mut events, |e| match e {
        SessionEvent::ItemUpsert(s) => Some(s),
        _ => None,
    })
    .await;
    assert_eq!(upsert, edited);

    a.remove_items(&[id(&added)]).await;
    b.sync_now().await.unwrap();
    let removed = next_event(&mut events, |e| match e {
        SessionEvent::ItemRemoved(id) => Some(id),
        _ => None,
    })
    .await;
    assert_eq!(removed, id(&added));
}

#[tokio::test]
async fn background_sync_reports_a_peers_item() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    // Before starting: the loop polls once right away, then every 15 s.
    let added = add_text(&a, "polled").await;
    let mut events = b.subscribe();
    b.start_sync().await.unwrap();

    let upsert = next_event(&mut events, |e| match e {
        SessionEvent::ItemUpsert(s) if s.item.item_id == added.item.item_id => Some(s),
        _ => None,
    })
    .await;
    assert_eq!(upsert, added);
    b.stop_sync().await;
}

#[tokio::test]
async fn add_item_and_sync_uploads_an_attachment_in_the_background() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    let mut events = a.subscribe();
    let staged = a
        .stage_attachment("photo.png".into(), "image/png".into(), b"bytes", None)
        .await
        .unwrap();
    let added = a
        .add_item_and_sync(String::new(), &[staged.blob_id], None, None)
        .await
        .unwrap();
    assert!(!added.synced, "returns once stored, before the upload");
    synced_upsert(&mut events, id(&added)).await;

    b.sync_now().await.unwrap();
    let fetched = b.attachment(id(&added), staged.blob_id).await.unwrap();
    assert_eq!(fetched.as_deref(), Some(b"bytes".as_slice()));
}

#[tokio::test]
async fn accept_pairing_and_resync_brings_a_new_device_the_older_items() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let before = add_text(&a, "from before the join").await;

    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    let accepted = a.accept_pairing_and_resync(&c.pairing_request().await).await.unwrap();
    c.apply_pair_response(&accepted.response_bytes).await.unwrap();

    // The resync runs in the background, so poll for it.
    tokio::time::timeout(Duration::from_secs(5), async {
        while c.items().await.is_empty() {
            c.sync_now().await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the resync should reach the new device");
    assert_eq!(c.items().await, vec![before]);
}

#[tokio::test]
async fn join_moves_to_the_groups_relay_and_announces_itself() {
    let (group_relay, _group_dir) = spawn_test_relay().await;
    let (other_relay, _other_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&group_relay).await;
    let (b, _b_dir) = new_unpaired_session(&other_relay).await;

    let accepted = a.accept_pairing(&b.pairing_request().await).await.unwrap();
    b.join(&accepted.response_bytes).await.unwrap();

    a.sync_now().await.unwrap();
    assert!(
        a.heard_from(&b.device_id().await).await,
        "the announcement went out on the group's relay"
    );
    add_text(&a, "after the join").await;
    b.sync_now().await.unwrap();
    assert_eq!(texts(&b.items().await), ["after the join"]);
}

#[tokio::test]
async fn set_relay_restarts_a_running_background_sync_on_the_new_relay() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = open_session(Start::Unpaired, None, None).await;
    let accepted = a.accept_pairing(&b.pairing_request().await).await.unwrap();
    b.apply_pair_response(&accepted.response_bytes).await.unwrap();
    b.start_sync().await.unwrap();

    let added = add_text(&a, "waiting on the relay").await;
    let mut events = b.subscribe();
    b.set_relay(Some(relay(&relay_url, None))).await.unwrap();
    assert!(b.has_relay());

    let upsert = next_event(&mut events, |e| match e {
        SessionEvent::ItemUpsert(s) => Some(s),
        _ => None,
    })
    .await;
    assert_eq!(upsert, added);
    b.stop_sync().await;
}

#[tokio::test]
async fn a_flood_of_transfer_progress_does_not_push_out_other_events() {
    let (session, _dir) = open_session(Start::Genesis, None, None).await;
    let mut events = session.subscribe();
    let added = add_text(&session, "after the flood").await;
    for sent_bytes in 0..1_000 {
        session.emit(SessionEvent::TransferProgress {
            item_id: id(&added),
            direction: TransferDirection::Upload,
            sent_bytes,
            total_bytes: 1_000,
        });
    }
    session.remove_items(&[id(&added)]).await;

    assert_eq!(synced_upsert(&mut events, id(&added)).await, added);
    let removed = next_event(&mut events, |e| match e {
        SessionEvent::ItemRemoved(item_id) => Some(item_id),
        _ => None,
    })
    .await;
    assert_eq!(removed, id(&added));
}

#[tokio::test]
async fn a_peers_join_and_removal_arrive_as_events() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    let mut events = b.subscribe();

    pair(&a, &c).await;
    b.sync_now().await.unwrap();
    let c_id = c.device_id().await;
    let joined = next_event(&mut events, |e| match e {
        SessionEvent::MemberJoined(device_id) => Some(device_id),
        _ => None,
    })
    .await;
    assert_eq!(joined, c_id);

    a.remove_member(c_id).await.unwrap();
    b.sync_now().await.unwrap();
    // The rotation carries the removal, which is applied first.
    let left = next_event(&mut events, |e| match e {
        SessionEvent::MemberLeft(device_id) => Some(device_id),
        _ => None,
    })
    .await;
    assert_eq!(left, c_id);
    let epoch = next_event(&mut events, |e| match e {
        SessionEvent::EpochChanged(epoch) => Some(epoch),
        _ => None,
    })
    .await;
    assert!(epoch > 0);
}

#[tokio::test]
async fn background_sync_resends_a_note_added_while_the_relay_was_down() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    a.set_relay(Some(relay(&spawn_failing_relay().await, None)))
        .await
        .unwrap();
    let added = add_text(&a, "written offline").await;
    assert!(!added.synced);

    let mut events = a.subscribe();
    a.set_relay(Some(relay(&relay_url, None))).await.unwrap();
    a.start_sync().await.unwrap();
    synced_upsert(&mut events, id(&added)).await;
    a.stop_sync().await;

    b.sync_now().await.unwrap();
    assert_eq!(texts(&b.items().await), vec!["written offline"]);
}

#[tokio::test]
async fn editing_an_item_whose_upload_is_pending_waits_for_the_upload() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    let added = add_file(&a, "photo.png", "image/png", b"bytes").await;
    let edited = a.edit_item(id(&added), "caption".to_string()).await.unwrap().unwrap();
    assert!(!edited.synced);
    b.sync_now().await.unwrap();
    assert!(
        b.items().await.is_empty(),
        "peers shouldn't see the item before its blob is uploaded"
    );

    assert!(a.sync_item(id(&added)).await.unwrap().synced);
    b.sync_now().await.unwrap();
    assert_eq!(texts(&b.items().await), vec!["caption"]);
}

#[tokio::test]
async fn a_removal_made_while_the_relay_was_down_reaches_the_group_later() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (c, _c_dir) = new_unpaired_session(&relay_url).await;
    let (d, _d_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &c).await;
    pair(&a, &d).await;

    a.set_relay(Some(relay(&spawn_failing_relay().await, None)))
        .await
        .unwrap();
    let c_id = c.device_id().await;
    a.remove_member(c_id).await.unwrap();

    a.set_relay(Some(relay(&relay_url, None))).await.unwrap();
    a.start_sync().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            d.sync_now().await.unwrap();
            if !d.members().await.contains(&c_id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the removal never reached the third member");
    a.stop_sync().await;

    c.sync_now().await.unwrap();
    assert!(c.is_removed().await);
}

#[tokio::test]
async fn grouping_an_item_whose_upload_is_pending_waits_for_the_upload() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    let added = add_file(&a, "photo.png", "image/png", b"bytes").await;
    let group = stash_crdt::new_item_id();
    a.set_items_group(&[id(&added)], Some(group)).await;

    // The item shouldn't be broadcast to peers yet because its blob isn't on the relay.
    b.sync_now().await.unwrap();
    assert!(
        b.items().await.is_empty(),
        "peers shouldn't see the item before its blob is uploaded"
    );

    // After uploading blobs, peers see the item in the assigned group.
    assert!(a.sync_item(id(&added)).await.unwrap().synced);
    b.sync_now().await.unwrap();
    let b_items = b.items().await;
    assert_eq!(b_items.len(), 1);
    assert_eq!(b_items[0].item.group_id, Some(group));
}

#[tokio::test]
async fn edit_item_and_sync_triggers_sync_item_when_upload_is_pending() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    let mut events = a.subscribe();
    let added = add_file(&a, "photo.png", "image/png", b"bytes").await;
    assert!(!a.items().await[0].synced);

    let edited = a
        .edit_item_and_sync(id(&added), "new caption".into())
        .await
        .unwrap()
        .unwrap();
    assert!(!edited.synced, "returns immediately while upload happens in background");

    synced_upsert(&mut events, id(&added)).await;

    b.sync_now().await.unwrap();
    assert_eq!(texts(&b.items().await), vec!["new caption"]);
    let fetched = b
        .attachment(id(&added), added.item.attachments[0].blob_id)
        .await
        .unwrap();
    assert_eq!(fetched.as_deref(), Some(b"bytes".as_slice()));
}

#[tokio::test]
async fn sync_now_retries_pending_sync_items() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;

    // Add a file item without starting background sync, so it stays in pending_sync.
    let added = add_file(&a, "photo.png", "image/png", b"bytes").await;
    assert!(!a.items().await[0].synced);

    // sync_now should retry and upload the pending item.
    a.sync_now().await.unwrap();
    assert!(a.items().await[0].synced);

    b.sync_now().await.unwrap();
    let b_items = b.items().await;
    assert_eq!(b_items.len(), 1);
    assert_eq!(id(&b_items[0]), id(&added));
}

#[path = "lan_tests.rs"]
mod lan;

#[path = "nearby_tests.rs"]
mod nearby;

#[path = "code_pairing_tests.rs"]
mod code_pairing;

/// The background upload of `add_item_and_sync` and another sync of the same
/// item at once still finish, and the item reaches the other device.
async fn concurrent_syncs_of_one_item_finish() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_session(&relay_url).await;
    let (b, _b_dir) = new_unpaired_session(&relay_url).await;
    pair(&a, &b).await;
    let mut events = a.subscribe();

    let staged = a
        .stage_attachment("v.mp4".into(), "video/mp4".into(), &vec![5u8; 300_000], None)
        .await
        .unwrap();
    let added = a
        .add_item_and_sync(String::new(), &[staged.blob_id], None, None)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), a.sync_item(id(&added)))
        .await
        .expect("stuck");
    // Uploaded once: a single run reached the end of the blob.
    let finished_upload = |event: &SessionEvent| {
        matches!(event, SessionEvent::TransferProgress {
            direction: TransferDirection::Upload,
            sent_bytes,
            total_bytes,
            ..
        } if sent_bytes == total_bytes)
    };
    let mut finished_uploads = 0;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match events.recv().await.unwrap() {
                event if finished_upload(&event) => finished_uploads += 1,
                SessionEvent::ItemUpsert(s) if s.item.item_id == id(&added) && s.synced => break,
                _ => {}
            }
        }
    })
    .await
    .expect("never synced");

    let summary = tokio::time::timeout(Duration::from_secs(10), b.sync_now())
        .await
        .expect("stuck")
        .unwrap();
    // Sent once: the Join, then the item.
    assert_eq!(summary.applied, 2);
    assert_eq!(b.items().await.iter().map(id).collect::<Vec<_>>(), vec![id(&added)]);
    while let Ok(event) = events.try_recv() {
        if finished_upload(&event) {
            finished_uploads += 1;
        }
    }
    assert_eq!(finished_uploads, 1);
}

#[tokio::test]
async fn concurrent_syncs_of_one_item_finish_single_threaded() {
    concurrent_syncs_of_one_item_finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_syncs_of_one_item_finish_multi_threaded() {
    concurrent_syncs_of_one_item_finish().await;
}
