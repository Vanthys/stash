//! Unit tests for the FFI-facing API (split out of api.rs for
//! readability — see api.rs's `#[path]` mod declaration).

use super::*;
use futures_util::StreamExt;

async fn spawn_test_relay() -> (String, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let state = stash_server::AppState::open(dir.path()).unwrap();
    let router = stash_server::build_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (format!("http://{addr}"), dir)
}

/// Same as `spawn_test_relay`, but private — only requests carrying a
/// bearer token derived from `passphrase` are served. Proves the whole
/// chain end to end: `create_new`'s `relay_passphrase` param →
/// `stash_crypto::derive_relay_token` → `MailboxClient::with_auth` →
/// the relay's own `require_access_token` middleware.
async fn spawn_test_relay_private(passphrase: &str) -> (String, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let token = stash_crypto::derive_relay_token(passphrase.as_bytes());
    let state = stash_server::AppState::open_private(dir.path(), Some(std::collections::HashSet::from([token]))).unwrap();
    let router = stash_server::build_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (format!("http://{addr}"), dir)
}

/// Local storage encryption key for tests — see `build_storage_key`'s doc;
/// real callers source this from the platform keychain, tests just need a
/// fixed 32 bytes.
const TEST_STORAGE_KEY: [u8; 32] = [7u8; 32];

async fn new_handle(relay_url: &str) -> (StashHandle, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let identity = StashHandle::generate_identity();
    let handle = StashHandle::create_new(
        identity.ed25519_seed,
        identity.x25519_secret,
        dir.path().to_string_lossy().to_string(),
        TEST_STORAGE_KEY.to_vec(),
        Some(relay_url.to_string()),
        None,
    )
    .await
    .unwrap();
    (handle, dir)
}

async fn new_unpaired_handle(relay_url: &str) -> (StashHandle, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let identity = StashHandle::generate_identity();
    let handle = StashHandle::start_unpaired(
        identity.ed25519_seed,
        identity.x25519_secret,
        dir.path().to_string_lossy().to_string(),
        TEST_STORAGE_KEY.to_vec(),
        Some(relay_url.to_string()),
        None,
    )
    .await
    .unwrap();
    (handle, dir)
}

/// Proves the real end-to-end wiring composes: `create_new`'s
/// `relay_passphrase` → `stash_crypto::derive_relay_token` →
/// `MailboxClient::with_auth` → the relay's `require_access_token`
/// middleware actually letting a real request through. Deliberately *not*
/// re-testing "wrong passphrase gets rejected" here too — that's the same
/// middleware already covered cheaply (raw byte tokens, no real KDF) by
/// `stash-server`'s own tests; duplicating it here would only add another
/// ~hundred-ms `derive_relay_token` call for no new coverage. Broadcasting
/// is a no-op against a *single-device* stash (`seal_for_all_members` has no
/// one to send to, so no HTTP request happens at all regardless of relay
/// auth) — so this pairs two devices first, to get a real network push to
/// actually observe. B never needs the passphrase itself: every relay call
/// this test observes is one A makes with its own (correctly authenticated)
/// client.
#[tokio::test]
async fn item_add_against_a_private_relay_syncs_with_the_right_passphrase() {
    const CORRECT: &str = "correct horse battery staple";
    let (relay_url, _relay_dir) = spawn_test_relay_private(CORRECT).await;

    let a_dir = tempfile::tempdir().unwrap();
    let a_identity = StashHandle::generate_identity();
    let a = StashHandle::create_new(
        a_identity.ed25519_seed,
        a_identity.x25519_secret,
        a_dir.path().to_string_lossy().to_string(),
        TEST_STORAGE_KEY.to_vec(),
        Some(relay_url.clone()),
        Some(CORRECT.to_string()),
    )
    .await
    .unwrap();

    let (b, _b_dir) = new_unpaired_handle(&relay_url).await; // no passphrase — never needs one here

    let request_bytes = b.pairing_request_bytes().await.unwrap();
    let response_bytes = a.pairing_accept(request_bytes).await.unwrap().response_bytes;
    b.pairing_apply_response(response_bytes).await.unwrap();

    // A now has a real fellow member (B), so broadcasting actually reaches
    // the network. With the correct passphrase, it authenticates.
    let view = a.item_add("text/plain".to_string(), b"should sync".to_vec()).await.unwrap();
    assert!(view.synced, "the matching passphrase must authenticate successfully");
}

