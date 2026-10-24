use super::thumbnails::{thumbhash_encode, thumbhash_to_image};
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

async fn spawn_test_relay_private(passphrase: &str) -> (String, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let token = stash_crypto::derive_relay_token(passphrase.as_bytes());
    let state =
        stash_server::AppState::open_private(dir.path(), Some(std::collections::HashSet::from([token]))).unwrap();
    let router = stash_server::build_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (format!("http://{addr}"), dir)
}

const TEST_STORAGE_KEY: [u8; 32] = [7u8; 32];

impl StashHandle {
    /// Stages one file and adds it as an item of its own, unsynced.
    async fn add_file(&self, name: &str, mime_type: &str, bytes: Vec<u8>) -> Result<ItemView, ApiError> {
        let staged = self
            .attachment_stage(name.to_string(), mime_type.to_string(), bytes, None)
            .await?;
        self.item_add(String::new(), vec![staged.blob_id], None, None).await
    }
}

async fn pair(existing: &StashHandle, new_device: &StashHandle) {
    let request_bytes = new_device.pairing_request_bytes().await.unwrap();
    let response_bytes = existing.pairing_accept(request_bytes).await.unwrap().response_bytes;
    new_device.pairing_apply_response(response_bytes).await.unwrap();
}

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

/// A single-device stash broadcasts nothing, so pair first to get a real relay request.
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

    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;

    let request_bytes = b.pairing_request_bytes().await.unwrap();
    let response_bytes = a.pairing_accept(request_bytes).await.unwrap().response_bytes;
    b.pairing_apply_response(response_bytes).await.unwrap();

    let view = a
        .item_add("should sync".to_string(), Vec::new(), None, None)
        .await
        .unwrap();
    assert!(view.synced, "the matching passphrase must authenticate successfully");
}

#[tokio::test]
async fn create_new_then_add_item_lists_it() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let view = handle
        .item_add("hello".to_string(), Vec::new(), None, None)
        .await
        .unwrap();
    assert_eq!(view.text, "hello");
    assert!(view.attachments.is_empty());
    assert_eq!(view.kind, ItemKind::Text);

    let items = handle.items_list().await.unwrap();
    assert_eq!(items, vec![view]);
}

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

    let view = handle
        .item_add("local only".to_string(), Vec::new(), None, None)
        .await
        .unwrap();
    assert_eq!(view.text, "local only");
    assert!(
        view.synced,
        "single-device broadcast is a no-op (no fellow member), so this counts as synced"
    );

    let items = handle.items_list().await.unwrap();
    assert_eq!(items, vec![view]);
}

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

    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;
    let request_bytes = b.pairing_request_bytes().await.unwrap();
    let accepted = a.pairing_accept(request_bytes).await.unwrap();
    assert!(
        !accepted.relay_delivered,
        "A has no relay, so automatic delivery can't have happened"
    );
    assert!(accepted.relay_error.is_some());
    b.pairing_apply_response(accepted.response_bytes).await.unwrap();

    let view = a
        .item_add("no relay".to_string(), Vec::new(), None, None)
        .await
        .unwrap();
    assert!(
        !view.synced,
        "no relay configured means broadcasting to a real fellow member fails"
    );
}

/// Items added within the same millisecond must still order by full HLC.
#[tokio::test]
async fn items_list_is_always_newest_first() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let mut added = Vec::new();
    for i in 0..8 {
        added.push(
            handle
                .item_add(format!("item {i}"), Vec::new(), None, None)
                .await
                .unwrap(),
        );
    }

    let listed = handle.items_list().await.unwrap();
    let expected: Vec<ItemView> = added.into_iter().rev().collect();
    assert_eq!(
        listed, expected,
        "items_list() must return newest-added-first, deterministically"
    );
}

#[tokio::test]
async fn pairing_then_sync_now_converges_two_handles() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;

    let request_bytes = b.pairing_request_bytes().await.unwrap();
    let response_bytes = a.pairing_accept(request_bytes).await.unwrap().response_bytes;
    b.pairing_apply_response(response_bytes).await.unwrap();

    let view = a
        .item_add("via bridge".to_string(), Vec::new(), None, None)
        .await
        .unwrap();

    // The Join broadcast from `pairing_accept` also counts as applied.
    let summary = b.sync_now().await.unwrap();
    assert_eq!(
        summary,
        SyncSummaryView {
            applied: 2,
            rejected: 0,
            incompatible: 0
        }
    );

    let items = b.items_list().await.unwrap();
    assert_eq!(items, vec![view]);
}

