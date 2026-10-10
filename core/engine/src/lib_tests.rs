//! Unit tests for `Engine` (split out of lib.rs for readability — see
//! lib.rs's `#[path]` mod declaration).

use super::*;

fn now() -> u64 {
    1_700_000_000_000
}

/// Local storage encryption key for tests — real code sources this from
/// wherever it keeps other local secrets (see `attach_storage`'s doc); tests
/// just need *a* fixed key, since the point being tested is never the key
/// itself (that's `stash_storage`'s job).
const TEST_STORAGE_KEY: StorageKey = [7u8; 32];

#[test]
fn two_devices_converge_on_concurrently_added_items() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let mut b = Engine::new_genesis(DeviceIdentity::generate());
    // Model them as one shared group: B adopts A's membership+epoch view
    // (in reality this happens via PAIR_REQUEST/RESPONSE).
    b.apply_membership_op(&a.own_join_op()).unwrap();
    a.apply_membership_op(&b.own_join_op()).unwrap();

    let op_from_a = a.add_item(now(), "text/plain", b"from A".to_vec());
    let op_from_b = b.add_item(now(), "text/plain", b"from B".to_vec());

    // Exchange ops (LAN or mailbox — doesn't matter here).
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
    // Give C A's epoch directly (again, pairing normally does this).
    c.epoch = a.current_epoch().cloned();

    let (leave, rotate) = a.remove_device(c.device_id(), 2).unwrap();
    c.apply_membership_op(&leave).unwrap();

    let outcome = c.apply_epoch_rotation(&rotate).unwrap();
    assert!(matches!(outcome, RotationOutcome::Excluded));
}

/// The scenario the control channel exists for: D is offline the moment
/// A removes C and rotates. D never sees the regular (epoch-N+1-sealed,
/// epoch-N+1-addressed) broadcast — it's neither reachable nor
/// decryptable to a device still on epoch N. But A *also* sends the
/// same `EpochRotate` to D's stable control token, and D — polling that
/// address whenever it eventually comes back, regardless of how stale
/// it was — recovers the new epoch from it, no re-pairing needed.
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

    // D goes offline right here — everything below happens without it.
    let (leave, rotate) = a.remove_device(c.device_id(), 2).unwrap();
    let _ = leave;

    // The regular delivery: sealed under epoch 2, addressed to D's
    // epoch-2 mailbox token — D (still on epoch 1) could neither find
    // nor decrypt this even if it were online to try.
    let (_regular_token, regular_envelope) = a.seal_for(d.device_id(), &LogEntry::EpochRotate(rotate.clone())).unwrap();
    assert!(
        d.open_from_mailbox(now(), &regular_envelope).is_err(),
        "a stale device cannot open a mailbox envelope sealed under an epoch it doesn't have"
    );

    // The control-channel breadcrumb: addressed to D's *stable* token,
    // sealed pairwise — reachable and decryptable regardless of epoch.
    let control_envelope = a.seal_for_control(d.device_id(), &LogEntry::EpochRotate(rotate)).unwrap();
    assert_eq!(control_envelope.control_token, d.own_control_token());

    // D "comes back online" and polls its own (always-computable)
    // control token, finding the breadcrumb waiting.
    let event = d.open_from_control(now(), &control_envelope).unwrap();
    assert!(matches!(event, InboundEvent::EpochRotationApplied(RotationOutcome::Included(_))));
    assert_eq!(d.current_epoch(), a.current_epoch());
}

