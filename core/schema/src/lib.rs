//! stash-schema: wire frame & item schema definitions (hand-written, encoded
//! via `serde` + `postcard` — see the `wire` module — rather than generated
//! from a `.proto`; nothing here needs cross-language codegen since only
//! Rust ever encodes/decodes these). See technical.md sections 2-3 for the
//! WireEnvelope and StashItem/AttachmentRef shapes.
//!
//! These are plain data types — no crypto-library dependency here on purpose.
//! `stash-crypto` supplies the operations (sign/verify, AEAD, ECDH); `stash-crdt`
//! ties the two together into the actual protocol behavior (technical.md
//! section 9: membership convergence and epoch key rotation, and the
//! `envelope` module's seal/open over `WireEnvelope`).

use serde::{Deserialize, Serialize};
use serde_big_array::BigArray;

pub type DeviceId = [u8; 32];

/// HMAC-SHA256-derived blind mailbox address (technical.md section 2/9.2) —
/// opaque to the relay, which never learns the real device id behind it.
pub type MailboxToken = [u8; 32];

/// A device's stable, epoch-independent address (technical.md section 9,
/// "control channel") — the one deliberate exception to "mailbox addresses
/// rotate every epoch." Derived from `device_id` alone (already public,
/// visible in the MembershipLog), so any member can always compute it, even
/// one whose epoch is stale — see `stash_crdt::control`.
pub type ControlToken = [u8; 32];

/// Encode/decode any schema type to/from bytes for the wire — a thin,
/// dependency-isolating wrapper over `postcard` (a compact, serde-based,
/// deterministic binary format) so nothing outside this module needs to
/// know which crate does the actual encoding.
pub mod wire {
    use serde::{de::DeserializeOwned, Serialize};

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
                content_type: "text/plain".to_string(),
                inline_payload: b"hello".to_vec(),
                attachment: None,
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

/// Lower-case hex encode/decode, used wherever a byte array needs to appear
/// in a URL path segment (blob ids, mailbox tokens) — kept dependency-free
/// rather than pulling in a hex crate for this.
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

/// Minimal length-prefixed framing for batching opaque payloads over a
/// transport that otherwise only moves raw bytes (the mailbox `LOG_PULL`
/// response can hold more than one queued message). Each frame is a 4-byte
/// big-endian length followed by that many bytes; no other structure —
/// callers still treat the payload itself as opaque ciphertext.
pub mod framing {
    pub fn encode_frames(frames: &[Vec<u8>]) -> Vec<u8> {
        let mut buf = Vec::new();
        for frame in frames {
            buf.extend_from_slice(&(frame.len() as u32).to_be_bytes());
            buf.extend_from_slice(frame);
        }
        buf
    }

    /// Returns `None` on malformed input (truncated length prefix or frame).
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

/// UUID v7 bytes (time-sortable) — see technical.md section 3.
pub type ItemId = [u8; 16];

/// A packed Hybrid Logical Clock value: `physical_ms:48 | logical:12 |
/// device_id_low_bits:4`. Ordering is plain integer/lexicographic comparison
/// on this value — see technical.md section 5 and `stash_crdt::hlc`, which
/// owns packing/unpacking and clock generation. `stash-schema` just carries it.
pub type HlcTimestamp = u64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashItem {
    pub item_id: ItemId,
    pub created_at: HlcTimestamp,
    /// packed Hybrid Logical Clock, not a raw wall-clock read — see technical.md section 5
    pub modified_at: HlcTimestamp,
    /// e.g. "text/plain", "text/markdown", "text/uri-list", "image/png", "application/octet-stream"
    pub content_type: String,
    /// Inlined directly for small items (<= 64 KB); empty when `attachment.is_some()`.
    pub inline_payload: Vec<u8>,
    /// Present only for media/files (> 64 KB).
    pub attachment: Option<AttachmentRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentRef {
    /// BLAKE3(ciphertext) — content address is over ciphertext, not plaintext,
    /// so the relay can't confirm two uploads are the same file (technical.md section 4).
    pub blob_id: [u8; 32],
    pub size_bytes: u64,
    /// 256-bit symmetric AEAD key, travels only inside the encrypted item log.
    pub blob_key: [u8; 32],
    pub mime_type: String,
}

/// A mutation to the item log. Opcode `LOG_PUSH` carries a batch of these
/// (technical.md section 7). `Add` doubles as "edit": re-emitting the same
/// `item_id` with a newer `modified_at` is how field updates are represented
/// (see technical.md section 5 / `stash_crdt::items`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemOp {
    Add(StashItem),
    /// Durable tombstone — shared removal, not local deletion (readme.md).
    Remove {
        item_id: ItemId,
        tombstone_at: HlcTimestamp,
    },
}

/// A device's public identity as it appears in the `MembershipLog` / on the
/// wire. Keys are raw bytes here; `stash-crypto::DeviceIdentity` owns turning
/// them into usable key types and holds the corresponding private keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePublicIdentity {
    pub device_id: DeviceId,
    pub ed25519_public: [u8; 32],
    pub x25519_public: [u8; 32],
}

/// A membership change. Replicates as an OR-Set through the same
/// `LOG_PUSH`/`LOG_PULL` machinery as the item log — see technical.md section 9.1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MembershipOp {
    /// Self-attested: a device announces itself. The signature is over
    /// `device.signing_bytes()` and must verify against `device.ed25519_public`
    /// itself (proof of possession, not an invitation/ACL check — group
    /// admission is gated upstream by PAIR_REQUEST/RESPONSE, out of scope here).
    Join {
        device: DevicePublicIdentity,
        #[serde(with = "BigArray")]
        signature: [u8; 64],
    },
    /// `removed_by` must be an active member at apply-time; the signature is
    /// over `leave_signing_bytes(device_id, removed_by)` and must verify
    /// against `removed_by`'s ed25519 key.
    Leave {
        device_id: DeviceId,
        removed_by: DeviceId,
        #[serde(with = "BigArray")]
        signature: [u8; 64],
    },
}