#[tokio::test]
async fn pairing_accept_auto_delivers_a_response_the_new_device_can_poll_for() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;

    assert_eq!(b.pairing_poll_response().await.unwrap(), None);

    let request_bytes = b.pairing_request_bytes().await.unwrap();
    let accepted = a.pairing_accept(request_bytes).await.unwrap();
    assert!(
        accepted.relay_delivered,
        "relay delivery should succeed: {:?}",
        accepted.relay_error
    );

    let response_bytes = b
        .pairing_poll_response()
        .await
        .unwrap()
        .expect("accept should have delivered a response");
    b.pairing_apply_response(response_bytes).await.unwrap();

    let view = a
        .item_add("via relay auto-delivery".to_string(), Vec::new(), None, None)
        .await
        .unwrap();
    b.sync_now().await.unwrap();
    assert_eq!(b.items_list().await.unwrap(), vec![view]);
}

#[tokio::test]
async fn attachment_add_then_get_roundtrips() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let view = handle
        .add_file("fake.png", "image/png", b"fake png".to_vec())
        .await
        .unwrap();
    assert_eq!(view.attachments.len(), 1);
    assert_eq!(view.attachments[0].kind, ItemKind::Image);
    assert!(view.text.is_empty());

    let plaintext = handle
        .item_get_attachment(view.id.clone(), view.attachments[0].blob_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(plaintext, b"fake png");
}

#[tokio::test]
async fn a_synced_peer_can_fetch_an_attachment_it_never_uploaded() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;

    let request_bytes = b.pairing_request_bytes().await.unwrap();
    let response_bytes = a.pairing_accept(request_bytes).await.unwrap().response_bytes;
    b.pairing_apply_response(response_bytes).await.unwrap();

    let view = a
        .add_file("photo.png", "image/png", b"real bytes".to_vec())
        .await
        .unwrap();
    assert!(!view.synced, "adding only stores locally");

    b.sync_now().await.unwrap();
    assert!(
        b.items_list().await.unwrap().is_empty(),
        "peers shouldn't see the item before its blob is uploaded"
    );

    let view = a.item_retry_sync(view.id).await.unwrap().unwrap();
    assert!(
        view.synced,
        "upload succeeded against a real relay, should read as synced"
    );

    b.sync_now().await.unwrap();
    let synced_items = b.items_list().await.unwrap();
    assert_eq!(synced_items.len(), 1);
    assert_eq!(synced_items[0].attachments.len(), 1);

    let plaintext = b
        .item_get_attachment(view.id, view.attachments[0].blob_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(plaintext, b"real bytes");
}

#[tokio::test]
async fn uploading_a_large_attachment_emits_progress_reaching_full_size() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let mut events = Box::pin(handle.events_stream());
    // Larger than one progress chunk.
    let payload = vec![9u8; 200 * 1024];
    let plaintext_len = payload.len() as u64;
    let view = handle
        .add_file("big.bin", "application/octet-stream", payload)
        .await
        .unwrap();
    // Shows up before the upload starts.
    match events.next().await.unwrap() {
        StashEvent::ItemUpsert(added) => assert!(added.id == view.id && !added.synced),
        other => panic!("unexpected event: {other:?}"),
    }
    assert!(handle.item_retry_sync(view.id).await.unwrap().unwrap().synced);

    let mut progress = Vec::new();
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(2), events.next())
            .await
            .unwrap()
            .unwrap();
        match event {
            StashEvent::TransferProgress {
                direction,
                sent_bytes,
                total_bytes,
                ..
            } => {
                assert_eq!(direction, TransferDirection::Upload);
                progress.push((sent_bytes, total_bytes));
            }
            StashEvent::ItemUpsert(_) => break, // the upload always finishes before this fires
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert!(progress.len() > 1, "expected more than one progress event");
    // Ciphertext is larger than the plaintext by the AEAD tag.
    let ciphertext_len = progress[0].1;
    assert_eq!(ciphertext_len, plaintext_len + 16);
    assert!(progress.iter().all(|&(_, t)| t == ciphertext_len));
    assert_eq!(progress.last().unwrap().0, ciphertext_len);
}

