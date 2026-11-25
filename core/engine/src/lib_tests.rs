use super::*;
use stash_crdt::{RotationError, new_item_id};
use stash_schema::{Attachment, GroupId};
use stash_storage::StorageKey;

fn now() -> u64 {
    1_700_000_000_000
}

const TEST_STORAGE_KEY: StorageKey = [7u8; 32];

#[test]
fn two_devices_converge_on_concurrently_added_items() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    b.apply_membership_op(&a.own_join_op()).unwrap();
    a.apply_membership_op(&b.own_join_op()).unwrap();

    let op_from_a = a.add_item(now(), "from A", Vec::new(), None).unwrap();
    let op_from_b = b.add_item(now(), "from B", Vec::new(), None).unwrap();

    b.apply_remote_item_op(now(), op_from_a);
    a.apply_remote_item_op(now(), op_from_b);

    assert_eq!(a.active_items().count(), 2);
    assert_eq!(b.active_items().count(), 2);
}

#[test]
fn removed_device_is_excluded_from_the_next_epoch() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut c = Engine::new_genesis(DeviceIdentity::generate());
    a.apply_membership_op(&c.own_join_op()).unwrap();
    c.apply_membership_op(&a.own_join_op()).unwrap();
    // Shortcut for pairing.
    c.epoch = a.current_epoch().cloned();

    let (leave, rotate) = a.remove_device(c.device_id()).unwrap();
    c.apply_membership_op(&leave).unwrap();

    let outcome = c.apply_epoch_rotation(&rotate).unwrap();
    assert!(matches!(outcome, RotationOutcome::Excluded));
}

/// A and B, both members, with B on A's epoch. C is a third member to remove.
fn two_members_and_a_third(a: &mut Engine, b: &mut Engine, c: &Engine) {
    a.apply_membership_op(&b.own_join_op()).unwrap();
    b.apply_membership_op(&a.own_join_op()).unwrap();
    a.apply_membership_op(&c.own_join_op()).unwrap();
    b.apply_membership_op(&c.own_join_op()).unwrap();
    b.epoch = a.current_epoch().cloned();
}

#[test]
fn a_late_rotation_does_not_roll_the_epoch_back() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    let c = Engine::new_genesis(DeviceIdentity::generate());
    let d = Engine::new_genesis(DeviceIdentity::generate());
    two_members_and_a_third(&mut a, &mut b, &c);
    for x in [&mut a, &mut b] {
        x.apply_membership_op(&d.own_join_op()).unwrap();
    }

    let (_, rotate_2) = a.remove_device(c.device_id()).unwrap();
    let (_, rotate_3) = a.remove_device(d.device_id()).unwrap();

    assert!(matches!(
        b.apply_epoch_rotation(&rotate_3).unwrap(),
        RotationOutcome::Included(_)
    ));
    assert!(matches!(
        b.apply_epoch_rotation(&rotate_2).unwrap(),
        RotationOutcome::Stale
    ));
    // The second copy of the same rotation, from the control channel.
    assert!(matches!(
        b.apply_epoch_rotation(&rotate_3).unwrap(),
        RotationOutcome::Stale
    ));
    assert_eq!(b.current_epoch(), a.current_epoch());
}

#[test]
fn a_rotation_from_before_a_device_joined_does_not_mark_it_removed() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    let c = Engine::new_genesis(DeviceIdentity::generate());
    a.apply_membership_op(&c.own_join_op()).unwrap();
    let (_, rotate_2) = a.remove_device(c.device_id()).unwrap();

    // B joins after the rotation, so it has no wrap in it.
    a.apply_membership_op(&b.own_join_op()).unwrap();
    b.apply_membership_op(&a.own_join_op()).unwrap();
    b.epoch = a.current_epoch().cloned();
    assert!(matches!(
        b.apply_epoch_rotation(&rotate_2).unwrap(),
        RotationOutcome::Stale
    ));
    assert!(!b.is_removed());
}

#[test]
fn a_late_catchup_response_does_not_roll_the_epoch_back() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    let c = Engine::new_genesis(DeviceIdentity::generate());
    two_members_and_a_third(&mut a, &mut b, &c);

    let old_answer = a.catchup_response_for(b.device_id()).unwrap();
    let (_, rotate_2) = a.remove_device(c.device_id()).unwrap();
    b.apply_epoch_rotation(&rotate_2).unwrap();

    let a_x25519 = a.public_identity().x25519_public;
    b.apply_catchup_response(&a_x25519, &old_answer).unwrap();
    assert_eq!(b.current_epoch(), a.current_epoch());
}

#[test]
fn a_device_offline_during_rotation_recovers_via_the_control_channel() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let c = Engine::new_genesis(DeviceIdentity::generate());
    let mut d = Engine::new_genesis(DeviceIdentity::generate());
    a.apply_membership_op(&c.own_join_op()).unwrap();
    a.apply_membership_op(&d.own_join_op()).unwrap();
    d.apply_membership_op(&a.own_join_op()).unwrap();
    d.apply_membership_op(&c.own_join_op()).unwrap();
    d.epoch = a.current_epoch().cloned();

    let (leave, rotate) = a.remove_device(c.device_id()).unwrap();
    let _ = leave;

    let (_regular_token, regular_envelope) = a
        .seal_for(d.device_id(), &LogEntry::EpochRotate(rotate.clone()))
        .unwrap();
    assert!(
        d.open_from_mailbox(now(), &regular_envelope).is_err(),
        "a stale device cannot open a mailbox envelope sealed under an epoch it doesn't have"
    );

    let control_envelope = a
        .seal_for_control(now(), d.device_id(), &LogEntry::EpochRotate(rotate))
        .unwrap();
    assert!(d.own_control_tokens(now()).contains(&control_envelope.control_token));

    let (sender, event) = d.open_from_control(now(), &control_envelope).unwrap();
    assert_eq!(sender, a.device_id());
    assert!(matches!(
        event,
        InboundEvent::EpochRotationApplied(RotationOutcome::Included(_))
    ));
    assert_eq!(d.current_epoch(), a.current_epoch());
}

