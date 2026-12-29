//! Conversion and codec tests. The protocol itself is tested on
//! `stash_session::Session`.

use super::thumbnails::{thumbhash_encode, thumbhash_to_image};
use super::*;

async fn new_handle(dir: &tempfile::TempDir) -> StashHandle {
    let identity = StashHandle::generate_identity();
    StashHandle::create_new(
        identity.ed25519_seed,
        identity.x25519_secret,
        dir.path().to_string_lossy().to_string(),
        vec![7u8; 32],
        None,
        None,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn an_item_with_a_file_converts_to_a_view_and_back() {
    let dir = tempfile::tempdir().unwrap();
    let handle = new_handle(&dir).await;

    let staged = handle
        .attachment_stage("a.pdf".into(), "application/pdf".into(), b"pdf".to_vec(), None)
        .await
        .unwrap();
    assert_eq!(staged.kind, ItemKind::Pdf);
    let group = new_group_id();
    let view = handle
        .item_add(
            "note".into(),
            vec![staged.blob_id.clone()],
            Some(group.clone()),
            Some(60_000),
        )
        .await
        .unwrap();
    assert_eq!(view.text, "note");
    assert_eq!(view.attachments, vec![staged.clone()]);
    assert_eq!(view.group_id, Some(group));
    assert_eq!(view.kind, ItemKind::Pdf);
    assert!(view.expires_at_ms.unwrap() >= view.created_at_ms + 60_000);
    assert_eq!(handle.items_list().await.unwrap(), vec![view.clone()]);

    let bytes = handle
        .item_get_attachment(view.id.clone(), staged.blob_id, true)
        .await
        .unwrap();
    assert_eq!(bytes.as_deref(), Some(b"pdf".as_slice()));

    let query = ItemQuery {
        text: "note".into(),
        kinds: vec![ItemKind::Pdf],
        created_after_ms: None,
        created_before_ms: None,
        group_id: view.group_id.clone(),
        unsynced_only: true,
        sort: SortOrder::CreatedDesc,
        group_by: GroupBy::Kind,
    };
    let groups = handle.items_query(query, 0).await.unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!((groups[0].key.as_str(), groups[0].label.as_str()), ("kind:pdf", "PDFs"));
    assert_eq!(groups[0].items, vec![view]);
}

#[tokio::test]
async fn malformed_ids_are_errors_not_panics() {
    let dir = tempfile::tempdir().unwrap();
    let handle = new_handle(&dir).await;
    // Not base64, and base64 of the wrong length.
    assert!(handle.item_edit("not base64!".into(), "x".into()).await.is_err());
    assert!(
        handle
            .item_add(String::new(), vec![id_string(&[0; 5])], None, None)
            .await
            .is_err()
    );
    assert!(handle.member_remove(String::new()).await.is_err());
    assert!(!handle.member_heard_from("AAAA".into()).await);
}

/// The app keys stored nicknames and pending devices by these strings.
#[tokio::test]
async fn ids_are_standard_padded_base64() {
    let dir = tempfile::tempdir().unwrap();
    let handle = new_handle(&dir).await;
    let device_id = handle.own_device_id().await;
    assert_eq!(device_id.len(), 44);
    assert!(device_id.ends_with('='));
    assert_eq!(
        to_device_id(device_id.clone()).map(|id| id_string(&id)).unwrap(),
        device_id
    );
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

#[test]
fn files_kind_is_the_shared_kind_or_file() {
    let file = |name: &str, mime_type: &str| FileMeta {
        name: name.into(),
        mime_type: mime_type.into(),
    };
    assert_eq!(files_kind(Vec::new()), ItemKind::Text);
    assert_eq!(
        files_kind(vec![file("a.jpg", "image/jpeg"), file("b.png", "image/png")]),
        ItemKind::Image
    );
    // The name decides when the MIME type is generic.
    assert_eq!(
        files_kind(vec![file("scan.PDF", "application/octet-stream")]),
        ItemKind::Pdf
    );
    assert_eq!(
        files_kind(vec![file("a.jpg", "image/jpeg"), file("b.mp4", "video/mp4")]),
        ItemKind::File
    );
}

#[test]
fn relay_token_is_the_hex_the_relay_reads() {
    let token = relay_token("secret".into());
    let bytes: Vec<u8> = (0..token.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&token[i..i + 2], 16).unwrap())
        .collect();
    assert_eq!(bytes, stash_crypto::derive_relay_token(b"secret"));
}