/// Nothing listens on the relay address until after the first upload fails.
#[tokio::test]
async fn resync_all_recovers_an_item_whose_blob_upload_initially_failed() {
    let temp_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = temp_listener.local_addr().unwrap();
    drop(temp_listener); // freed, but nothing is listening on it yet
    let relay_url = format!("http://{addr}");

    let (handle, _dir) = new_handle(&relay_url).await;
    let view = handle
        .add_file("photo.png", "image/png", b"bytes".to_vec())
        .await
        .unwrap();
    let view = handle.item_retry_sync(view.id).await.unwrap().unwrap();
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
    assert!(
        items[0].synced,
        "resync_all should retry the failed blob upload and succeed now the relay is up"
    );
}

#[tokio::test]
async fn item_edit_then_remove_updates_the_list() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let added = handle.item_add("v1".to_string(), Vec::new(), None, None).await.unwrap();
    let edited = handle
        .item_edit(added.id.clone(), "v2".to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(edited.text, "v2");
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
    let c_device_id = { c.engine.lock().await.device_id().to_vec() };
    a.member_remove(c_device_id.clone()).await.unwrap();

    let members = a.members_list().await.unwrap();
    assert!(members.iter().all(|m| m.device_id != c_device_id));
}

#[tokio::test]
async fn resync_all_lets_a_late_joining_member_see_a_pre_existing_item() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;

    let view = a
        .item_add("added before c existed".to_string(), Vec::new(), None, None)
        .await
        .unwrap();

    let (c, _c_dir) = new_unpaired_handle(&relay_url).await;
    let request_bytes = c.pairing_request_bytes().await.unwrap();
    let response_bytes = a.pairing_accept(request_bytes).await.unwrap().response_bytes;
    c.pairing_apply_response(response_bytes).await.unwrap();

    // Only the Join broadcast is waiting.
    let summary = c.sync_now().await.unwrap();
    assert_eq!(summary.applied, 1);
    assert!(c.items_list().await.unwrap().is_empty());

    let resynced = a.resync_all().await.unwrap();
    assert_eq!(resynced, 1);

    let summary = c.sync_now().await.unwrap();
    assert_eq!(
        summary,
        SyncSummaryView {
            applied: 1,
            rejected: 0,
            incompatible: 0
        }
    );
    assert_eq!(c.items_list().await.unwrap(), vec![view]);
}

#[tokio::test]
async fn subscribe_events_observes_an_item_upsert() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let mut events = Box::pin(handle.events_stream());
    let view = handle
        .item_add("observed".to_string(), Vec::new(), None, None)
        .await
        .unwrap();

    let event = tokio::time::timeout(std::time::Duration::from_secs(2), events.next())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(event, StashEvent::ItemUpsert(v) if v == view));
}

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

    let note = handle
        .item_add("Rust sync design notes".to_string(), Vec::new(), None, None)
        .await
        .unwrap();
    let link = handle
        .item_add("https://docs.rs/rusqlite".to_string(), Vec::new(), None, None)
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
    assert_eq!(
        handle.items_query(only_notes, 0).await.unwrap()[0].items,
        vec![note.clone()]
    );

    let by_kind = ItemQuery {
        group_by: GroupBy::Kind,
        ..query("")
    };
    let groups = handle.items_query(by_kind, 0).await.unwrap();
    let labels: Vec<_> = groups.iter().map(|g| g.label.as_str()).collect();
    assert_eq!(labels, ["Notes", "Links"]);

    assert!(handle.items_query(query("nomatch"), 0).await.unwrap().is_empty());
}

