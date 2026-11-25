//! Wire and item schema types, encoded with serde + postcard.
//! Plain data only; crypto lives in stash-crypto and protocol logic in stash-crdt.
//! See technical.md sections 2-3.

use serde::{Deserialize, Serialize};
use serde_big_array::BigArray;

/// Bumped on every breaking change to what devices send each other. Devices
/// only sync with equal versions. The relay carries these messages as opaque
/// bytes, so its own API is versioned separately. `golden_tests` fails when
/// an encoding changes, as a reminder.
pub const PROTOCOL_VERSION: u32 = 6;

pub type DeviceId = [u8; 32];

/// HMAC-derived blind mailbox address. The relay never learns the device id behind it.
pub type MailboxToken = [u8; 32];

/// Stable, epoch-independent device address derived from `device_id` alone,
/// so members with a stale epoch can still reach it. See `stash_crdt::control`.
pub type ControlToken = [u8; 32];

pub mod wire {
    use serde::{Serialize, de::DeserializeOwned};

    #[derive(Debug)]
    pub struct EncodeError(postcard::Error);

    #[derive(Debug)]
    pub struct DecodeError(postcard::Error);

    impl std::fmt::Display for EncodeError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "failed to encode for the wire: {}", self.0)
        }
    }
    impl std::fmt::Display for DecodeError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "failed to decode from the wire: {}", self.0)
        }
    }
    impl std::error::Error for EncodeError {}
    impl std::error::Error for DecodeError {}

    pub fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, EncodeError> {
        postcard::to_allocvec(value).map_err(EncodeError)
    }

    pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, DecodeError> {
        postcard::from_bytes(bytes).map_err(DecodeError)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::{ItemOp, StashItem};

        #[test]
        fn roundtrips_a_schema_type() {
            let item = StashItem {
                item_id: [1u8; 16],
                created_at: 100,
                modified_at: 100,
                text: "hello".to_string(),
                attachments: Vec::new(),
                group_id: None,
                expires_at: None,
            };
            let op = ItemOp::Add(item);
            let bytes = encode(&op).unwrap();
            assert_eq!(decode::<ItemOp>(&bytes).unwrap(), op);
        }

        #[test]
        fn truncated_bytes_fail_to_decode() {
            let bytes = encode(&ItemOp::Remove {
                item_id: [1u8; 16],
                tombstone_at: 100,
            })
            .unwrap();
            assert!(decode::<ItemOp>(&bytes[..bytes.len() - 1]).is_err());
        }
    }
}

/// Every payload that leaves a device starts with `PROTOCOL_VERSION` as four
/// big-endian bytes. A device on another version can't decode the rest, but it
/// can always read this, so it can say why instead of failing to decode.
pub mod version {
    use crate::PROTOCOL_VERSION;

    const PREFIX_LEN: usize = 4;

    /// Versions are small numbers. A larger prefix is arbitrary bytes, not another version.
    const MAX_VERSION: u32 = u16::MAX as u32;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum VersionError {
        /// Not even a version prefix. Not from a device of ours.
        Missing,
        Mismatch {
            ours: u32,
            theirs: u32,
        },
    }