#[test]
fn pairing_then_item_sync_converges_two_engines() {
    let mut existing = Engine::new_genesis(DeviceIdentity::generate());
    let mut new_device = Engine::new_unpaired(DeviceIdentity::generate());
    assert!(new_device.current_epoch().is_none());

    let request = new_device.pair_request(now()).join;
    let response = existing.accept_pair_request(&request).unwrap();
    new_device.apply_pair_response(&response).unwrap();

    assert_eq!(new_device.current_epoch(), existing.current_epoch());
    assert!(existing.is_active_member(&new_device.device_id()));
    assert!(new_device.is_active_member(&existing.device_id()));

    let op = existing.add_item(now(), "paired for real", Vec::new(), None).unwrap();
    let item_id = item_id_of(&op);
    let (_token, envelope) = existing.seal_for(new_device.device_id(), &LogEntry::Item(op)).unwrap();
    new_device.open_from_mailbox(now(), &envelope).unwrap();

    assert_eq!(new_device.get_item(&item_id).unwrap().text, "paired for real");
}

#[test]
fn a_freshly_paired_device_is_heard_from_once_it_announces_itself() {
    let mut existing = Engine::new_genesis(DeviceIdentity::generate());
    let mut new_device = Engine::new_unpaired(DeviceIdentity::generate());
    let response = existing
        .accept_pair_request(&new_device.pair_request(now()).join)
        .unwrap();
    new_device.apply_pair_response(&response).unwrap();
    assert!(!existing.heard_from(&new_device.device_id()));

    let hello = LogEntry::Membership(new_device.own_join_op());
    let (_token, envelope) = new_device.seal_for(existing.device_id(), &hello).unwrap();
    // The join itself may be redundant to the receiver; contact is what counts.
    let _ = existing.open_from_mailbox(now(), &envelope);
    assert!(existing.heard_from(&new_device.device_id()));
}

#[test]
fn accepting_a_pair_request_broadcasts_the_new_member_like_any_join() {
    let mut existing = Engine::new_genesis(DeviceIdentity::generate());
    let mut third = Engine::new_genesis(DeviceIdentity::generate());
    existing.apply_membership_op(&third.own_join_op()).unwrap();
    third.apply_membership_op(&existing.own_join_op()).unwrap();
    third.epoch = existing.current_epoch().cloned();

    let new_device = Engine::new_unpaired(DeviceIdentity::generate());
    let request = new_device.pair_request(now()).join;
    existing.accept_pair_request(&request).unwrap();

    let sealed = existing.seal_for_all_members(&LogEntry::Membership(request)).unwrap();
    assert_eq!(
        sealed.len(),
        2,
        "every other member gets notified, including the new device itself"
    );
    let third_token = existing.current_epoch().unwrap().mailbox_token(&third.device_id());
    let (_, _token, envelope) = sealed
        .iter()
        .find(|(_, token, _)| *token == third_token)
        .expect("third's mailbox token must be among the recipients");
    third.open_from_mailbox(now(), envelope).unwrap();

    assert!(third.is_active_member(&new_device.device_id()));
}

#[test]
fn edit_then_remove_then_late_edit_stays_removed() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let op = a.add_item(now(), "v1", Vec::new(), None).unwrap();
    let id = match &op {
        ItemOp::Add(item) => item.item_id,
        _ => unreachable!(),
    };

    a.edit_item(now() + 1, id, "v2").unwrap();
    assert_eq!(a.get_item(&id).unwrap().text, "v2");

    let remove_op = a.remove_item(now() + 2, id);
    assert!(a.get_item(&id).is_none());

    a.apply_remote_item_op(
        now() + 3,
        ItemOp::Add(StashItem {
            item_id: id,
            created_at: op_created_at(&op),
            modified_at: 0, // even an "earliest possible" timestamp
            text: "resurrected?".to_string(),
            attachments: Vec::new(),
            group_id: None,
            expires_at: None,
        }),
    );
    assert!(a.get_item(&id).is_none());
    let _ = remove_op;
}

fn op_created_at(op: &ItemOp) -> stash_schema::HlcTimestamp {
    match op {
        ItemOp::Add(item) => item.created_at,
        ItemOp::Remove { tombstone_at, .. } => *tombstone_at,
        ItemOp::NameGroup { named_at, .. } => *named_at,
        ItemOp::Retime { at, .. } => *at,
    }
}

#[test]
fn item_log_survives_a_real_restart() {
    let dir = tempfile::tempdir().unwrap();
    let identity = DeviceIdentity::generate();
    let (ed25519_seed, x25519_secret) = identity.to_secret_bytes();

    let id = {
        let mut engine = Engine::new_genesis_with_storage(identity, dir.path(), TEST_STORAGE_KEY).unwrap();
        let op = engine.add_item(now(), "survives restart", Vec::new(), None).unwrap();
        engine
            .edit_item(now() + 1, item_id_of(&op), "edited before restart")
            .unwrap();
        item_id_of(&op)
    };

    let same_identity = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);
    let reopened = Engine::open(same_identity, dir.path(), TEST_STORAGE_KEY).unwrap();
    assert_eq!(reopened.get_item(&id).unwrap().text, "edited before restart");
}

#[test]
fn membership_and_epoch_survive_a_real_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut existing = Engine::new_genesis(DeviceIdentity::generate());

    let new_identity = DeviceIdentity::generate();
    let (ed25519_seed, x25519_secret) = new_identity.to_secret_bytes();
    let new_device_id = new_identity.device_id();

    {
        let mut new_device = Engine::new_unpaired_with_storage(new_identity, dir.path(), TEST_STORAGE_KEY).unwrap();
        let request = new_device.pair_request(now()).join;
        let response = existing.accept_pair_request(&request).unwrap();
        new_device.apply_pair_response(&response).unwrap();
        assert_eq!(new_device.current_epoch(), existing.current_epoch());
    }

    let same_identity = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);
    let mut reopened = Engine::open(same_identity, dir.path(), TEST_STORAGE_KEY).unwrap();

    assert_eq!(reopened.device_id(), new_device_id);
    assert_eq!(reopened.current_epoch(), existing.current_epoch());
    assert!(reopened.is_active_member(&existing.device_id()));

    let op = existing.add_item(now(), "after your reboot", Vec::new(), None).unwrap();
    let item_id = item_id_of(&op);
    let (_token, envelope) = existing.seal_for(reopened.device_id(), &LogEntry::Item(op)).unwrap();
    reopened.open_from_mailbox(now(), &envelope).unwrap();
    assert_eq!(reopened.get_item(&item_id).unwrap().text, "after your reboot");
}