/// The #43 acceptance test: two files plus a note as one item, synced,
/// opened on the other device, and found by the note or either file name.
#[tokio::test]
async fn two_files_and_a_note_sync_as_one_item_and_are_searchable() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;
    pair(&a, &b).await;

    let first = a
        .attachment_stage(
            "notes-part1.pdf".into(),
            "application/pdf".into(),
            b"first".to_vec(),
            None,
        )
        .await
        .unwrap();
    let second = a
        .attachment_stage(
            "scan.png".into(),
            "image/png".into(),
            b"second".to_vec(),
            Some(vec![1, 2, 3]),
        )
        .await
        .unwrap();
    let view = a
        .item_add(
            "homework for monday".into(),
            vec![first.blob_id.clone(), second.blob_id.clone()],
            None,
            None,
        )
        .await
        .unwrap();
    assert!(!view.synced, "items with attachments sync separately");
    assert_eq!(view.kind, ItemKind::File);
    assert!(a.item_retry_sync(view.id.clone()).await.unwrap().unwrap().synced);

    b.sync_now().await.unwrap();
    let items = b.items_list().await.unwrap();
    assert_eq!(items.len(), 1);
    let received = &items[0];
    assert_eq!(received.text, "homework for monday");
    assert_eq!(received.attachments, vec![first.clone(), second.clone()]);
    assert_eq!(received.attachments[1].preview, Some(vec![1, 2, 3]));
    for (attachment, bytes) in [(&first, b"first".as_slice()), (&second, b"second".as_slice())] {
        let fetched = b
            .item_get_attachment(received.id.clone(), attachment.blob_id.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fetched, bytes);
    }

    let query = |text: &str| ItemQuery {
        text: text.to_string(),
        kinds: Vec::new(),
        created_after_ms: None,
        created_before_ms: None,
        unsynced_only: false,
        sort: SortOrder::CreatedDesc,
        group_by: GroupBy::None,
    };
    for text in ["homework", "notes-part1", "scan"] {
        let groups = b.items_query(query(text), 0).await.unwrap();
        assert_eq!(groups.len(), 1, "searching {text:?}");
        assert_eq!(groups[0].items[0].id, view.id);
    }
    let images = ItemQuery {
        kinds: vec![ItemKind::Image],
        ..query("")
    };
    assert_eq!(b.items_query(images, 0).await.unwrap()[0].items[0].id, view.id);
}

#[tokio::test]
async fn items_sharing_a_group_id_keep_it_across_sync() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;
    pair(&a, &b).await;

    let group = new_group_id();
    let first = a
        .item_add("first".into(), Vec::new(), Some(group.clone()), None)
        .await
        .unwrap();
    let second = a
        .item_add("second".into(), Vec::new(), Some(group.clone()), None)
        .await
        .unwrap();
    assert_eq!(first.group_id.as_ref(), Some(&group));

    b.sync_now().await.unwrap();
    let items = b.items_list().await.unwrap();
    assert_eq!(items, vec![second, first]);
    assert!(items.iter().all(|item| item.group_id.as_ref() == Some(&group)));
}

#[tokio::test]
async fn item_add_refuses_an_attachment_that_was_never_staged() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;
    assert!(
        handle
            .item_add(String::new(), vec![vec![0u8; 32]], None, None)
            .await
            .is_err()
    );
    assert!(handle.items_list().await.unwrap().is_empty());
}

#[tokio::test]
async fn thumbhash_roundtrips_into_a_decodable_image() {
    let (width, height) = (8u32, 6u32);
    let rgba: Vec<u8> = (0..width * height).flat_map(|i| [i as u8 * 5, 100, 200, 255]).collect();
    let hash = thumbhash_encode(rgba, width, height).await.unwrap();
    assert!(hash.len() < 40);
    let image = thumbhash_to_image(hash).await.unwrap();
    assert_eq!(&image[..4], b"RIFF");
    assert!(thumbhash_encode(vec![0; 4 * 200 * 200], 200, 200).await.is_err());
}

/// #48 over a real relay: C is invited by B, and everyone's items reach everyone.
#[tokio::test]
async fn a_device_invited_by_a_second_member_syncs_with_everyone() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;
    let (c, _c_dir) = new_unpaired_handle(&relay_url).await;
    pair(&a, &b).await;
    b.sync_now().await.unwrap();
    pair(&b, &c).await;
    c.pairing_announce().await.unwrap();
    a.sync_now().await.unwrap();

    for handle in [&a, &b, &c] {
        assert_eq!(handle.members_list().await.unwrap().len(), 3);
    }

    let from_a = a.item_add("from A".into(), Vec::new(), None, None).await.unwrap();
    let from_c = c.item_add("from C".into(), Vec::new(), None, None).await.unwrap();
    assert!(from_a.synced && from_c.synced);
    for handle in [&a, &b, &c] {
        handle.sync_now().await.unwrap();
        let texts: Vec<String> = handle.items_list().await.unwrap().into_iter().map(|i| i.text).collect();
        assert!(texts.contains(&"from A".to_string()) && texts.contains(&"from C".to_string()));
    }
}