/// The real pairing flow end to end — no `.epoch = ...` shortcut. A new,
/// unpaired device joins an existing single-device stash, and the two
/// then converge on an item exactly as if they'd been paired for ages
/// (proving pairing doesn't just produce matching keys in isolation —
/// what it produces actually plugs into the rest of `Engine`).
#[test]
fn pairing_then_item_sync_converges_two_engines() {
    let mut existing = Engine::new_genesis(DeviceIdentity::generate());
    let mut new_device = Engine::new_unpaired(DeviceIdentity::generate());
    assert!(new_device.current_epoch().is_none());

    let request = new_device.pair_request();
    let response = existing.accept_pair_request(&request).unwrap();
    new_device.apply_pair_response(&response).unwrap();

    assert_eq!(new_device.current_epoch(), existing.current_epoch());
    assert!(existing.is_active_member(&new_device.device_id()));
    assert!(new_device.is_active_member(&existing.device_id()));

    // Prove it's not just matching keys: a real sealed item roundtrips.
    let op = existing.add_item(now(), "text/plain", b"paired for real".to_vec());
    let item_id = item_id_of(&op);
    let (_token, envelope) = existing.seal_for(new_device.device_id(), &LogEntry::Item(op)).unwrap();
    new_device.open_from_mailbox(now(), &envelope).unwrap();

    assert_eq!(new_device.get_item(&item_id).unwrap().inline_payload, b"paired for real");
}

#[test]
fn a_freshly_paired_device_is_heard_from_once_it_announces_itself() {
    let mut existing = Engine::new_genesis(DeviceIdentity::generate());
    let mut new_device = Engine::new_unpaired(DeviceIdentity::generate());
    let response = existing.accept_pair_request(&new_device.pair_request()).unwrap();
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
    // `accept_pair_request` only updates the accepting device's own
    // membership; propagating to a third device happens through the
    // normal sync path (broadcast/seal_for_all_members), same as any
    // other MembershipOp — this just confirms that plumbing sees it.
    let mut existing = Engine::new_genesis(DeviceIdentity::generate());
    let mut third = Engine::new_genesis(DeviceIdentity::generate());
    existing.apply_membership_op(&third.own_join_op()).unwrap();
    third.apply_membership_op(&existing.own_join_op()).unwrap();
    third.epoch = existing.current_epoch().cloned();

    let new_device = Engine::new_unpaired(DeviceIdentity::generate());
    let request = new_device.pair_request();
    existing.accept_pair_request(&request).unwrap();

    // `existing`'s membership now has three devices (itself, third, and
    // the newly-paired one), so seal_for_all_members targets both peers
    // — self-exclusion, not "just the one this test cares about".
    let sealed = existing.seal_for_all_members(&LogEntry::Membership(request)).unwrap();
    assert_eq!(sealed.len(), 2, "every other member gets notified, including the new device itself");
    let third_token = existing.current_epoch().unwrap().mailbox_token(&third.device_id());
    let (_token, envelope) = sealed
        .iter()
        .find(|(token, _)| *token == third_token)
        .expect("third's mailbox token must be among the recipients");
    third.open_from_mailbox(now(), envelope).unwrap();

    assert!(third.is_active_member(&new_device.device_id()));
}

#[test]
fn edit_then_remove_then_late_edit_stays_removed() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let op = a.add_item(now(), "text/plain", b"v1".to_vec());
    let id = match &op {
        ItemOp::Add(item) => item.item_id,
        _ => unreachable!(),
    };

    a.edit_item(now() + 1, id, b"v2".to_vec()).unwrap();
    assert_eq!(a.get_item(&id).unwrap().inline_payload, b"v2");

    let remove_op = a.remove_item(now() + 2, id);
    assert!(a.get_item(&id).is_none());

    // A stray late-arriving edit for the same id must not resurrect it.
    a.apply_remote_item_op(
        now() + 3,
        ItemOp::Add(StashItem {
            item_id: id,
            created_at: op_created_at(&op),
            modified_at: 0, // even an "earliest possible" timestamp
            content_type: "text/plain".to_string(),
            inline_payload: b"resurrected?".to_vec(),
            attachment: None,
        }),
    );
    assert!(a.get_item(&id).is_none());
    let _ = remove_op;
}

fn op_created_at(op: &ItemOp) -> stash_schema::HlcTimestamp {
    match op {
        ItemOp::Add(item) => item.created_at,
        ItemOp::Remove { tombstone_at, .. } => *tombstone_at,
    }
}