fn item_id_of(op: &ItemOp) -> ItemId {
    match op {
        ItemOp::Add(item) => item.item_id,
        ItemOp::Remove { item_id, .. } | ItemOp::Retime { item_id, .. } => *item_id,
        ItemOp::NameGroup { .. } => unreachable!("not an item op"),
    }
}

#[test]
fn seal_for_all_members_excludes_self_and_targets_every_peer() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let b = Engine::new_genesis(DeviceIdentity::generate());
    let c = Engine::new_genesis(DeviceIdentity::generate());
    a.apply_membership_op(&b.own_join_op()).unwrap();
    a.apply_membership_op(&c.own_join_op()).unwrap();

    let op = a.add_item(now(), "broadcast me", Vec::new(), None).unwrap();
    let sealed = a.seal_for_all_members(&LogEntry::Item(op)).unwrap();

    assert_eq!(sealed.len(), 2, "one envelope per other member, none for self");
    let recipients: Vec<MailboxToken> = sealed.iter().map(|(_, token, _)| *token).collect();
    assert!(recipients.contains(&a.current_epoch().unwrap().mailbox_token(&b.device_id())));
    assert!(recipients.contains(&a.current_epoch().unwrap().mailbox_token(&c.device_id())));
}

#[test]
fn open_from_mailbox_roundtrips_a_membership_op() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    a.apply_membership_op(&b.own_join_op()).unwrap();
    b.apply_membership_op(&a.own_join_op()).unwrap();
    b.epoch = a.current_epoch().cloned();

    let c = DeviceIdentity::generate();
    let c_op = stash_crdt::self_signed_join(&c);
    a.apply_membership_op(&c_op).unwrap();

    let (_token, envelope) = a.seal_for(b.device_id(), &LogEntry::Membership(c_op)).unwrap();
    let (sender, event) = b.open_from_mailbox(now(), &envelope).unwrap();
    assert_eq!(sender, a.device_id());
    assert!(matches!(event, InboundEvent::MembershipApplied));
    assert!(b.is_active_member(&c.device_id()));
}

fn engine_with_storage(dir: &tempfile::TempDir) -> Engine {
    Engine::new_genesis_with_storage(DeviceIdentity::generate(), dir.path(), TEST_STORAGE_KEY).unwrap()
}

#[test]
fn item_with_text_and_two_attachments_roundtrips() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = engine_with_storage(&dir);

    let first = engine
        .store_attachment("one.pdf", "application/pdf", b"first file", None)
        .unwrap();
    let second = engine
        .store_attachment("two.png", "image/png", b"second file", Some(vec![1, 2]))
        .unwrap();
    assert_eq!(first.size_bytes, b"first file".len() as u64);
    let op = engine
        .add_item(now(), "homework", vec![first.clone(), second.clone()], None)
        .unwrap();
    let id = item_id_of(&op);

    let item = engine.get_item(&id).unwrap();
    assert_eq!(item.text, "homework");
    assert_eq!(item.attachments, vec![first.clone(), second.clone()]);
    let found = engine.attachment(&id, &second.blob_id).unwrap();
    assert_eq!(found.preview, Some(vec![1, 2]));
    assert_eq!(engine.attachment_plaintext(&first).unwrap(), b"first file");
    assert_eq!(engine.attachment_plaintext(found).unwrap(), b"second file");
}

#[test]
fn text_over_the_inline_limit_becomes_an_attachment() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = engine_with_storage(&dir);
    let long = "x".repeat(stash_schema::MAX_INLINE_TEXT + 1);

    let op = engine.add_item(now(), long.clone(), Vec::new(), None).unwrap();
    let item = engine.get_item(&item_id_of(&op)).unwrap();
    assert!(item.text.is_empty());
    assert_eq!(item.attachments.len(), 1);
    assert_eq!(item.attachments[0].mime_type, "text/plain");
    assert_eq!(
        engine.attachment_plaintext(&item.attachments[0]).unwrap(),
        long.as_bytes()
    );
}

#[test]
fn edit_changes_only_the_text_and_keeps_attachments() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = engine_with_storage(&dir);
    let attachment = engine.store_attachment("a.txt", "text/plain", b"a", None).unwrap();
    let op = engine
        .add_item(now(), "typo", vec![attachment.clone()], Some([3u8; 16]))
        .unwrap();
    let id = item_id_of(&op);

    engine.edit_item(now() + 1, id, "fixed").unwrap();
    let item = engine.get_item(&id).unwrap();
    assert_eq!(item.text, "fixed");
    assert_eq!(item.attachments, vec![attachment]);
    assert_eq!(item.group_id, Some([3u8; 16]));

    let too_long = "x".repeat(stash_schema::MAX_INLINE_TEXT + 1);
    assert!(matches!(
        engine.edit_item(now() + 2, id, too_long),
        Err(EditError::TextTooLong)
    ));
    assert!(matches!(
        engine.edit_item(now() + 3, new_item_id(), "x"),
        Err(EditError::NotFound)
    ));
}

#[test]
fn storing_an_attachment_without_storage_is_refused() {
    let engine = Engine::new_genesis(DeviceIdentity::generate());
    assert!(matches!(
        engine.store_attachment("a.png", "image/png", b"bytes", None),
        Err(AttachmentError::NoBlobStore)
    ));
}

#[test]
fn attachment_from_a_peer_with_no_local_blob_yet_is_blob_missing() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = engine_with_storage(&dir);

    let id = new_item_id();
    let attachment = Attachment {
        name: "a.png".to_string(),
        mime_type: "image/png".to_string(),
        size_bytes: 100,
        blob_id: [9u8; 32],
        blob_key: [1u8; 32],
        preview: None,
    };
    engine.apply_remote_item_op(
        now(),
        ItemOp::Add(StashItem {
            item_id: id,
            created_at: 1,
            modified_at: 1,
            text: String::new(),
            attachments: vec![attachment.clone()],
            group_id: None,
            expires_at: None,
        }),
    );

    assert!(matches!(
        engine.attachment_plaintext(&attachment),
        Err(AttachmentError::BlobMissing)
    ));
}

