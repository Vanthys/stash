use super::*;

#[test]
fn membership_op_join_roundtrips() {
    let op = MembershipOp::Join {
        device: DevicePublicIdentity {
            device_id: [1u8; 32],
            ed25519_public: [2u8; 32],
            x25519_public: [3u8; 32],
        },
        signature: [4u8; 64],
    };
    let bytes = wire::encode(&op).unwrap();
    assert_eq!(wire::decode::<MembershipOp>(&bytes).unwrap(), op);
}

#[test]
fn epoch_rotate_roundtrips() {
    let rotate = EpochRotate {
        epoch: 2,
        initiator: [1u8; 32],
        leaves: vec![MembershipOp::Leave {
            device_id: [2u8; 32],
            removed_by: [1u8; 32],
            signature: [6u8; 64],
        }],
        wraps: vec![EpochWrap {
            recipient: [3u8; 32],
            nonce: [4u8; 12],
            ciphertext: b"wrapped secret".to_vec(),
        }],
        signature: [5u8; 64],
    };
    let bytes = wire::encode(&rotate).unwrap();
    assert_eq!(wire::decode::<EpochRotate>(&bytes).unwrap(), rotate);
}

#[test]
fn wire_envelope_and_signed_entry_roundtrip() {
    let envelope = WireEnvelope {
        mailbox_token: [1u8; 32],
        epoch: 3,
        nonce: [3u8; 12],
        ciphertext: b"sealed log entry".to_vec(),
    };
    let bytes = wire::encode(&envelope).unwrap();
    assert_eq!(wire::decode::<WireEnvelope>(&bytes).unwrap(), envelope);

    let signed = SignedEntry {
        sender_id: [2u8; 32],
        entry: b"log entry".to_vec(),
        signature: [6u8; 64],
    };
    let bytes = wire::encode(&signed).unwrap();
    assert_eq!(wire::decode::<SignedEntry>(&bytes).unwrap(), signed);
}

#[test]
fn signed_entry_signing_bytes_bind_the_mailbox_and_epoch() {
    let base = signed_entry_signing_bytes(&[1u8; 32], 3, &[2u8; 32], b"entry");
    assert_ne!(base, signed_entry_signing_bytes(&[9u8; 32], 3, &[2u8; 32], b"entry"));
    assert_ne!(base, signed_entry_signing_bytes(&[1u8; 32], 4, &[2u8; 32], b"entry"));
}

#[test]
fn log_entry_wraps_each_variant() {
    for entry in [
        LogEntry::BlobWanted([1u8; 32]),
        LogEntry::Digest(Digest {
            epoch: 5,
            membership: [1u8; 32],
            group_names: [2u8; 32],
            buckets: vec![(7, [3u8; 32])],
        }),
        LogEntry::IdList(IdList {
            bucket: 7,
            after: None,
            to: Some([4u8; 16]),
            entries: vec![
                IdEntry {
                    item_id: [3u8; 16],
                    modified_at: Some(9),
                },
                IdEntry {
                    item_id: [4u8; 16],
                    modified_at: None,
                },
            ],
            answer: true,
        }),
        LogEntry::ItemsWanted(vec![[3u8; 16]]),
    ] {
        let bytes = wire::encode(&entry).unwrap();
        assert_eq!(wire::decode::<LogEntry>(&bytes).unwrap(), entry);
    }
}

#[test]
fn pair_response_roundtrips_and_signing_bytes_are_stable() {
    let response = PairResponse {
        sender_join: MembershipOp::Join {
            device: DevicePublicIdentity {
                device_id: [1u8; 32],
                ed25519_public: [2u8; 32],
                x25519_public: [3u8; 32],
            },
            signature: [4u8; 64],
        },
        members: vec![MembershipOp::Leave {
            device_id: [8u8; 32],
            removed_by: [1u8; 32],
            signature: [9u8; 64],
        }],
        epoch: 1,
        wrap: EpochWrap {
            recipient: [5u8; 32],
            nonce: [6u8; 12],
            ciphertext: b"wrapped epoch secret".to_vec(),
        },
        signature: [7u8; 64],
    };
    let bytes = wire::encode(&response).unwrap();
    let decoded: PairResponse = wire::decode(&bytes).unwrap();
    assert_eq!(decoded, response);
    assert_eq!(decoded.signing_bytes(), response.signing_bytes());
}

#[test]
fn control_envelope_roundtrips() {
    let envelope = ControlEnvelope {
        control_token: [1u8; 32],
        nonce: [3u8; 12],
        ciphertext: b"pairwise-sealed log entry".to_vec(),
    };
    let bytes = wire::encode(&envelope).unwrap();
    assert_eq!(wire::decode::<ControlEnvelope>(&bytes).unwrap(), envelope);
}