    impl std::fmt::Display for VersionError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                VersionError::Missing => write!(f, "not a stash message"),
                VersionError::Mismatch { ours, theirs } => write!(
                    f,
                    "the other device speaks protocol version {theirs}, this one {ours}: update the older app"
                ),
            }
        }
    }

    impl std::error::Error for VersionError {}

    pub fn frame(payload: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(PREFIX_LEN + payload.len());
        bytes.extend_from_slice(&PROTOCOL_VERSION.to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    /// What came in, before the message itself is checked.
    pub enum Received<T> {
        Message(T),
        /// From a device on another protocol version.
        Incompatible(VersionError),
        /// Not a message of ours.
        Malformed,
    }

    /// `wire::encode`, framed with the protocol version.
    pub fn encode<T: serde::Serialize>(value: &T) -> Vec<u8> {
        frame(&crate::wire::encode(value).expect("a freshly built message always encodes"))
    }

    pub fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Received<T> {
        match unframe(bytes) {
            Ok(payload) => crate::wire::decode(payload).map_or(Received::Malformed, Received::Message),
            Err(e @ VersionError::Mismatch { .. }) => Received::Incompatible(e),
            Err(VersionError::Missing) => Received::Malformed,
        }
    }

    /// The payload, if the sender's version is ours.
    pub fn unframe(bytes: &[u8]) -> Result<&[u8], VersionError> {
        let (prefix, payload) = bytes.split_at_checked(PREFIX_LEN).ok_or(VersionError::Missing)?;
        let theirs = u32::from_be_bytes(prefix.try_into().expect("the prefix is four bytes"));
        if theirs > MAX_VERSION {
            Err(VersionError::Missing)
        } else if theirs == PROTOCOL_VERSION {
            Ok(payload)
        } else {
            Err(VersionError::Mismatch {
                ours: PROTOCOL_VERSION,
                theirs,
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn roundtrips_a_payload() {
            assert_eq!(unframe(&frame(b"hello")).unwrap(), b"hello");
            assert_eq!(unframe(&frame(b"")).unwrap(), b"");
        }

        #[test]
        fn another_version_is_reported_with_both_numbers() {
            let mut bytes = frame(b"hello");
            bytes[..4].copy_from_slice(&(PROTOCOL_VERSION + 1).to_be_bytes());
            assert_eq!(
                unframe(&bytes),
                Err(VersionError::Mismatch {
                    ours: PROTOCOL_VERSION,
                    theirs: PROTOCOL_VERSION + 1
                })
            );
        }

        #[test]
        fn arbitrary_bytes_are_not_taken_for_another_version() {
            assert_eq!(unframe(b"not a wire envelope"), Err(VersionError::Missing));
        }

        #[test]
        fn too_short_to_hold_a_version_is_missing() {
            assert_eq!(unframe(&[0, 0, 2]), Err(VersionError::Missing));
        }

        #[test]
        fn prefix_is_pinned() {
            // Changing this breaks reading the version of every older device.
            assert_eq!(frame(b"x"), [0, 0, 0, PROTOCOL_VERSION as u8, b'x']);
        }
    }
}

/// Lower-case hex, for byte arrays in URL paths.
pub mod hex {
    pub fn encode(bytes: &[u8]) -> String {
        use std::fmt::Write;
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            write!(s, "{b:02x}").expect("writing to a String never fails");
        }
        s
    }

    pub fn decode(s: &str) -> Option<Vec<u8>> {
        if !s.len().is_multiple_of(2) {
            return None;
        }
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
            .collect()
    }
}

/// Batches opaque payloads as 4-byte big-endian length + bytes.
pub mod framing {
    pub fn encode_frames(frames: &[Vec<u8>]) -> Vec<u8> {
        let mut buf = Vec::new();
        for frame in frames {
            buf.extend_from_slice(&(frame.len() as u32).to_be_bytes());
            buf.extend_from_slice(frame);
        }
        buf
    }

    pub fn decode_frames(mut bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        while !bytes.is_empty() {
            if bytes.len() < 4 {
                return None;
            }
            let (len_bytes, rest) = bytes.split_at(4);
            let len = u32::from_be_bytes(len_bytes.try_into().unwrap()) as usize;
            if rest.len() < len {
                return None;
            }
            let (frame, rest) = rest.split_at(len);
            frames.push(frame.to_vec());
            bytes = rest;
        }
        Some(frames)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn roundtrip_empty_and_multiple_frames() {
            let frames: Vec<Vec<u8>> = vec![];
            assert_eq!(decode_frames(&encode_frames(&frames)).unwrap(), frames);

            let frames = vec![b"hello".to_vec(), Vec::new(), b"world!!".to_vec()];
            assert_eq!(decode_frames(&encode_frames(&frames)).unwrap(), frames);
        }

        #[test]
        fn truncated_input_is_rejected() {
            let frames = vec![b"hello".to_vec()];
            let mut encoded = encode_frames(&frames);
            encoded.truncate(encoded.len() - 1);
            assert!(decode_frames(&encoded).is_none());
        }
    }
}

/// UUID v7 bytes.
pub type ItemId = [u8; 16];

/// Packed HLC: `physical_ms:48 | logical:12 | device_id_low_bits:4`.
/// Compared as a plain integer. See `stash_crdt::hlc`.
pub type HlcTimestamp = u64;

/// Text longer than this is stored as an attachment instead.
pub const MAX_INLINE_TEXT: usize = 64 * 1024;

/// Shared by items shown and handled together. See `StashItem::group_id`.
pub type GroupId = [u8; 16];

/// BLAKE3 of an attachment's ciphertext.
pub type BlobId = [u8; 32];

/// Optional text plus any number of attachments, like an email. The kind
/// (note, link, files) is derived, see `stash_search::classify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashItem {
    pub item_id: ItemId,
    pub created_at: HlcTimestamp,
    pub modified_at: HlcTimestamp,
    /// At most `MAX_INLINE_TEXT` bytes. The only field an edit changes.
    pub text: String,
    /// Fixed once the item is sent.
    pub attachments: Vec<Attachment>,
    /// Items with the same id form one group. There is no group record.
    pub group_id: Option<GroupId>,
    /// Wall-clock ms after which every device drops the item. Fixed once sent,
    /// so an edit can't change or undo it. Best effort, see technical.md section 3.
    pub expires_at: Option<u64>,
}

impl StashItem {
    pub fn is_expired(&self, now_ms: u64) -> bool {
        self.expires_at.is_some_and(|at| at <= now_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    /// The original file name.
    pub name: String,
    pub mime_type: String,
    /// Plaintext size.
    pub size_bytes: u64,
    /// Content address of the ciphertext, so the relay can't match identical plaintexts.
    pub blob_id: BlobId,
    /// Travels only inside the encrypted item log.
    pub blob_key: [u8; 32],
    /// ThumbHash of an image or video, shown until the real thumbnail exists.
    pub preview: Option<Vec<u8>>,
}

/// Item log mutation. `Add` with an existing `item_id` and newer `modified_at` is an edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemOp {
    Add(StashItem),
    /// Shared tombstone, not a local deletion.
    Remove {
        item_id: ItemId,
        tombstone_at: HlcTimestamp,
    },
    /// Names a group, last write wins. An empty name clears it. Needs no member to exist.
    NameGroup {
        group_id: GroupId,
        name: String,
        named_at: HlcTimestamp,
    },
    /// The version of `item_id` stamped `of` counts as stamped `at`: a member
    /// got it while `of` was too far ahead of its clock. Each version counts
    /// as its earliest `at`, so a device with a far-future clock can't win
    /// every edit (technical.md section 5).
    Retime {
        item_id: ItemId,
        of: HlcTimestamp,
        at: HlcTimestamp,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePublicIdentity {
    pub device_id: DeviceId,
    pub ed25519_public: [u8; 32],
    pub x25519_public: [u8; 32],
}

/// Membership change. A removal is final. See technical.md section 9.1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MembershipOp {
    /// Self-signed by `device` as proof of possession. Admission is gated by pairing, not here.
    Join {
        device: DevicePublicIdentity,
        #[serde(with = "BigArray")]
        signature: [u8; 64],
    },
    /// Signed by `removed_by`, which must be an active member at apply time.
    Leave {
        device_id: DeviceId,
        removed_by: DeviceId,
        #[serde(with = "BigArray")]
        signature: [u8; 64],
    },
}

impl DevicePublicIdentity {
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(3 * 32);
        buf.extend_from_slice(b"stash-membership-join");
        buf.extend_from_slice(&self.device_id);
        buf.extend_from_slice(&self.ed25519_public);
        buf.extend_from_slice(&self.x25519_public);
        buf
    }
}

pub fn leave_signing_bytes(device_id: &DeviceId, removed_by: &DeviceId) -> Vec<u8> {
    let mut buf = Vec::with_capacity(b"stash-membership-leave".len() + 64);
    buf.extend_from_slice(b"stash-membership-leave");
    buf.extend_from_slice(device_id);
    buf.extend_from_slice(removed_by);
    buf
}

/// Epoch secret wrapped for one recipient device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochWrap {
    pub recipient: DeviceId,
    pub nonce: [u8; 12],
    pub ciphertext: Vec<u8>,
}

/// New epoch secret after a removal, wrapped for each remaining device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochRotate {
    pub epoch: u64,
    pub initiator: DeviceId,
    /// Every removal the initiator knows, in the order it applied them. A
    /// receiver applies them before anything else, so a device this epoch
    /// shuts out can't reach a member that hasn't heard of its removal yet.
    pub leaves: Vec<MembershipOp>,
    pub wraps: Vec<EpochWrap>,
    #[serde(with = "BigArray")]
    pub signature: [u8; 64],
}

impl EpochRotate {
    /// Variable-length fields are length-prefixed so the encoding is unambiguous.
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"stash-epoch-rotate");
        buf.extend_from_slice(&self.epoch.to_be_bytes());
        buf.extend_from_slice(&self.initiator);
        let leaves = wire::encode(&self.leaves).unwrap_or_default();
        buf.extend_from_slice(&(leaves.len() as u32).to_be_bytes());
        buf.extend_from_slice(&leaves);
        buf.extend_from_slice(&(self.wraps.len() as u32).to_be_bytes());
        for wrap in &self.wraps {
            buf.extend_from_slice(&wrap.recipient);
            buf.extend_from_slice(&wrap.nonce);
            buf.extend_from_slice(&(wrap.ciphertext.len() as u32).to_be_bytes());
            buf.extend_from_slice(&wrap.ciphertext);
        }
        buf
    }
}