/// Delivers `entry` from `from` to `to` through a sealed envelope.
fn deliver(from: &Engine, to: &mut Engine, entry: &LogEntry) -> Result<InboundEvent, EngineError> {
    let (_token, envelope) = from.seal_for(to.device_id(), entry)?;
    Ok(to.open_from_mailbox(now(), &envelope)?.1)
}

fn member_ids(engine: &Engine) -> Vec<DeviceId> {
    let mut ids: Vec<_> = engine.active_members().map(|d| d.device_id).collect();
    ids.sort();
    ids
}

fn add_and_deliver(from: &mut Engine, others: [&mut Engine; 2], text: &str) {
    let op = from.add_item(now(), text, Vec::new(), None).unwrap();
    let id = item_id_of(&op);
    let entry = LogEntry::Item(op);
    for to in others {
        deliver(from, to, &entry).unwrap();
        assert_eq!(to.get_item(&id).unwrap().text, text);
    }
}

/// C is invited by B and never hears from A before sending.
#[test]
fn a_device_invited_by_a_second_member_learns_and_reaches_every_member() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_unpaired(DeviceIdentity::generate());
    let response = a.accept_pair_request(&b.pair_request(now()).join).unwrap();
    b.apply_pair_response(&response).unwrap();

    let mut c = Engine::new_unpaired(DeviceIdentity::generate());
    let response = b.accept_pair_request(&c.pair_request(now()).join).unwrap();
    c.apply_pair_response(&response).unwrap();

    let mut everyone = vec![a.device_id(), b.device_id(), c.device_id()];
    everyone.sort();
    // From the pair response alone.
    assert_eq!(member_ids(&c), everyone);
    assert_eq!(member_ids(&b), everyone);

    // A missed B's broadcast of C's join. C's own announcement still gets through.
    deliver(&c, &mut a, &LogEntry::Membership(c.own_join_op())).unwrap();
    assert_eq!(member_ids(&a), everyone);

    add_and_deliver(&mut a, [&mut b, &mut c], "from A");
    add_and_deliver(&mut b, [&mut a, &mut c], "from B");
    add_and_deliver(&mut c, [&mut a, &mut b], "from C");
}

#[test]
fn a_removed_device_knows_it_and_its_replayed_join_is_refused() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_unpaired(DeviceIdentity::generate());
    let response = a.accept_pair_request(&b.pair_request(now()).join).unwrap();
    b.apply_pair_response(&response).unwrap();
    let mut c = Engine::new_unpaired(DeviceIdentity::generate());
    let response = a.accept_pair_request(&c.pair_request(now()).join).unwrap();
    c.apply_pair_response(&response).unwrap();
    deliver(&a, &mut b, &LogEntry::Membership(c.own_join_op())).unwrap();
    assert!(!c.is_removed());

    let (leave, rotate) = a.remove_device(c.device_id()).unwrap();
    b.apply_epoch_rotation(&rotate).unwrap();
    deliver(&a, &mut b, &LogEntry::Membership(leave)).unwrap();
    assert!(!b.is_active_member(&c.device_id()));

    // The rotation alone tells C, before the leave arrives.
    assert!(matches!(
        c.apply_epoch_rotation(&rotate).unwrap(),
        RotationOutcome::Excluded
    ));
    assert!(c.is_removed());

    // A late or replayed join doesn't bring it back.
    assert!(matches!(
        b.apply_membership_op(&c.own_join_op()),
        Err(RotationError::Removed)
    ));
    assert!(!b.is_active_member(&c.device_id()));
}

fn search(engine: &Engine, text: &str) -> Vec<String> {
    let query = stash_search::Query {
        text: text.to_string(),
        ..Default::default()
    };
    engine
        .query_items(&query)
        .into_iter()
        .flat_map(|(_, items)| items.into_iter().map(|item| item.text.clone()))
        .collect()
}

#[test]
fn moving_an_item_between_groups_syncs_and_loses_to_newer_edits() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let group = [7u8; 16];
    let op = a.add_item(now(), "photo", Vec::new(), None).unwrap();
    let id = item_id_of(&op);

    let into = a.set_item_group(now() + 1, id, Some(group)).unwrap();
    assert_eq!(a.get_item(&id).unwrap().group_id, Some(group));
    assert_eq!(a.get_item(&id).unwrap().text, "photo");

    let out = a.set_item_group(now() + 2, id, None).unwrap();
    assert_eq!(a.get_item(&id).unwrap().group_id, None);

    // Replaying the older move on another replica must not win.
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    b.apply_remote_item_op(now(), op);
    b.apply_remote_item_op(now() + 3, out);
    b.apply_remote_item_op(now() + 4, into);
    assert_eq!(b.get_item(&id).unwrap().group_id, None);

    assert!(matches!(
        a.set_item_group(now() + 5, new_item_id(), Some(group)),
        Err(EditError::NotFound)
    ));
}

fn group_of(engine: &Engine, id: &ItemId) -> Option<GroupId> {
    engine.get_item(id).unwrap().group_id
}

#[test]
fn a_group_left_with_one_item_dissolves() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let (g1, g2) = ([1u8; 16], [2u8; 16]);
    let x = item_id_of(&a.add_item(now(), "x", Vec::new(), None).unwrap());
    let y = item_id_of(&a.add_item(now(), "y", Vec::new(), None).unwrap());
    let z = item_id_of(&a.add_item(now(), "z", Vec::new(), None).unwrap());

    // Both into a new group in one go; already-there and unknown ids are skipped.
    assert_eq!(a.set_items_group(now() + 1, &[x, y, new_item_id()], Some(g1)).len(), 2);
    assert!(a.set_items_group(now() + 2, &[x], Some(g1)).is_empty());

    // Moving y on leaves x alone in g1, so x leaves it too.
    let ops = a.set_items_group(now() + 3, &[y, z], Some(g2));
    assert_eq!(ops.len(), 3);
    assert_eq!(group_of(&a, &x), None);
    assert_eq!((group_of(&a, &y), group_of(&a, &z)), (Some(g2), Some(g2)));

    // The same for removing.
    let ops = a.remove_items(now() + 4, &[y]);
    assert_eq!(ops.len(), 2);
    assert_eq!(group_of(&a, &z), None);

    // Removing a whole group leaves nobody to move out.
    a.set_items_group(now() + 5, &[x, z], Some(g1));
    assert_eq!(a.remove_items(now() + 6, &[x, z]).len(), 2);
}

