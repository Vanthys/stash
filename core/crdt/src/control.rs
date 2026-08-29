//! The stable, epoch-independent "control channel" used for delivering
//! `EpochRotate` announcements (as a durable breadcrumb alongside the
//! regular per-epoch delivery — see `envelope`) and
//! `EpochCatchupRequest`/`EpochCatchupResponse` (which have no other way to
//! travel at all: both ends of that exchange are, by definition, not on the
//! same epoch, so neither side can seal anything under the rotating
//! `content_key` `envelope::seal_log_entry` needs).
//!
//! **Necessary trade-off, accepted knowingly**: `control_token` is derived
//! from `device_id` alone, with nothing that rotates — so unlike a regular
//! `mailbox_token` (fresh and unlinkable every epoch), a relay *can*
//! correlate a device's control-channel traffic across epochs (same
//! address, every time). It still never learns the device's actual
//! identity or any message contents — only that "the same pseudonymous
//! address received several control messages over time." Only rotation
//! announcements and catch-up traffic pay this cost; the bulk of traffic
//! (items, membership) stays on the fully rotating, unlinkable path.
//!
//! Content protection doesn't need a separate signature the way
//! `WireEnvelope` does: `content_key` there is shared by the whole group,
//! so an outer Ed25519 signature is what stops one member from spoofing
//! another. Here, the AEAD key is pairwise (X25519 ECDH unique to exactly
//! one sender/recipient pair — see
//! `stash_crypto::DeviceIdentity::wrap_bytes`), so a successful decrypt
//! already proves it was sealed by whoever holds that specific sender's
//! private key.

use stash_crypto::{hmac_sha256, CryptoError, DeviceIdentity};
use stash_schema::{wire, ControlEnvelope, ControlToken, DeviceId, LogEntry};

use crate::rotation::MembershipSet;

#[derive(Debug)]
pub enum ControlError {
    /// The claimed sender (or the intended recipient) isn't a device this
    /// side currently knows about — no `x25519_public` to seal/open against.
    UnknownDevice,
    Crypto(CryptoError),
    Malformed,
}

impl From<CryptoError> for ControlError {
    fn from(e: CryptoError) -> Self {
        ControlError::Crypto(e)
    }
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ControlError::UnknownDevice => write!(f, "device is not currently known"),
            ControlError::Crypto(e) => write!(f, "control channel crypto error: {e}"),
            ControlError::Malformed => write!(f, "control channel payload did not decode as a LogEntry"),
        }
    }
}

impl std::error::Error for ControlError {}

/// Derives `device_id`'s stable control-channel address. Computable by
/// anyone who knows the device's public id alone (already visible in the
/// `MembershipLog`) — deliberately independent of any epoch, which is the
/// whole point: it's reachable even when sender and/or recipient don't
/// share a current epoch.
pub fn control_token(device_id: &DeviceId) -> ControlToken {
    hmac_sha256(device_id, b"stash-control-channel")
}

/// Seals `entry` for `recipient` over the stable control channel. Usable
/// even when `identity`'s own epoch is stale or unknown — nothing here
/// depends on any epoch secret.
pub fn seal_control_entry(
    identity: &DeviceIdentity,
    membership: &MembershipSet,
    recipient: DeviceId,
    entry: &LogEntry,
) -> Result<ControlEnvelope, ControlError> {
    let recipient_device = membership.get(&recipient).ok_or(ControlError::UnknownDevice)?;
    let plaintext = wire::encode(entry).map_err(|_| ControlError::Malformed)?;
    let (nonce, ciphertext) = identity.wrap_bytes(&recipient_device.x25519_public, &plaintext)?;
    Ok(ControlEnvelope {
        control_token: control_token(&recipient),
        sender_id: identity.device_id(),
        nonce,
        ciphertext,
    })
}

/// Opens a `ControlEnvelope` addressed to `identity`, looking up the
/// claimed sender's `x25519_public` in `membership` to derive the same
/// pairwise key. Fails with `UnknownDevice` (not a crypto error) if the
/// sender isn't recognized at all — a genuinely different failure mode
/// from "recognized sender, wrong/tampered ciphertext".
pub fn open_control_entry(
    identity: &DeviceIdentity,
    membership: &MembershipSet,
    envelope: &ControlEnvelope,
) -> Result<LogEntry, ControlError> {
    let sender = membership.get(&envelope.sender_id).ok_or(ControlError::UnknownDevice)?;
    let plaintext = identity.unwrap_bytes(&sender.x25519_public, &envelope.nonce, &envelope.ciphertext)?;
    wire::decode(&plaintext).map_err(|_| ControlError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rotation::self_signed_join;
    use stash_schema::{EpochCatchupRequest, ItemOp};

    fn membership_of(identities: &[&DeviceIdentity]) -> MembershipSet {
        let mut membership = MembershipSet::new();
        for identity in identities {
            membership.apply(&self_signed_join(identity)).unwrap();
        }
        membership
    }

    #[test]
    fn control_token_is_deterministic_and_distinct_per_device() {
        let a = [1u8; 32];
        let b = [2u8; 32];
        assert_eq!(control_token(&a), control_token(&a));
        assert_ne!(control_token(&a), control_token(&b));
    }

    #[test]
    fn control_token_does_not_depend_on_any_epoch() {
        // There's no epoch parameter at all — this is the whole point, but
        // worth pinning down explicitly: the same device_id always yields
        // the same token, full stop, regardless of anything else.
        let device_id = [3u8; 32];
        assert_eq!(control_token(&device_id), control_token(&device_id));
    }

    #[test]
    fn seal_then_open_roundtrips_without_any_epoch() {
        let sender = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let membership = membership_of(&[&sender, &recipient]);

        let entry = LogEntry::EpochCatchupRequest(EpochCatchupRequest {
            requester: recipient.device_id(),
            known_epoch: 3,
        });
        let envelope = seal_control_entry(&sender, &membership, recipient.device_id(), &entry).unwrap();
        assert_eq!(envelope.control_token, control_token(&recipient.device_id()));

        let opened = open_control_entry(&recipient, &membership, &envelope).unwrap();
        assert_eq!(opened, entry);
    }

    #[test]
    fn a_spoofed_sender_id_fails_to_decrypt_not_just_fails_a_signature_check() {
        let real_sender = DeviceIdentity::generate();
        let impostor = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let membership = membership_of(&[&real_sender, &impostor, &recipient]);

        let entry = LogEntry::Item(ItemOp::Remove {
            item_id: [1u8; 16],
            tombstone_at: 100,
        });
        let mut envelope = seal_control_entry(&real_sender, &membership, recipient.device_id(), &entry).unwrap();
        // Claim to be someone else without re-sealing under their key.
        envelope.sender_id = impostor.device_id();

        assert!(matches!(
            open_control_entry(&recipient, &membership, &envelope),
            Err(ControlError::Crypto(_))
        ));
    }

    #[test]
    fn sealing_for_an_unknown_recipient_is_rejected() {
        let sender = DeviceIdentity::generate();
        let stranger = DeviceIdentity::generate();
        let membership = membership_of(&[&sender]); // stranger not included

        let entry = LogEntry::Item(ItemOp::Remove {
            item_id: [1u8; 16],
            tombstone_at: 100,
        });
        assert!(matches!(
            seal_control_entry(&sender, &membership, stranger.device_id(), &entry),
            Err(ControlError::UnknownDevice)
        ));
    }
}