/// The current epoch secret, wrapped for a member that missed a rotation.
/// Sent unasked, to a member whose `Digest` shows an older epoch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochCatchupResponse {
    pub epoch: u64,
    pub wrap: EpochWrap,
}

/// What a new device shows to join: its self-signed `MembershipOp::Join`, a
/// secret that addresses and encrypts the exchange that follows, and when it
/// was made, so an old code stops working.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRequest {
    pub join: MembershipOp,
    pub secret: [u8; 32],
    /// Wall-clock ms.
    pub created_at: u64,
}

/// Pairing reply, carried out-of-band (QR, NFC). Trust comes from that channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResponse {
    pub sender_join: MembershipOp,
    /// The sender's membership history, so the new device knows every member,
    /// not just the sender. Each op carries its own signature.
    pub members: Vec<MembershipOp>,
    pub epoch: u64,
    pub wrap: EpochWrap,
    #[serde(with = "BigArray")]
    pub signature: [u8; 64],
}

impl PairResponse {
    /// `sender_join` and `members` are length-prefixed via their wire encoding so the encoding is unambiguous.
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"stash-pair-response");
        for encoded in [wire::encode(&self.sender_join), wire::encode(&self.members)] {
            let bytes = encoded.unwrap_or_default();
            buf.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
            buf.extend_from_slice(&bytes);
        }
        buf.extend_from_slice(&self.epoch.to_be_bytes());
        buf.extend_from_slice(&self.wrap.recipient);
        buf.extend_from_slice(&self.wrap.nonce);
        buf.extend_from_slice(&(self.wrap.ciphertext.len() as u32).to_be_bytes());
        buf.extend_from_slice(&self.wrap.ciphertext);
        buf
    }
}