#[test]
fn search_follows_local_and_remote_item_ops() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let op = a.add_item(now(), "rust sync notes", Vec::new(), None).unwrap();
    let id = item_id_of(&op);
    assert_eq!(search(&a, "sync"), ["rust sync notes"]);

    a.edit_item(now() + 1, id, "groceries").unwrap();
    assert!(search(&a, "sync").is_empty());
    assert_eq!(search(&a, "groc"), ["groceries"]);

    // A stale remote edit loses the LWW merge, so the index must not take it.
    a.apply_remote_item_op(
        now() + 2,
        ItemOp::Add(StashItem {
            modified_at: op_created_at(&op),
            text: "stale remote".to_string(),
            ..a.get_item(&id).unwrap().clone()
        }),
    );
    assert!(search(&a, "stale").is_empty());
    assert_eq!(search(&a, "groceries").len(), 1);

    a.remove_item(now() + 3, id);
    assert!(search(&a, "groceries").is_empty());
}

#[test]
fn search_index_is_rebuilt_on_restart() {
    let dir = tempfile::tempdir().unwrap();
    let identity = DeviceIdentity::generate();
    let (ed25519_seed, x25519_secret) = identity.to_secret_bytes();
    {
        let mut engine = Engine::new_genesis_with_storage(identity, dir.path(), TEST_STORAGE_KEY).unwrap();
        engine.add_item(now(), "kept after restart", Vec::new(), None).unwrap();
        let gone = engine
            .add_item(now(), "removed before restart", Vec::new(), None)
            .unwrap();
        engine.remove_item(now() + 1, item_id_of(&gone));
    }
    let same_identity = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);
    let reopened = Engine::open(same_identity, dir.path(), TEST_STORAGE_KEY).unwrap();
    assert_eq!(search(&reopened, "restart"), ["kept after restart"]);
}

#[test]
fn a_group_name_makes_its_items_findable_and_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let identity = DeviceIdentity::generate();
    let (ed25519_seed, x25519_secret) = identity.to_secret_bytes();
    let group = [5u8; 16];
    {
        let mut engine = Engine::new_genesis_with_storage(identity, dir.path(), TEST_STORAGE_KEY).unwrap();
        engine.add_item(now(), "first photo", Vec::new(), Some(group)).unwrap();
        engine.add_item(now(), "second photo", Vec::new(), Some(group)).unwrap();
        engine.add_item(now(), "not in it", Vec::new(), None).unwrap();

        engine.name_group(now() + 1, group, "Japan trip");
        assert_eq!(search(&engine, "japan").len(), 2);

        // A rename replaces the old name in search, too.
        engine.name_group(now() + 2, group, "Kyoto");
        assert!(search(&engine, "japan").is_empty());
    }

    let same_identity = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);
    let reopened = Engine::open(same_identity, dir.path(), TEST_STORAGE_KEY).unwrap();
    assert_eq!(reopened.group_name(&group), Some("Kyoto"));
    assert_eq!(search(&reopened, "kyoto").len(), 2);
}

#[test]
fn a_remote_group_name_arriving_before_its_items_still_applies() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    let group = [6u8; 16];
    let item = a.add_item(now(), "photo", Vec::new(), Some(group)).unwrap();
    let name = a.name_group(now() + 1, group, "Holiday");

    b.apply_remote_item_op(now(), name);
    b.apply_remote_item_op(now(), item);
    assert_eq!(search(&b, "holiday"), ["photo"]);
}

#[test]
fn an_expired_item_is_purged_with_its_blob_and_leaves_no_trace_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let identity = DeviceIdentity::generate();
    let (ed25519_seed, x25519_secret) = identity.to_secret_bytes();
    let attachment;
    let id;
    {
        let mut engine = Engine::new_genesis_with_storage(identity, dir.path(), TEST_STORAGE_KEY).unwrap();
        attachment = engine
            .store_attachment("a.txt", "text/plain", b"burn me", None)
            .unwrap();
        let burning = engine
            .add_item_expiring(
                now(),
                "secret plans",
                vec![attachment.clone()],
                None,
                Some(now() + 1_000),
            )
            .unwrap();
        id = item_id_of(&burning);
        engine.add_item(now(), "stays", Vec::new(), None).unwrap();

        assert!(engine.purge_expired(now() + 999).is_empty());
        assert_eq!(search(&engine, "secret").len(), 1);

        let purged = engine.purge_expired(now() + 1_000);
        assert_eq!(purged.len(), 1);
        assert_eq!(purged[0].item_id, id);
        assert!(engine.get_item(&id).is_none());
        assert!(search(&engine, "secret").is_empty());
        assert!(!engine.has_blob(&attachment.blob_id));
        assert_eq!(search(&engine, "stays").len(), 1);
    }
    let reopened = Engine::open(
        DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret),
        dir.path(),
        TEST_STORAGE_KEY,
    )
    .unwrap();
    assert!(reopened.get_item(&id).is_none());
    assert_eq!(search(&reopened, "stays").len(), 1);
}

#[test]
fn an_expired_item_from_a_peer_is_dropped_and_cannot_come_back() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let op = a
        .add_item_expiring(now(), "fleeting", Vec::new(), None, Some(now() + 1_000))
        .unwrap();
    let id = item_id_of(&op);

    // A device that was offline past the expiry receives the add.
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    b.apply_remote_item_op(now() + 5_000, op.clone());
    assert!(b.get_item(&id).is_none());

    // So does an edit that carries the expiry along.
    let edit = a.edit_item(now() + 10, id, "fleeting, edited").unwrap();
    b.apply_remote_item_op(now() + 5_000, edit);
    assert!(b.get_item(&id).is_none());

    // And after a purge, a replay of the original add stays out.
    a.purge_expired(now() + 1_000);
    a.apply_remote_item_op(now() + 1_001, op);
    assert!(a.get_item(&id).is_none());
}