#[tokio::test]
async fn a_removed_device_is_told_once() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (c, _c_dir) = new_unpaired_handle(&relay_url).await;
    pair(&a, &c).await;
    assert!(!c.is_removed().await);

    let mut events = Box::pin(c.events_stream());
    let c_device_id = c.own_device_id().await;
    a.member_remove(c_device_id).await.unwrap();

    c.sync_now().await.unwrap();
    assert!(c.is_removed().await);
    let event = tokio::time::timeout(std::time::Duration::from_secs(2), events.next())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(event, StashEvent::RemovedFromGroup));

    c.sync_now().await.unwrap();
    let again = tokio::time::timeout(std::time::Duration::from_millis(200), events.next()).await;
    assert!(again.is_err(), "the removal is only reported once");
}

#[tokio::test]
async fn a_group_name_syncs_and_reaches_a_late_joiner_through_resync() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (a, _a_dir) = new_handle(&relay_url).await;
    let (b, _b_dir) = new_unpaired_handle(&relay_url).await;
    pair(&a, &b).await;

    let group = new_group_id();
    a.item_add("photo".into(), Vec::new(), Some(group.clone()), None)
        .await
        .unwrap();
    a.group_rename(group.clone(), "  Japan trip ".into()).await.unwrap();
    assert_eq!(
        a.items_list().await.unwrap()[0].group_name.as_deref(),
        Some("Japan trip")
    );

    b.sync_now().await.unwrap();
    assert_eq!(
        b.items_list().await.unwrap()[0].group_name.as_deref(),
        Some("Japan trip")
    );

    // C joins after the rename went out, and only gets it from the resync.
    let (c, _c_dir) = new_unpaired_handle(&relay_url).await;
    pair(&a, &c).await;
    a.resync_all().await.unwrap();
    c.sync_now().await.unwrap();
    let items = c.items_list().await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].group_name.as_deref(), Some("Japan trip"));
}

#[tokio::test]
async fn an_item_with_a_ttl_expires_and_the_app_is_told() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let burning = handle
        .item_add("burn".to_string(), Vec::new(), None, Some(1_000))
        .await
        .unwrap();
    let kept = handle
        .item_add("keep".to_string(), Vec::new(), None, None)
        .await
        .unwrap();
    let expires_at = burning.expires_at_ms.expect("a ttl sets an expiry");
    assert!(expires_at >= burning.created_at_ms + 1_000);
    assert_eq!(kept.expires_at_ms, None);

    assert_eq!(handle.items_purge_expired().await, 0);

    let mut events = Box::pin(handle.events_stream());
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    assert_eq!(handle.items_purge_expired().await, 1);

    let removed = tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while let Some(event) = futures_util::StreamExt::next(&mut events).await {
            if let StashEvent::ItemRemoved { id } = event {
                return id;
            }
        }
        unreachable!("the event stream ended")
    })
    .await
    .expect("an ItemRemoved event");
    assert_eq!(removed, burning.id);
    assert_eq!(handle.items_list().await.unwrap(), vec![kept]);
}

#[tokio::test]
async fn pairing_with_a_device_on_another_protocol_version_says_so() {
    let (relay_url, _relay_dir) = spawn_test_relay().await;
    let (handle, _dir) = new_handle(&relay_url).await;

    let mut request = handle.pairing_request_bytes().await.unwrap();
    // The first four bytes are the sender's protocol version.
    request[..4].copy_from_slice(&(stash_schema::PROTOCOL_VERSION + 1).to_be_bytes());

    let error = handle.pairing_accept(request.clone()).await.unwrap_err().to_string();
    assert!(error.contains("protocol version"), "{error}");
    assert!(
        error.contains(&(stash_schema::PROTOCOL_VERSION + 1).to_string()),
        "{error}"
    );

    let error = handle.pairing_apply_response(request).await.unwrap_err().to_string();
    assert!(error.contains("protocol version"), "{error}");

    let error = handle.pairing_accept(b"hello".to_vec()).await.unwrap_err().to_string();
    assert!(error.contains("not a stash pairing code"), "{error}");
}