#[tokio::test]
async fn create_new_then_add_item_lists_it() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let view = handle.item_add("text/plain".to_string(), b"hello".to_vec()).await.unwrap();
    assert_eq!(view.content_type, "text/plain");
    assert_eq!(view.inline_payload, b"hello");
    assert!(!view.has_attachment);

    let items = handle.items_list().await.unwrap();
    assert_eq!(items, vec![view]);
}

/// A device set up with `relay_url: None` (purely local use — see
/// `create_new`'s doc comment and docs/roadmap.md's "Relay choice" item)
/// must still work as a local item store: `item_add`/`items_list` succeed
/// with no relay involved at all, and `item_add`'s best-effort broadcast
/// just marks the item unsynced rather than erroring the whole call —
/// `sync::broadcast` is a no-op here anyway (single-device, no fellow
/// member to send to), so this doesn't even reach `MailboxClient::disabled`,
/// but the point is nothing *requires* a relay to exist for local use.
#[tokio::test]
async fn create_new_with_no_relay_still_works_as_a_local_item_store() {
    let dir = tempfile::tempdir().unwrap();
    let identity = StashHandle::generate_identity();
    let handle = StashHandle::create_new(
        identity.ed25519_seed,
        identity.x25519_secret,
        dir.path().to_string_lossy().to_string(),
        TEST_STORAGE_KEY.to_vec(),
        None,
        None,
    )
    .await
    .unwrap();

    let view = handle.item_add("text/plain".to_string(), b"local only".to_vec()).await.unwrap();
    assert_eq!(view.inline_payload, b"local only");
    assert!(view.synced, "single-device broadcast is a no-op (no fellow member), so this counts as synced");

    let items = handle.items_list().await.unwrap();
    assert_eq!(items, vec![view]);
}

/// Same as above, but with a second (already-paired) member — this is the
/// case that actually exercises `MailboxClient::disabled`'s fail-fast path,
/// since `seal_for_all_members` now has someone to send to.
#[tokio::test]
async fn item_add_with_no_relay_against_a_real_group_marks_the_item_unsynced_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let identity = StashHandle::generate_identity();
    let a = StashHandle::create_new(
        identity.ed25519_seed,
        identity.x25519_secret,
        dir.path().to_string_lossy().to_string(),
        TEST_STORAGE_KEY.to_vec(),
        None,
        None,
    )
    .await
    .unwrap();

    // A second member, reachable only via a *different* client's relay —
    // irrelevant here, since A itself has none and never even tries to
    // contact one; only A's own (disabled) client matters for this test.
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;
    let request_bytes = b.pairing_request_bytes().await.unwrap();
    let accepted = a.pairing_accept(request_bytes).await.unwrap();
    assert!(!accepted.relay_delivered, "A has no relay, so automatic delivery can't have happened");
    assert!(accepted.relay_error.is_some());
    b.pairing_apply_response(accepted.response_bytes).await.unwrap();

    let view = a.item_add("text/plain".to_string(), b"no relay".to_vec()).await.unwrap();
    assert!(!view.synced, "no relay configured means broadcasting to a real fellow member fails");
}

/// `ItemLog::active` is a plain `HashMap` internally — this proves
/// `items_list()` still comes back newest-first regardless, including
/// for items added back-to-back fast enough to land in the same
/// millisecond (where comparing only the unpacked `created_at_ms`, as
/// opposed to the raw packed HLC, could tie and leave the order
/// unspecified).
#[tokio::test]
async fn items_list_is_always_newest_first() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let mut added = Vec::new();
    for i in 0..8 {
        added.push(handle.item_add("text/plain".to_string(), format!("item {i}").into_bytes()).await.unwrap());
    }

    let listed = handle.items_list().await.unwrap();
    let expected: Vec<ItemView> = added.into_iter().rev().collect();
    assert_eq!(listed, expected, "items_list() must return newest-added-first, deterministically");
}