#[test]
fn editing_keeps_the_expiry() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let op = a
        .add_item_expiring(now(), "draft", Vec::new(), None, Some(now() + 60_000))
        .unwrap();
    let id = item_id_of(&op);
    a.edit_item(now() + 1, id, "final").unwrap();
    assert_eq!(a.get_item(&id).unwrap().expires_at, Some(now() + 60_000));
}

#[test]
fn remote_item_ops_are_reported_once_each() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    let group = new_item_id();

    let first = a.add_item(now(), "first", Vec::new(), Some(group)).unwrap();
    let second = a.add_item(now(), "second", Vec::new(), Some(group)).unwrap();
    let edit = a.edit_item(now(), item_id_of(&first), "first, edited").unwrap();
    for op in [first.clone(), second.clone(), edit] {
        b.apply_remote_item_op(now(), op);
    }
    assert_eq!(b.take_remote_changes(), vec![item_id_of(&first), item_id_of(&second)]);
    assert!(b.take_remote_changes().is_empty());

    // A name changes how every member shows.
    b.apply_remote_item_op(now(), a.name_group(now(), group, "Trip"));
    let mut named = b.take_remote_changes();
    named.sort();
    let mut members = vec![item_id_of(&first), item_id_of(&second)];
    members.sort();
    assert_eq!(named, members);

    // Local ops aren't remote changes.
    b.add_item(now(), "local", Vec::new(), None).unwrap();
    assert!(b.take_remote_changes().is_empty());
}

#[test]
fn remote_membership_changes_are_reported_once_each() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_unpaired(DeviceIdentity::generate());
    let response = a.accept_pair_request(&b.pair_request(now()).join).unwrap();
    b.apply_pair_response(&response).unwrap();
    let c = Engine::new_unpaired(DeviceIdentity::generate());
    a.accept_pair_request(&c.pair_request(now()).join).unwrap();
    // Pairing is local, not a remote change.
    assert!(b.take_membership_changes().is_empty());

    let join = LogEntry::Membership(c.own_join_op());
    deliver(&a, &mut b, &join).unwrap();
    deliver(&a, &mut b, &join).unwrap();
    assert_eq!(
        b.take_membership_changes(),
        vec![MembershipChange::Joined(c.device_id())]
    );

    // The rotation reaches B on the control channel, since it's sealed for the new epoch.
    let (leave, rotate) = a.remove_device(c.device_id()).unwrap();
    let envelope = a
        .seal_for_control(now(), b.device_id(), &LogEntry::EpochRotate(rotate.clone()))
        .unwrap();
    b.open_from_control(now(), &envelope).unwrap();
    deliver(&a, &mut b, &LogEntry::Membership(leave)).unwrap();
    assert_eq!(
        b.take_membership_changes(),
        // The rotation carries the removal, which is applied first.
        vec![
            MembershipChange::Left(c.device_id()),
            MembershipChange::Epoch(rotate.epoch)
        ]
    );
    assert!(b.take_membership_changes().is_empty());
}

#[test]
fn a_replayed_membership_history_applies_without_changing_anything() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_unpaired(DeviceIdentity::generate());
    let response = a.accept_pair_request(&b.pair_request(now()).join).unwrap();
    b.apply_pair_response(&response).unwrap();
    let mut c = Engine::new_unpaired(DeviceIdentity::generate());
    let response = a.accept_pair_request(&c.pair_request(now()).join).unwrap();
    c.apply_pair_response(&response).unwrap();
    deliver(&a, &mut b, &LogEntry::Membership(c.own_join_op())).unwrap();
    let (leave, rotate) = a.remove_device(c.device_id()).unwrap();
    b.apply_epoch_rotation(&rotate).unwrap();
    deliver(&a, &mut b, &LogEntry::Membership(leave)).unwrap();
    b.take_membership_changes();

    // Over the control channel, as a catch-up sends it.
    for op in a.membership_history() {
        let envelope = a
            .seal_for_control(now(), b.device_id(), &LogEntry::Membership(op))
            .unwrap();
        b.open_from_control(now(), &envelope).unwrap();
    }
    assert_eq!(member_ids(&b), member_ids(&a));
    assert!(b.take_membership_changes().is_empty());
}

#[test]
fn a_member_that_missed_a_rotation_catches_up_unasked_and_keeps_the_old_epoch() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    let c = Engine::new_genesis(DeviceIdentity::generate());
    two_members_and_a_third(&mut a, &mut b, &c);
    let before = a.current_epoch().cloned();

    a.remove_device(c.device_id()).unwrap();
    assert_eq!(a.previous_epoch(), before.as_ref());
    assert_ne!(b.current_epoch(), a.current_epoch(), "B missed the rotation");

    let response = a.catchup_response_for(b.device_id()).unwrap();
    let envelope = a
        .seal_for_control(now(), b.device_id(), &LogEntry::EpochCatchupResponse(response))
        .unwrap();
    b.open_from_control(now(), &envelope).unwrap();
    assert_eq!(b.current_epoch(), a.current_epoch());
    assert_eq!(b.previous_epoch(), before.as_ref());
}

#[test]
fn a_removed_devices_late_transports_are_ignored() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    let mut c = Engine::new_genesis(DeviceIdentity::generate());
    two_members_and_a_third(&mut a, &mut b, &c);
    c.apply_membership_op(&a.own_join_op()).unwrap();
    let transports = stash_schema::Transports {
        lan: true,
        relay: stash_schema::RelayUse::None,
        updated_ms: 1,
    };
    let envelope = c
        .seal_for_control(now(), a.device_id(), &LogEntry::Transports(transports))
        .unwrap();

    a.remove_device(c.device_id()).unwrap();
    let _ = a.open_from_control(now(), &envelope);
    assert!(a.take_transports_changes().is_empty());
    assert_eq!(a.member_transports(&c.device_id()), None);
}