/// How a device reads its relay mailbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RelayUse {
    None,
    /// Set up, but only read when the user syncs by hand.
    Configured,
    Polling,
}

/// Where a device looks for changes, so peers don't send them where it never
/// looks. Signed by the envelope it travels in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transports {
    pub lan: bool,
    pub relay: RelayUse,
    /// The sender's clock. Only a newer one replaces what a peer knows.
    pub updated_ms: u64,
}

impl Transports {
    pub fn reads_relay(&self) -> bool {
        self.relay == RelayUse::Polling
    }
}

/// What a device holds, as hashes, so a member can tell whether it holds the
/// same without either sending it all. Sent now and then to every member,
/// on the control channel, so it also reaches one on another epoch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Digest {
    /// 0 with none.
    pub epoch: u64,
    /// Over the membership history.
    pub membership: [u8; 32],
    pub group_names: [u8; 32],
    /// A hash over the items and removals of each 30 days that has any, by
    /// when the item was made, in order. See `stash_crdt::reconcile`.
    pub buckets: Vec<(u32, [u8; 32])>,
}

/// An item at a version, or its removal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdEntry {
    pub item_id: ItemId,
    /// `None` for a removed item.
    pub modified_at: Option<HlcTimestamp>,
}

/// Everything the sender holds in a bucket, between two ids. The receiver
/// asks for what it lacks with `ItemsWanted`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdList {
    pub bucket: u32,
    /// The list covers the ids after this one. `None` is from the start.
    pub after: Option<ItemId>,
    /// Up to and including this one. `None` is to the end.
    pub to: Option<ItemId>,
    /// Sorted by id.
    pub entries: Vec<IdEntry>,
    /// Whether a receiver that holds more in this range should send its own
    /// list back. Not set on such an answer.
    pub answer: bool,
}

/// Plaintext of an envelope's ciphertext.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogEntry {
    Item(ItemOp),
    Membership(MembershipOp),
    EpochRotate(EpochRotate),
    EpochCatchupResponse(EpochCatchupResponse),
    Transports(Transports),
    /// The sender wants this attachment and couldn't get it. A member that
    /// has it uploads it to the relay.
    BlobWanted(BlobId),
    Digest(Digest),
    IdList(IdList),
    /// Asks for the current version of each item, or its removal. Few at a
    /// time, so the answers fit the sender's mailbox.
    ItemsWanted(Vec<ItemId>),
}

/// `ciphertext` is an encoded `SignedEntry` sealed under the epoch's content
/// key, so the relay and the LAN see no sender.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireEnvelope {
    pub mailbox_token: MailboxToken,
    pub epoch: u64,
    pub nonce: [u8; 12],
    pub ciphertext: Vec<u8>,
}

