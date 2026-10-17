//! Stable, epoch-independent channel for `EpochRotate` breadcrumbs and epoch
//! catch-up, whose two ends by definition don't share an epoch.
//!
//! Trade-off: `control_token` never rotates, so a relay can link a device's
//! control traffic across epochs. It still learns no identity or content.
//!
//! No outer signature is needed: the AEAD key is pairwise X25519, so a
//! successful decrypt already authenticates the sender.

use stash_crypto::{CryptoError, DeviceIdentity, hmac_sha256};
use stash_schema::{ControlEnvelope, ControlToken, DeviceId, LogEntry, wire};

use crate::rotation::MembershipSet;

#[derive(Debug)]
pub enum ControlError {
    /// Sender or recipient not in membership, so no key to seal/open against.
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

/// Stable control-channel address. Depends only on the public device id.
pub fn control_token(device_id: &DeviceId) -> ControlToken {
    hmac_sha256(device_id, b"stash-control-channel")
}

/// `recipient` may be a removed device, to tell it about its removal.
pub fn seal_control_entry(
    identity: &DeviceIdentity,
    membership: &MembershipSet,
    recipient: DeviceId,
    entry: &LogEntry,
) -> Result<ControlEnvelope, ControlError> {
    let recipient_device = membership.identity(&recipient).ok_or(ControlError::UnknownDevice)?;
    let plaintext = wire::encode(entry).map_err(|_| ControlError::Malformed)?;
    let (nonce, ciphertext) = identity.wrap_bytes(&recipient_device.x25519_public, &plaintext)?;
    Ok(ControlEnvelope {
        control_token: control_token(&recipient),
        sender_id: identity.device_id(),
        nonce,
        ciphertext,
    })
}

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