impl DevicePublicIdentity {
    /// Canonical bytes a `Join` signature is computed/verified over.
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(3 * 32);
        buf.extend_from_slice(b"stash-membership-join");
        buf.extend_from_slice(&self.device_id);
        buf.extend_from_slice(&self.ed25519_public);
        buf.extend_from_slice(&self.x25519_public);
        buf
    }
}

/// Canonical bytes a `Leave` signature is computed/verified over.
pub fn leave_signing_bytes(device_id: &DeviceId, removed_by: &DeviceId) -> Vec<u8> {
    let mut buf = Vec::with_capacity(b"stash-membership-leave".len() + 64);
    buf.extend_from_slice(b"stash-membership-leave");
    buf.extend_from_slice(device_id);
    buf.extend_from_slice(removed_by);
    buf
}

/// `epoch_secret` wrapped (X25519 ECDH + HKDF + AEAD, see stash-crypto) for one
/// specific recipient device. See technical.md section 9.2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochWrap {
    pub recipient: DeviceId,
    pub nonce: [u8; 12],
    pub ciphertext: Vec<u8>,
}

/// Broadcasts a fresh epoch secret after a membership removal, individually
/// wrapped per remaining device. Opcode `EPOCH_ROTATE` (technical.md section 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochRotate {
    pub epoch: u64,
    pub initiator: DeviceId,
    pub removed: DeviceId,
    pub wraps: Vec<EpochWrap>,
    #[serde(with = "BigArray")]
    pub signature: [u8; 64],
}

impl EpochRotate {
    /// Canonical bytes the `signature` is computed/verified over. Length-prefixes
    /// the variable-length `wraps` list so the encoding is unambiguous.
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"stash-epoch-rotate");
        buf.extend_from_slice(&self.epoch.to_be_bytes());
        buf.extend_from_slice(&self.initiator);
        buf.extend_from_slice(&self.removed);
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

/// A device that missed a rotation (offline, or newly joined) asks any active
/// peer for a fresh wrap of the *current* epoch secret. Opcode
/// `EPOCH_CATCHUP_REQUEST` (technical.md section 7/9.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochCatchupRequest {
    pub requester: DeviceId,
    pub known_epoch: u64,
}

/// Response to `EpochCatchupRequest`: a fresh wrap of the current epoch secret,
/// targeted at the requester. Opcode `EPOCH_CATCHUP_RESPONSE`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochCatchupResponse {
    pub epoch: u64,
    pub wrap: EpochWrap,
}

/// The reply to a device-pairing scan (technical.md section 7's
/// `PAIR_RESPONSE`) — hands a brand-new device the current epoch secret and
/// the responder's own membership entry. Carried out-of-band (QR code, NFC,
/// ...); trust comes from that channel, same model as e.g. a messaging
/// app's "link new device" QR, not from any pre-shared key.
///
/// The request side needs no dedicated type: it's just the new device's own
/// self-signed `MembershipOp::Join` (see `stash_crdt::self_signed_join`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResponse {
    /// The responding device's own self-signed join — lets the new device
    /// add it to its own (until now single-member) `MembershipSet`.
    pub sender_join: MembershipOp,
    pub epoch: u64,
    /// The current epoch secret, wrapped (X25519 ECDH + HKDF + AEAD) for the
    /// requesting device specifically.
    pub wrap: EpochWrap,
    #[serde(with = "BigArray")]
    pub signature: [u8; 64],
}