/// The full story end to end through the bridge layer: pair two
/// handles via bytes (exactly what would travel through a QR code),
/// then prove they actually share a group by syncing a real item
/// through a real relay.
#[tokio::test]
async fn pairing_then_sync_now_converges_two_handles() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;

    let request_bytes = b.pairing_request_bytes().await.unwrap();
    let response_bytes = a.pairing_accept(request_bytes).await.unwrap().response_bytes;
    b.pairing_apply_response(response_bytes).await.unwrap();

    let view = a.item_add("text/plain".to_string(), b"via bridge".to_vec()).await.unwrap();

    // B's mailbox now has two things queued: the membership-join
    // broadcast `pairing_accept` sent (which B already knows about via
    // `apply_pair_response`, but re-applying a `Join` is harmless) and
    // the item — both count as "applied", not just the item.
    let summary = b.sync_now().await.unwrap();
    assert_eq!(summary, SyncSummaryView { applied: 2, rejected: 0 });

    let items = b.items_list().await.unwrap();
    assert_eq!(items, vec![view]);
}

/// The relay-auto-delivery path: `pairing_accept` pushes the response to
/// B's pairing-response token itself, so B can complete pairing via
/// `pairing_poll_response` alone — never touching `pairing_apply_response`
/// with a manually-carried blob at all.
#[tokio::test]
async fn pairing_accept_auto_delivers_a_response_the_new_device_can_poll_for() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;

    // Nothing queued yet — B hasn't been accepted.
    assert_eq!(b.pairing_poll_response().await.unwrap(), None);

    let request_bytes = b.pairing_request_bytes().await.unwrap();
    let accepted = a.pairing_accept(request_bytes).await.unwrap();
    assert!(accepted.relay_delivered, "relay delivery should succeed: {:?}", accepted.relay_error);

    let response_bytes = b.pairing_poll_response().await.unwrap().expect("accept should have delivered a response");
    b.pairing_apply_response(response_bytes).await.unwrap();

    let view = a.item_add("text/plain".to_string(), b"via relay auto-delivery".to_vec()).await.unwrap();
    b.sync_now().await.unwrap();
    assert_eq!(b.items_list().await.unwrap(), vec![view]);
}

#[tokio::test]
async fn attachment_add_then_get_roundtrips() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let view = handle
        .item_add_attachment("image/png".to_string(), "image/png".to_string(), b"fake png".to_vec())
        .await
        .unwrap();
    assert!(view.has_attachment);
    assert!(view.inline_payload.is_empty());

    let plaintext = handle.item_get_attachment(view.id).await.unwrap().unwrap();
    assert_eq!(plaintext, b"fake png");
}

/// The gap `attachment_from_a_peer_with_no_local_blob_yet_is_blob_missing`
/// (in `stash-engine`) documents from the engine's side: the item log
/// only ever carries an attachment's metadata, never its ciphertext.
/// This proves the bridge layer actually closes that gap — B never
/// touched the file directly, only received the item over a real
/// relay, and `item_get_attachment` must still produce the real bytes
/// by fetching the blob on demand.
#[tokio::test]
async fn a_synced_peer_can_fetch_an_attachment_it_never_uploaded() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;

    let request_bytes = b.pairing_request_bytes().await.unwrap();
    let response_bytes = a.pairing_accept(request_bytes).await.unwrap().response_bytes;
    b.pairing_apply_response(response_bytes).await.unwrap();

    let view = a
        .item_add_attachment("photo.png".to_string(), "image/png".to_string(), b"real bytes".to_vec())
        .await
        .unwrap();
    assert!(view.synced, "upload succeeded against a real relay, should read as synced");

    b.sync_now().await.unwrap();
    let synced_items = b.items_list().await.unwrap();
    assert_eq!(synced_items.len(), 1);
    assert!(synced_items[0].has_attachment);

    let plaintext = b.item_get_attachment(view.id).await.unwrap().unwrap();
    assert_eq!(plaintext, b"real bytes");
}