#[test]
fn the_previous_epoch_and_member_transports_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let identity = DeviceIdentity::generate();
    let (ed25519_seed, x25519_secret) = identity.to_secret_bytes();
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    let c = Engine::new_genesis(DeviceIdentity::generate());
    let lan_only = stash_schema::Transports {
        lan: true,
        relay: stash_schema::RelayUse::None,
        updated_ms: 2,
    };
    let previous = {
        let mut a = Engine::new_genesis_with_storage(identity, dir.path(), TEST_STORAGE_KEY).unwrap();
        two_members_and_a_third(&mut a, &mut b, &c);
        let previous = a.current_epoch().cloned();
        a.remove_device(c.device_id()).unwrap();
        let envelope = b
            .seal_for_control(now(), a.device_id(), &LogEntry::Transports(lan_only))
            .unwrap();
        a.open_from_control(now(), &envelope).unwrap();
        assert_eq!(a.take_transports_changes(), [b.device_id()]);

        // An older announcement, arriving late, changes nothing.
        let stale = stash_schema::Transports {
            relay: stash_schema::RelayUse::Polling,
            updated_ms: 1,
            ..lan_only
        };
        let envelope = b
            .seal_for_control(now(), a.device_id(), &LogEntry::Transports(stale))
            .unwrap();
        a.open_from_control(now(), &envelope).unwrap();
        assert!(a.take_transports_changes().is_empty());

        let stamped = a.stamp_own_transports(true, stash_schema::RelayUse::None, 1_000);
        assert_eq!(stamped.updated_ms, 1_000);
        previous
    };

    let same_identity = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);
    let mut reopened = Engine::open(same_identity, dir.path(), TEST_STORAGE_KEY).unwrap();
    assert_eq!(reopened.previous_epoch(), previous.as_ref());
    assert_eq!(reopened.member_transports(&b.device_id()), Some(lan_only));
    // Unchanged, it keeps its stamp.
    let stamped = reopened.stamp_own_transports(true, stash_schema::RelayUse::None, 2_000);
    assert_eq!(stamped.updated_ms, 1_000);
    // The clock went back, but a change still comes after the last.
    let stamped = reopened.stamp_own_transports(false, stash_schema::RelayUse::None, 500);
    assert_eq!(stamped.updated_ms, 1_001);
}

/// A device paired into `inviter`'s group.
fn joined(inviter: &mut Engine) -> Engine {
    let mut device = Engine::new_unpaired(DeviceIdentity::generate());
    let response = inviter.accept_pair_request(&device.pair_request(now()).join).unwrap();
    device.apply_pair_response(&response).unwrap();
    device
}

/// Everyone learns every join `source` has.
fn share_joins(source: &Engine, others: &mut [&mut Engine]) {
    for other in others {
        for op in source.membership_history() {
            let _ = other.apply_membership_op(&op);
        }
    }
}

#[test]
fn a_removed_device_cannot_move_a_member_that_missed_its_removal() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = joined(&mut a);
    let mut c = joined(&mut a);
    share_joins(&a, &mut [&mut b]);

    // B was offline for the removal and only gets the rotation's control copy.
    let (_leave, rotate) = a.remove_device(c.device_id()).unwrap();
    let copy = a
        .seal_for_control(now(), b.device_id(), &LogEntry::EpochRotate(rotate))
        .unwrap();
    b.open_from_control(now(), &copy).unwrap();
    assert!(!b.is_active_member(&c.device_id()), "the rotation brings the removal");

    // C, never told, rotates on its own and answers a catch-up.
    c.remove_device(a.device_id()).unwrap();
    let (_, forged) = c.remove_device([9u8; 32]).unwrap();
    let catchup = c.catchup_response_for(b.device_id()).unwrap();
    for entry in [LogEntry::EpochRotate(forged), LogEntry::EpochCatchupResponse(catchup)] {
        let envelope = c.seal_for_control(now(), b.device_id(), &entry).unwrap();
        assert!(b.open_from_control(now(), &envelope).is_err());
    }
    assert_eq!(b.current_epoch(), a.current_epoch());
}

#[test]
fn two_members_rotating_at_once_end_on_one_epoch_without_the_removed() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = joined(&mut a);
    let mut e = joined(&mut a);
    let c = joined(&mut a);
    let d = joined(&mut a);
    share_joins(&a, &mut [&mut b, &mut e]);

    let (_, rotate_a) = a.remove_device(c.device_id()).unwrap();
    let (_, rotate_b) = b.remove_device(d.device_id()).unwrap();
    assert_eq!(rotate_a.epoch, rotate_b.epoch);

    // Each gets the other's, E gets both, in a different order each.
    a.apply_epoch_rotation(&rotate_b).unwrap();
    b.apply_epoch_rotation(&rotate_a).unwrap();
    e.apply_epoch_rotation(&rotate_b).unwrap();
    e.apply_epoch_rotation(&rotate_a).unwrap();

    // Whichever secret won was wrapped for a removed device, so the lowest
    // member has rotated once more, and only that one.
    let mut follow_ups = Vec::new();
    for engine in [&mut a, &mut b, &mut e] {
        follow_ups.extend(engine.take_rotations());
    }
    assert_eq!(follow_ups.len(), 1);
    let follow_up = &follow_ups[0];
    assert_eq!(follow_up.epoch, rotate_a.epoch + 1);
    let mut wrapped: Vec<DeviceId> = follow_up.wraps.iter().map(|w| w.recipient).collect();
    wrapped.sort();
    let mut remaining = vec![a.device_id(), b.device_id(), e.device_id()];
    remaining.sort();
    assert_eq!(wrapped, remaining);

    for engine in [&mut a, &mut b, &mut e] {
        if engine.device_id() != follow_up.initiator {
            engine.apply_epoch_rotation(follow_up).unwrap();
        }
    }
    assert_eq!(a.current_epoch(), b.current_epoch());
    assert_eq!(a.current_epoch(), e.current_epoch());
    assert_eq!(a.current_epoch().unwrap().epoch, follow_up.epoch);
    for engine in [&mut a, &mut b, &mut e] {
        assert_eq!(member_ids(engine), remaining);
        assert!(engine.take_rotations().is_empty());
    }
}

#[test]
fn a_join_cannot_take_over_a_members_id() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let b = joined(&mut a);
    let evil = DeviceIdentity::generate();
    let device = DevicePublicIdentity {
        device_id: b.device_id(),
        ed25519_public: evil.ed25519_public_bytes(),
        x25519_public: evil.x25519_public_bytes(),
    };
    let signature = evil.sign(&device.signing_bytes());

    assert!(
        a.apply_membership_op(&MembershipOp::Join { device, signature })
            .is_err()
    );
    assert_eq!(a.member_key(&b.device_id()), Some(b.public_identity().ed25519_public));
}