/// What a `WireEnvelope` decrypts to. `entry` is an encoded `LogEntry`, and
/// `signature` the sender's over `signed_entry_signing_bytes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedEntry {
    pub sender_id: DeviceId,
    pub entry: Vec<u8>,
    #[serde(with = "BigArray")]
    pub signature: [u8; 64],
}

/// Binds an entry to the mailbox and epoch it was sealed for, so a member
/// that opens it can't pass it off to another member as the sender's.
pub fn signed_entry_signing_bytes(
    mailbox_token: &MailboxToken,
    epoch: u64,
    sender_id: &DeviceId,
    entry: &[u8],
) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"stash-signed-entry");
    buf.extend_from_slice(mailbox_token);
    buf.extend_from_slice(&epoch.to_be_bytes());
    buf.extend_from_slice(sender_id);
    buf.extend_from_slice(&(entry.len() as u32).to_be_bytes());
    buf.extend_from_slice(entry);
    buf
}

/// What a `DirectFrame::Ack` MACs: every frame the receiver got, length-prefixed.
pub fn direct_ack_bytes(frames: &[Vec<u8>]) -> Vec<u8> {
    let mut buf = b"stash-direct-ack".to_vec();
    buf.extend_from_slice(&framing::encode_frames(frames));
    buf
}

/// Frame sent to a `ControlToken`, for messages between devices on different epochs.
/// The token is pairwise, so it tells the recipient the sender, and no one
/// else. Unsigned: `ciphertext` is sealed pairwise, so a successful decrypt
/// authenticates the sender.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlEnvelope {
    pub control_token: ControlToken,
    pub nonce: [u8; 12],
    pub ciphertext: Vec<u8>,
}

/// One frame of a LAN connection (technical.md section 6). The sender writes
/// its frames and closes its side; the receiver answers with an `Ack`, or with
/// a blob for a `BlobRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DirectFrame {
    Mailbox(WireEnvelope),
    Control(ControlEnvelope),
    /// Asks for the encrypted blob. The answer is `BlobChunk`s and a `BlobEnd`.
    BlobRequest(BlobId),
    BlobChunk(Vec<u8>),
    BlobEnd {
        found: bool,
    },
    /// The receiver's HMAC over `direct_ack_bytes` of the frames it got,
    /// under a key only it and the sender share, so the sender knows they
    /// reached that device and not whoever answered at its address, and no
    /// one else learns which device answered.
    Ack([u8; 32]),
}

/// One frame of a nearby pairing (technical.md section 6), in this order over
/// one connection the inviter opens: `Commit`, `Hello`, `Reveal`, then
/// `Confirm` from the joiner, `Accept` and `Done`. Either side may send
/// `Cancel`, or just close, instead of its next frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PairFrame {
    /// The inviter's `pair_commitment` to its join and nonce.
    Commit([u8; 32]),
    /// The joiner's request and nonce.
    Hello {
        join: MembershipOp,
        nonce: [u8; 32],
    },
    /// What the inviter committed to.
    Reveal {
        join: MembershipOp,
        nonce: [u8; 32],
    },
    /// The joiner's user saw the same code.
    Confirm,
    Cancel,
    /// Admitted. `relay` is a `PairRelay` encrypted to the joiner.
    Accept {
        response: PairResponse,
        relay: Option<SealedBytes>,
    },
    /// The joiner applied the response.
    Done,
    /// The joiner is pairing with another device already.
    Busy,
}

/// Pairwise-encrypted bytes, see `DeviceIdentity::wrap_bytes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedBytes {
    pub nonce: [u8; 12],
    pub ciphertext: Vec<u8>,
}

/// The inviter's relay, which the joiner moves to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRelay {
    pub url: String,
    pub passphrase: Option<String>,
}

/// A `PairFrame` of a pairing by code, through the relay. `attempt` is the
/// inviter's, so frames left from an earlier try are told apart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayPairFrame {
    pub attempt: [u8; 16],
    pub frame: PairFrame,
}

/// The response code an inviter shows when the two devices aren't on one
/// relay. Sealed under the request's secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairCode {
    pub response: PairResponse,
    pub relay: Option<PairRelay>,
}

#[cfg(test)]
mod signed_type_wire_tests {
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
}

/// Pins the wire encoding of the messages devices exchange. If one of these
/// fails, the change breaks compatibility: bump `PROTOCOL_VERSION`, then
/// update the expected bytes.
#[cfg(test)]
mod golden_tests {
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
}