#[test]
fn item_log_survives_a_real_restart() {
    let dir = tempfile::tempdir().unwrap();
    let identity = DeviceIdentity::generate();
    let (ed25519_seed, x25519_secret) = identity.to_secret_bytes();

    let id = {
        let mut engine = Engine::new_genesis_with_storage(identity, dir.path(), TEST_STORAGE_KEY).unwrap();
        let op = engine.add_item(now(), "text/plain", b"survives restart".to_vec());
        engine.edit_item(now() + 1, item_id_of(&op), b"edited before restart".to_vec());
        item_id_of(&op)
        // `engine` (and its open SQLite connections) drops here.
    };

    // Reconstructing the *same* identity (as a real app would, loading
    // its private keys back from wherever it keeps them) rather than a
    // fresh one — this is now the realistic restart scenario, not a
    // workaround for a persistence gap.
    let same_identity = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);
    let reopened = Engine::open(same_identity, dir.path(), TEST_STORAGE_KEY).unwrap();
    assert_eq!(
        reopened.get_item(&id).unwrap().inline_payload,
        b"edited before restart"
    );
}

/// Membership and epoch now survive restart too, not just the item log —
/// a device paired into a group, rebooted, and still finds itself a
/// genuine member with the right epoch, no re-pairing needed.
#[test]
fn membership_and_epoch_survive_a_real_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut existing = Engine::new_genesis(DeviceIdentity::generate());

    let new_identity = DeviceIdentity::generate();
    let (ed25519_seed, x25519_secret) = new_identity.to_secret_bytes();
    let new_device_id = new_identity.device_id();

    {
        let mut new_device = Engine::new_unpaired_with_storage(new_identity, dir.path(), TEST_STORAGE_KEY).unwrap();
        let request = new_device.pair_request();
        let response = existing.accept_pair_request(&request).unwrap();
        new_device.apply_pair_response(&response).unwrap();
        assert_eq!(new_device.current_epoch(), existing.current_epoch());
        // `new_device` (and its open SQLite connections) drops here.
    }

    let same_identity = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);
    let mut reopened = Engine::open(same_identity, dir.path(), TEST_STORAGE_KEY).unwrap();

    assert_eq!(reopened.device_id(), new_device_id);
    assert_eq!(reopened.current_epoch(), existing.current_epoch());
    assert!(reopened.is_active_member(&existing.device_id()));

    // Not just matching state — prove the reopened engine can still
    // actually participate: a real sealed item from `existing` opens.
    let op = existing.add_item(now(), "text/plain", b"after your reboot".to_vec());
    let item_id = item_id_of(&op);
    let (_token, envelope) = existing.seal_for(reopened.device_id(), &LogEntry::Item(op)).unwrap();
    reopened.open_from_mailbox(now(), &envelope).unwrap();
    assert_eq!(reopened.get_item(&item_id).unwrap().inline_payload, b"after your reboot");
}

fn item_id_of(op: &ItemOp) -> ItemId {
    match op {
        ItemOp::Add(item) => item.item_id,
        ItemOp::Remove { item_id, .. } => *item_id,
    }
}

#[test]
fn seal_for_all_members_excludes_self_and_targets_every_peer() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let b = Engine::new_genesis(DeviceIdentity::generate());
    let c = Engine::new_genesis(DeviceIdentity::generate());
    a.apply_membership_op(&b.own_join_op()).unwrap();
    a.apply_membership_op(&c.own_join_op()).unwrap();

    let op = a.add_item(now(), "text/plain", b"broadcast me".to_vec());
    let sealed = a.seal_for_all_members(&LogEntry::Item(op)).unwrap();

    assert_eq!(sealed.len(), 2, "one envelope per other member, none for self");
    let recipients: Vec<MailboxToken> = sealed.iter().map(|(token, _)| *token).collect();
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
    let event = b.open_from_mailbox(now(), &envelope).unwrap();
    assert!(matches!(event, InboundEvent::MembershipApplied));
    assert!(b.is_active_member(&c.device_id()));
}