#[test]
fn no_device_id_is_sent_in_clear() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_unpaired(DeviceIdentity::generate());
    let response = a.accept_pair_request(&b.pair_request(now()).join).unwrap();
    b.apply_pair_response(&response).unwrap();
    let secret = b.pair_request(now()).secret;
    let code = stash_schema::PairCode { response, relay: None };
    let relayed = stash_crdt::seal_pair_code(&secret, &code).unwrap();
    let frame = stash_schema::RelayPairFrame {
        attempt: [1u8; 16],
        frame: stash_schema::PairFrame::Reveal {
            join: a.own_join_op(),
            nonce: [2u8; 32],
        },
    };
    let pair_frame = stash_crdt::seal_pair_frame(&secret, true, &frame).unwrap();

    let entry = LogEntry::Membership(a.own_join_op());
    let (_token, mailbox) = a.seal_for(b.device_id(), &entry).unwrap();
    let control = a.seal_for_control(now(), b.device_id(), &entry).unwrap();
    let sent = [
        stash_schema::version::encode(&mailbox),
        stash_schema::version::encode(&control),
        stash_schema::version::encode(&relayed),
        stash_schema::version::encode(&pair_frame),
    ];
    for id in [a.device_id(), b.device_id()] {
        for bytes in &sent {
            assert!(!bytes.windows(id.len()).any(|w| w == id));
        }
    }
    assert_eq!(b.open_from_mailbox(now(), &mailbox).unwrap().0, a.device_id());
    assert_eq!(b.open_from_control(now(), &control).unwrap().0, a.device_id());
}

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// #165: B's clock is a day ahead. A retimes B's edit when it arrives, so
/// A's later edit wins on both, also once B reopens its store.
#[test]
fn an_edit_from_a_far_future_clock_doesnt_beat_a_later_edit() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let b_identity = DeviceIdentity::generate();
    let (ed25519_seed, x25519_secret) = b_identity.to_secret_bytes();
    let mut a = engine_with_storage(&a_dir);
    let mut b = Engine::new_genesis_with_storage(b_identity, b_dir.path(), TEST_STORAGE_KEY).unwrap();
    let ahead = now() + DAY_MS;

    let added = a.add_item(now(), "first", Vec::new(), None).unwrap();
    let id = item_id_of(&added);
    b.apply_remote_item_op(ahead, added);
    let future = b.edit_item(ahead, id, "from the future").unwrap();
    assert!(b.take_retimes().is_empty(), "B's own edits look fine to B");

    a.apply_remote_item_op(now() + 1_000, future);
    let retimes = a.take_retimes();
    assert_eq!(retimes.len(), 1);
    assert_eq!(
        a.get_item(&id).unwrap().text,
        "from the future",
        "still the newest so far"
    );
    let later = a.edit_item(now() + 2_000, id, "later").unwrap();
    assert_eq!(a.get_item(&id).unwrap().text, "later");

    // B gets the later edit before the retime: it loses at first.
    b.apply_remote_item_op(ahead + 2_000, later);
    assert_eq!(b.get_item(&id).unwrap().text, "from the future");
    for retime in retimes {
        b.apply_remote_item_op(ahead + 3_000, retime);
    }
    assert_eq!(b.get_item(&id).unwrap().text, "later");
    assert!(b.take_retimes().is_empty());

    drop(b);
    let b_identity = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);
    let reopened = Engine::open(b_identity, b_dir.path(), TEST_STORAGE_KEY).unwrap();
    assert_eq!(reopened.get_item(&id).unwrap().text, "later");
}

#[test]
fn an_edit_within_the_drift_bound_isnt_retimed() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    let added = b
        .add_item(
            now() + stash_crdt::hlc::MAX_DRIFT_MS / 2,
            "a bit ahead",
            Vec::new(),
            None,
        )
        .unwrap();
    a.apply_remote_item_op(now(), added);
    assert!(a.take_retimes().is_empty());
}

/// An earlier edit from ahead moved A's clock up to the drift bound; the
/// next one is still retimed to A's wall clock, so C's edit made after it wins.
#[test]
fn a_retime_uses_the_wall_clock_even_after_the_clock_was_pulled_ahead() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    let mut c = Engine::new_genesis(DeviceIdentity::generate());
    let ahead = now() + DAY_MS;

    let unrelated = b.add_item(ahead, "unrelated, from ahead", Vec::new(), None).unwrap();
    a.apply_remote_item_op(now(), unrelated);

    let added = c.add_item(now(), "first", Vec::new(), None).unwrap();
    let id = item_id_of(&added);
    a.apply_remote_item_op(now(), added.clone());
    b.apply_remote_item_op(ahead, added);
    let future = b.edit_item(ahead + 1, id, "from the future").unwrap();
    a.apply_remote_item_op(now() + 10, future);

    let later = c.edit_item(now() + 1_000, id, "later").unwrap();
    a.apply_remote_item_op(now() + 1_000, later);
    assert_eq!(a.get_item(&id).unwrap().text, "later");
}

/// Without a store the engine keeps versions in memory, so a late retime
/// picks the same version as with one.
#[test]
fn a_late_retime_picks_the_later_edit_without_a_store_too() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    let ahead = now() + DAY_MS;

    let added = a.add_item(now(), "first", Vec::new(), None).unwrap();
    let id = item_id_of(&added);
    b.apply_remote_item_op(ahead, added);
    let future = b.edit_item(ahead, id, "from the future").unwrap();
    a.apply_remote_item_op(now() + 1_000, future);
    let retimes = a.take_retimes();
    let later = a.edit_item(now() + 2_000, id, "later").unwrap();

    b.apply_remote_item_op(ahead + 2_000, later);
    assert_eq!(b.get_item(&id).unwrap().text, "from the future");
    for retime in retimes {
        b.apply_remote_item_op(ahead + 3_000, retime);
    }
    assert_eq!(b.get_item(&id).unwrap().text, "later");
}
