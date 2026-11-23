//! Stable, epoch-independent channel for `EpochRotate` breadcrumbs, digests
//! and epoch catch-up, whose two ends may not share an epoch.
//!
//! Each direction of each pair of devices has its own token, from their
//! X25519 keys, so only those two can compute it, even after a removal. The
//! token tells the recipient the sender, so the envelope carries no sender id.
//!
//! Trade-off: tokens never rotate, so a relay can link a pair's control
//! traffic across epochs. It still learns no identity or content.
//!
//! No outer signature is needed: the AEAD key is pairwise X25519, so a
//! successful decrypt already authenticates the sender.

use stash_crypto::{CryptoError, DeviceIdentity};
use stash_schema::{ControlEnvelope, ControlToken, DeviceId, DevicePublicIdentity, LogEntry, wire};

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

/// Where `identity` leaves control messages for `recipient`.
pub fn control_token_to(identity: &DeviceIdentity, recipient: &DevicePublicIdentity) -> ControlToken {
    identity.control_token(&recipient.x25519_public, true)
}

/// Where `sender` leaves control messages for `identity`.
pub fn control_token_from(identity: &DeviceIdentity, sender: &DevicePublicIdentity) -> ControlToken {
    identity.control_token(&sender.x25519_public, false)
}

/// The tokens `identity` pulls: one per other active member.
pub fn control_tokens_to_pull(identity: &DeviceIdentity, membership: &MembershipSet) -> Vec<ControlToken> {
    let own = identity.device_id();
    membership
        .active_members()
        .filter(|member| member.device_id != own)
        .map(|member| control_token_from(identity, member))
        .collect()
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
        control_token: control_token_to(identity, recipient_device),
        nonce,
        ciphertext,
    })
}

/// Returns the sender, the active member whose token the envelope came on,
/// and the entry.
pub fn open_control_entry(
    identity: &DeviceIdentity,
    membership: &MembershipSet,
    envelope: &ControlEnvelope,
) -> Result<(DeviceId, LogEntry), ControlError> {
    let own = identity.device_id();
    let sender = membership
        .active_members()
        .find(|member| member.device_id != own && control_token_from(identity, member) == envelope.control_token)
        .ok_or(ControlError::UnknownDevice)?;
    let plaintext = identity.unwrap_bytes(&sender.x25519_public, &envelope.nonce, &envelope.ciphertext)?;
    let entry = wire::decode(&plaintext).map_err(|_| ControlError::Malformed)?;
    Ok((sender.device_id, entry))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rotation::self_signed_join;
    use stash_schema::ItemOp;

    fn membership_of(identities: &[&DeviceIdentity]) -> MembershipSet {
        let mut membership = MembershipSet::new();
        for identity in identities {
            membership.apply(&self_signed_join(identity)).unwrap();
        }
        membership
    }

    fn public(identity: &DeviceIdentity) -> DevicePublicIdentity {
        DevicePublicIdentity {
            device_id: identity.device_id(),
            ed25519_public: identity.ed25519_public_bytes(),
            x25519_public: identity.x25519_public_bytes(),
        }
    }

    #[test]
    fn only_the_two_ends_of_a_pair_compute_its_token() {
        let a = DeviceIdentity::generate();
        let b = DeviceIdentity::generate();
        let c = DeviceIdentity::generate();
        let (a_pub, b_pub) = (public(&a), public(&b));

        let a_to_b = control_token_to(&a, &b_pub);
        assert_eq!(a_to_b, control_token_from(&b, &a_pub));
        assert_ne!(a_to_b, control_token_to(&b, &a_pub), "each direction has its own");
        // C, say after its removal, only reaches the tokens of pairs it is in.
        for token in [
            control_token_to(&c, &a_pub),
            control_token_to(&c, &b_pub),
            control_token_from(&c, &a_pub),
            control_token_from(&c, &b_pub),
        ] {
            assert_ne!(token, a_to_b);
        }
    }

    #[test]
    fn seal_then_open_roundtrips_without_any_epoch() {
        let sender = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let membership = membership_of(&[&sender, &recipient]);

        let entry = LogEntry::ItemsWanted(vec![[3u8; 16]]);
        let envelope = seal_control_entry(&sender, &membership, recipient.device_id(), &entry).unwrap();
        assert_eq!(envelope.control_token, control_token_from(&recipient, &public(&sender)));

        let opened = open_control_entry(&recipient, &membership, &envelope).unwrap();
        assert_eq!(opened, (sender.device_id(), entry));
    }

    #[test]
    fn an_envelope_moved_to_another_pairs_token_does_not_open() {
        let real_sender = DeviceIdentity::generate();
        let impostor = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let membership = membership_of(&[&real_sender, &impostor, &recipient]);

        let entry = LogEntry::Item(ItemOp::Remove {
            item_id: [1u8; 16],
            tombstone_at: 100,
        });
        let mut envelope = seal_control_entry(&real_sender, &membership, recipient.device_id(), &entry).unwrap();
        envelope.control_token = control_token_from(&recipient, &public(&impostor));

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
