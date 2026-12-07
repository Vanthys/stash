use super::*;

fn golden(value: &impl Serialize, expected_hex: &str) {
    let actual = hex::encode(&wire::encode(value).unwrap());
    assert_eq!(
        actual, expected_hex,
        "wire encoding changed: bump PROTOCOL_VERSION (now {PROTOCOL_VERSION}) and update this test"
    );
}

#[test]
fn protocol_version() {
    assert_eq!(
        PROTOCOL_VERSION, 6,
        "update the golden bytes below together with the version"
    );
}

#[test]
fn item_entry() {
    let entry = LogEntry::Item(ItemOp::Add(StashItem {
        item_id: [1u8; 16],
        created_at: 2,
        modified_at: 3,
        text: "hi".to_string(),
        attachments: vec![Attachment {
            name: "a.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 4,
            blob_id: [5u8; 32],
            blob_key: [6u8; 32],
            preview: Some(vec![7u8]),
        }],
        group_id: Some([8u8; 16]),
        expires_at: Some(9),
    }));
    golden(
        &entry,
        "00000101010101010101010101010101010102030268690105612e706e6709696d6167652f706e67040505050505050505050505050505050505050505050505050505050505050505060606060606060606060606060606060606060606060606060606060606060601010701080808080808080808080808080808080109",
    );
}

#[test]
fn pair_response() {
    let join = MembershipOp::Join {
        device: DevicePublicIdentity {
            device_id: [1u8; 32],
            ed25519_public: [2u8; 32],
            x25519_public: [3u8; 32],
        },
        signature: [4u8; 64],
    };
    let response = PairResponse {
        sender_join: join.clone(),
        members: vec![join],
        epoch: 5,
        wrap: EpochWrap {
            recipient: [6u8; 32],
            nonce: [7u8; 12],
            ciphertext: vec![8u8],
        },
        signature: [9u8; 64],
    };
    golden(
        &response,
        "0001010101010101010101010101010101010101010101010101010101010101010202020202020202020202020202020202020202020202020202020202020202030303030303030303030303030303030303030303030303030303030303030304040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404010001010101010101010101010101010101010101010101010101010101010101010202020202020202020202020202020202020202020202020202020202020202030303030303030303030303030303030303030303030303030303030303030304040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404040404050606060606060606060606060606060606060606060606060606060606060606070707070707070707070707010809090909090909090909090909090909090909090909090909090909090909090909090909090909090909090909090909090909090909090909090909090909",
    );
}

#[test]
fn group_name_entry() {
    let entry = LogEntry::Item(ItemOp::NameGroup {
        group_id: [1u8; 16],
        name: "trip".to_string(),
        named_at: 3,
    });
    golden(&entry, "000201010101010101010101010101010101047472697003");
}

#[test]
fn retime_entry() {
    let entry = LogEntry::Item(ItemOp::Retime {
        item_id: [1u8; 16],
        of: 3,
        at: 2,
    });
    golden(&entry, "0003010101010101010101010101010101010302");
}

#[test]
fn reconcile_entries() {
    golden(
        &LogEntry::BlobWanted([1u8; 32]),
        "050101010101010101010101010101010101010101010101010101010101010101",
    );
    golden(
        &LogEntry::Digest(Digest {
            epoch: 5,
            membership: [1u8; 32],
            group_names: [2u8; 32],
            buckets: vec![(7, [3u8; 32])],
        }),
        "06050101010101010101010101010101010101010101010101010101010101010101020202020202020202020202020202020202020202020202020202020202020201070303030303030303030303030303030303030303030303030303030303030303",
    );
    golden(
        &LogEntry::IdList(IdList {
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
        "070700010404040404040404040404040404040402030303030303030303030303030303030109040404040404040404040404040404040001",
    );
    golden(
        &LogEntry::ItemsWanted(vec![[3u8; 16]]),
        "080103030303030303030303030303030303",
    );
}

#[test]
fn direct_frames() {
    golden(
        &DirectFrame::BlobRequest([1u8; 32]),
        "020101010101010101010101010101010101010101010101010101010101010101",
    );
    golden(&DirectFrame::BlobEnd { found: true }, "0401");
    golden(
        &DirectFrame::Ack([2u8; 32]),
        "050202020202020202020202020202020202020202020202020202020202020202",
    );
}

#[test]
fn pair_frames() {
    golden(
        &PairFrame::Commit([1u8; 32]),
        "000101010101010101010101010101010101010101010101010101010101010101",
    );
    golden(&PairFrame::Confirm, "03");
    golden(&PairFrame::Cancel, "04");
    golden(&PairFrame::Done, "06");
    golden(&PairFrame::Busy, "07");
    golden(
        &PairRelay {
            url: "u".to_string(),
            passphrase: Some("p".to_string()),
        },
        "0175010170",
    );
    golden(
        &RelayPairFrame {
            attempt: [1u8; 16],
            frame: PairFrame::Confirm,
        },
        "0101010101010101010101010101010103",
    );
    golden(
        &SealedBytes {
            nonce: [1u8; 12],
            ciphertext: vec![2u8],
        },
        "0101010101010101010101010102",
    );
}

#[test]
fn wire_envelope() {
    let envelope = WireEnvelope {
        mailbox_token: [1u8; 32],
        epoch: 2,
        nonce: [4u8; 12],
        ciphertext: vec![5u8],
    };
    golden(
        &envelope,
        "0101010101010101010101010101010101010101010101010101010101010101020404040404040404040404040105",
    );
    let signed = SignedEntry {
        sender_id: [3u8; 32],
        entry: vec![5u8],
        signature: [6u8; 64],
    };
    golden(
        &signed,
        "0303030303030303030303030303030303030303030303030303030303030303010506060606060606060606060606060606060606060606060606060606060606060606060606060606060606060606060606060606060606060606060606060606",
    );
}