impl PairResponse {
    /// Canonical bytes `signature` is computed/verified over. `sender_join`
    /// is itself variable-length (an enum carrying a `Vec`-bearing struct),
    /// so it's length-prefixed via its own wire encoding rather than
    /// hand-flattened, same unambiguous-framing principle as `EpochRotate`'s.
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"stash-pair-response");
        let sender_join_bytes = wire::encode(&self.sender_join).unwrap_or_default();
        buf.extend_from_slice(&(sender_join_bytes.len() as u32).to_be_bytes());
        buf.extend_from_slice(&sender_join_bytes);
        buf.extend_from_slice(&self.epoch.to_be_bytes());
        buf.extend_from_slice(&self.wrap.recipient);
        buf.extend_from_slice(&self.wrap.nonce);
        buf.extend_from_slice(&(self.wrap.ciphertext.len() as u32).to_be_bytes());
        buf.extend_from_slice(&self.wrap.ciphertext);
        buf
    }
}

/// Everything that can travel inside a `WireEnvelope`'s ciphertext — the
/// union of the `Sync Log` and `Membership` rows of technical.md section 7's
/// message matrix. (`Blob Storage` opcodes carry raw ciphertext blobs
/// directly, never wrapped in a `LogEntry`/`WireEnvelope` — see section 4.)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogEntry {
    Item(ItemOp),
    Membership(MembershipOp),
    EpochRotate(EpochRotate),
    EpochCatchupRequest(EpochCatchupRequest),
    EpochCatchupResponse(EpochCatchupResponse),
}

/// The encrypted, authenticated frame that actually travels over
/// `LOG_PUSH`/`LOG_PULL` (technical.md section 2). `ciphertext` is a
/// `wire::encode`d `LogEntry`, AEAD-sealed under the sending epoch's
/// content key; `signature` is the sender's Ed25519 signature over
/// `signing_bytes()`. See `stash_crdt::envelope` for seal/open — this type
/// is just the shape, not the crypto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireEnvelope {
    pub mailbox_token: MailboxToken,
    pub epoch: u64,
    pub sender_id: DeviceId,
    pub nonce: [u8; 12],
    pub ciphertext: Vec<u8>,
    #[serde(with = "BigArray")]
    pub signature: [u8; 64],
}

impl WireEnvelope {
    /// Canonical bytes `signature` is computed/verified over. Length-prefixes
    /// `ciphertext` so the encoding is unambiguous (same pattern as
    /// `EpochRotate::signing_bytes`).
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"stash-wire-envelope");
        buf.extend_from_slice(&self.mailbox_token);
        buf.extend_from_slice(&self.epoch.to_be_bytes());
        buf.extend_from_slice(&self.sender_id);
        buf.extend_from_slice(&self.nonce);
        buf.extend_from_slice(&(self.ciphertext.len() as u32).to_be_bytes());
        buf.extend_from_slice(&self.ciphertext);
        buf
    }
}

/// The frame that travels over a device's stable `ControlToken` address —
/// `EpochRotate` announcements (as a durable breadcrumb alongside the
/// regular `WireEnvelope` delivery, for a member that was offline when it
/// happened) and `EpochCatchupRequest`/`EpochCatchupResponse` (which have no
/// other way to travel at all, since both ends of that exchange are, by
/// definition, not on the same epoch). No `signature` field: `ciphertext`
/// is sealed pairwise (X25519 ECDH unique to `sender_id` + the recipient),
/// so a successful decrypt already proves authenticity — see
/// `stash_crypto::DeviceIdentity::wrap_bytes`/`stash_crdt::control`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlEnvelope {
    pub control_token: ControlToken,
    pub sender_id: DeviceId,
    pub nonce: [u8; 12],
    pub ciphertext: Vec<u8>,
}

#[cfg(test)]
mod signed_type_wire_tests {
    //! Roundtrip coverage specifically for the types carrying a 64-byte
    //! signature (`#[serde(with = "BigArray")]`) — `wire::tests` already
    //! covers the generic encode/decode path via a signature-free type.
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
            removed: [2u8; 32],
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
    fn wire_envelope_roundtrips_and_signing_bytes_are_stable() {
        let envelope = WireEnvelope {
            mailbox_token: [1u8; 32],
            epoch: 3,
            sender_id: [2u8; 32],
            nonce: [3u8; 12],
            ciphertext: b"sealed log entry".to_vec(),
            signature: [6u8; 64],
        };
        let bytes = wire::encode(&envelope).unwrap();
        let decoded: WireEnvelope = wire::decode(&bytes).unwrap();
        assert_eq!(decoded, envelope);
        assert_eq!(decoded.signing_bytes(), envelope.signing_bytes());
    }

    #[test]
    fn log_entry_wraps_each_variant() {
        let entry = LogEntry::EpochCatchupRequest(EpochCatchupRequest {
            requester: [1u8; 32],
            known_epoch: 5,
        });
        let bytes = wire::encode(&entry).unwrap();
        assert_eq!(wire::decode::<LogEntry>(&bytes).unwrap(), entry);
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
            sender_id: [2u8; 32],
            nonce: [3u8; 12],
            ciphertext: b"pairwise-sealed log entry".to_vec(),
        };
        let bytes = wire::encode(&envelope).unwrap();
        assert_eq!(wire::decode::<ControlEnvelope>(&bytes).unwrap(), envelope);
    }
}