#[tokio::test]
async fn uploading_a_large_attachment_emits_progress_reaching_full_size() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let mut events = Box::pin(handle.events_stream());
    // Bigger than one progress chunk (see `PROGRESS_CHUNK_BYTES` in
    // stash-transport) so there's more than a single event to observe.
    let payload = vec![9u8; 200 * 1024];
    let plaintext_len = payload.len() as u64;
    let view = handle
        .item_add_attachment("big.bin".to_string(), "application/octet-stream".to_string(), payload)
        .await
        .unwrap();
    assert!(view.synced);

    let mut progress = Vec::new();
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(2), events.next())
            .await
            .unwrap()
            .unwrap();
        match event {
            StashEvent::TransferProgress { direction, sent_bytes, total_bytes, .. } => {
                assert_eq!(direction, TransferDirection::Upload);
                progress.push((sent_bytes, total_bytes));
            }
            StashEvent::ItemUpsert(_) => break, // the upload always finishes before this fires
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert!(progress.len() > 1, "expected more than one progress event");
    // The uploaded ciphertext is a little larger than the plaintext
    // (AEAD tag overhead), so compare against what the events
    // themselves agree on, not the plaintext size.
    let ciphertext_len = progress[0].1;
    assert!(ciphertext_len >= plaintext_len);
    assert!(progress.iter().all(|&(_, t)| t == ciphertext_len));
    assert_eq!(progress.last().unwrap().0, ciphertext_len);
}

/// `resync_all` didn't used to retry a failed blob upload at all — only
/// re-broadcast metadata. Proves it now actually fixes a stuck-on-Local
/// attachment: point the client at a relay address nothing is listening
/// on yet (the upload fails outright, `synced: false`), then bring a
/// relay up on that same address and resync.
#[tokio::test]
async fn resync_all_recovers_an_item_whose_blob_upload_initially_failed() {
    let temp_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = temp_listener.local_addr().unwrap();
    drop(temp_listener); // freed, but nothing is listening on it yet
    let relay_url = format!("http://{addr}");

    let (handle, _dir) = new_handle(&relay_url).await;
    let view = handle
        .item_add_attachment("photo.png".to_string(), "image/png".to_string(), b"bytes".to_vec())
        .await
        .unwrap();
    assert!(!view.synced, "nothing was listening yet, the upload should have failed");

    let relay_dir = tempfile::tempdir().unwrap();
    let state = stash_server::AppState::open(relay_dir.path()).unwrap();
    let router = stash_server::build_router(state);
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    handle.resync_all().await.unwrap();
    let items = handle.items_list().await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, view.id);
    assert!(items[0].synced, "resync_all should retry the failed blob upload and succeed now the relay is up");
}

#[tokio::test]
async fn item_edit_then_remove_updates_the_list() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let added = handle.item_add("text/plain".to_string(), b"v1".to_vec()).await.unwrap();
    let edited = handle.item_edit(added.id.clone(), b"v2".to_vec()).await.unwrap().unwrap();
    assert_eq!(edited.inline_payload, b"v2");
    assert_eq!(handle.items_list().await.unwrap(), vec![edited]);

    handle.item_remove(added.id).await.unwrap();
    assert!(handle.items_list().await.unwrap().is_empty());
}

#[tokio::test]
async fn member_remove_broadcasts_leave_and_rotation_to_the_third_member() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (c, _c_dir) = new_unpaired_handle(&relay_url).await;
    let (d, _d_dir) = new_unpaired_handle(&relay_url).await;

    for target in [&c, &d] {
        let request_bytes = target.pairing_request_bytes().await.unwrap();
        let response_bytes = a.pairing_accept(request_bytes).await.unwrap().response_bytes;
        target.pairing_apply_response(response_bytes).await.unwrap();
    }
    // D needs to learn about C too, and vice versa — pairing only tells
    // each new device about the one it paired with directly.
    {
        let engine_a = a.engine.lock().await;
        let mut engine_d = d.engine.lock().await;
        engine_d.apply_membership_op(&engine_a.own_join_op()).unwrap();
    }

    let c_device_id = { c.engine.lock().await.device_id().to_vec() };
    a.member_remove(c_device_id.clone()).await.unwrap();

    let members = a.members_list().await.unwrap();
    assert!(members.iter().all(|m| m.device_id != c_device_id));
}