#[test]
fn add_attachment_then_get_plaintext_roundtrips() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = Engine::new_genesis_with_storage(DeviceIdentity::generate(), dir.path(), TEST_STORAGE_KEY).unwrap();

    let op = engine
        .add_attachment(now(), "image/png", "image/png", b"fake png bytes")
        .unwrap();
    let id = item_id_of(&op);

    let item = engine.get_item(&id).unwrap();
    assert!(item.inline_payload.is_empty(), "attachment items carry no inline payload");
    let attachment = item.attachment.as_ref().unwrap();
    // AEAD adds a 16-byte Poly1305 tag, so ciphertext is always longer.
    assert_eq!(attachment.size_bytes, b"fake png bytes".len() as u64 + 16);

    let plaintext = engine.get_attachment_plaintext(&id).unwrap().unwrap();
    assert_eq!(plaintext, b"fake png bytes");
}

#[test]
fn add_attachment_without_storage_is_refused() {
    let mut engine = Engine::new_genesis(DeviceIdentity::generate());
    assert!(matches!(
        engine.add_attachment(now(), "image/png", "image/png", b"bytes"),
        Err(AttachmentError::NoBlobStore)
    ));
}

#[test]
fn attachment_from_a_peer_with_no_local_blob_yet_is_blob_missing() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = Engine::new_genesis_with_storage(DeviceIdentity::generate(), dir.path(), TEST_STORAGE_KEY).unwrap();

    // Simulate receiving a LOG_PUSH item referencing a blob this device
    // hasn't fetched over the mailbox/LAN transport yet.
    let id = new_item_id();
    let ts = 1; // arbitrary HLC value — irrelevant to what this test checks
    engine.apply_remote_item_op(
        now(),
        ItemOp::Add(StashItem {
            item_id: id,
            created_at: ts,
            modified_at: ts,
            content_type: "image/png".to_string(),
            inline_payload: Vec::new(),
            attachment: Some(AttachmentRef {
                blob_id: [9u8; 32],
                size_bytes: 100,
                blob_key: [1u8; 32],
                mime_type: "image/png".to_string(),
            }),
        }),
    );

    assert!(matches!(
        engine.get_attachment_plaintext(&id),
        Err(AttachmentError::BlobMissing)
    ));
}

fn search(engine: &Engine, text: &str) -> Vec<Vec<u8>> {
    let query = stash_search::Query {
        text: text.to_string(),
        ..Default::default()
    };
    engine
        .query_items(&query)
        .into_iter()
        .flat_map(|(_, items)| items.into_iter().map(|item| item.inline_payload.clone()))
        .collect()
}

#[test]
fn search_follows_local_and_remote_item_ops() {
    let mut a = Engine::new_genesis(DeviceIdentity::generate());
    let op = a.add_item(now(), "text/plain", b"rust sync notes".to_vec());
    let id = item_id_of(&op);
    assert_eq!(search(&a, "sync"), [b"rust sync notes".to_vec()]);

    a.edit_item(now() + 1, id, b"groceries".to_vec()).unwrap();
    assert!(search(&a, "sync").is_empty());
    assert_eq!(search(&a, "groc"), [b"groceries".to_vec()]);

    // A stale remote edit loses the LWW merge, so the index must not take it.
    a.apply_remote_item_op(
        now() + 2,
        ItemOp::Add(StashItem {
            modified_at: op_created_at(&op),
            inline_payload: b"stale remote".to_vec(),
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
        engine.add_item(now(), "text/plain", b"kept after restart".to_vec());
        let gone = engine.add_item(now(), "text/plain", b"removed before restart".to_vec());
        engine.remove_item(now() + 1, item_id_of(&gone));
    }
    let same_identity = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);
    let reopened = Engine::open(same_identity, dir.path(), TEST_STORAGE_KEY).unwrap();
    assert_eq!(search(&reopened, "restart"), [b"kept after restart".to_vec()]);
}