/// The exact gap `resync_all` exists to close: an item added while a
/// device was the group's only member was broadcast to nobody (there was
/// nobody else yet — see `seal_for_all_members_excludes_self_and_targets_every_peer`
/// in `stash-engine`). A device that joins afterwards has no way to see
/// it until someone re-announces it.
#[tokio::test]
async fn resync_all_lets_a_late_joining_member_see_a_pre_existing_item() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;

    let view = a.item_add("text/plain".to_string(), b"added before c existed".to_vec()).await.unwrap();

    let (c, _c_dir) = new_unpaired_handle(&relay_url).await;
    let request_bytes = c.pairing_request_bytes().await.unwrap();
    let response_bytes = a.pairing_accept(request_bytes).await.unwrap().response_bytes;
    c.pairing_apply_response(response_bytes).await.unwrap();

    // Without a resync, C's mailbox has nothing item-related waiting —
    // only the Join broadcast `pairing_accept` sent (harmless, already known).
    let summary = c.sync_now().await.unwrap();
    assert_eq!(summary.applied, 1);
    assert!(c.items_list().await.unwrap().is_empty());

    let resynced = a.resync_all().await.unwrap();
    assert_eq!(resynced, 1);

    let summary = c.sync_now().await.unwrap();
    assert_eq!(summary, SyncSummaryView { applied: 1, rejected: 0 });
    assert_eq!(c.items_list().await.unwrap(), vec![view]);
}

#[tokio::test]
async fn subscribe_events_observes_an_item_upsert() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let mut events = Box::pin(handle.events_stream());
    let view = handle.item_add("text/plain".to_string(), b"observed".to_vec()).await.unwrap();

    let event = tokio::time::timeout(std::time::Duration::from_secs(2), events.next())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(event, StashEvent::ItemUpsert(v) if v == view));
}

/// A wrong passphrase used to fail silently in the background loop (stderr
/// only) — it must now surface as a `SyncError` event naming the cause.
#[tokio::test]
async fn background_sync_with_a_wrong_passphrase_emits_a_sync_error() {
    let (relay_url, _relay_dir) = spawn_test_relay_private("right").await;
    let dir = tempfile::tempdir().unwrap();
    let identity = StashHandle::generate_identity();
    let handle = StashHandle::create_new(
        identity.ed25519_seed,
        identity.x25519_secret,
        dir.path().to_string_lossy().to_string(),
        TEST_STORAGE_KEY.to_vec(),
        Some(relay_url),
        Some("wrong".to_string()),
    )
    .await
    .unwrap();

    let mut events = Box::pin(handle.events_stream());
    handle.sync_start(None).await.unwrap();
    let message = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(StashEvent::SyncError { message }) = events.next().await {
                break message;
            }
        }
    })
    .await
    .expect("expected a SyncError event");
    assert!(message.contains("401"), "unexpected message: {message}");
    handle.sync_stop().await;
}

#[tokio::test]
async fn sync_start_then_stop_does_not_error() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    handle.sync_start(None).await.unwrap();
    handle.sync_stop().await;
}

#[tokio::test]
async fn items_query_searches_filters_and_groups() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let note = handle.item_add("text/plain".to_string(), b"Rust sync design notes".to_vec()).await.unwrap();
    let link = handle
        .item_add("text/uri-list".to_string(), b"https://docs.rs/rusqlite".to_vec())
        .await
        .unwrap();
    assert_eq!(note.kind, ItemKind::Text);
    assert_eq!(link.kind, ItemKind::Link);

    let query = |text: &str| ItemQuery {
        text: text.to_string(),
        kinds: Vec::new(),
        created_after_ms: None,
        created_before_ms: None,
        unsynced_only: false,
        sort: SortOrder::CreatedDesc,
        group_by: GroupBy::None,
    };

    let groups = handle.items_query(query("rus"), 0).await.unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].key, "all");
    assert_eq!(groups[0].items, vec![link.clone(), note.clone()]);

    let only_notes = ItemQuery {
        kinds: vec![ItemKind::Text],
        ..query("rus")
    };
    assert_eq!(handle.items_query(only_notes, 0).await.unwrap()[0].items, vec![note.clone()]);

    let by_kind = ItemQuery {
        group_by: GroupBy::Kind,
        ..query("")
    };
    let groups = handle.items_query(by_kind, 0).await.unwrap();
    let labels: Vec<_> = groups.iter().map(|g| g.label.as_str()).collect();
    assert_eq!(labels, ["Notes", "Links"]);

    assert!(handle.items_query(query("nomatch"), 0).await.unwrap().is_empty());
}
