//! Seal/open a `LogEntry` into a signed, encrypted `WireEnvelope`.

use stash_crypto::{CryptoError, DeviceIdentity, aead_open, aead_seal, random_nonce, verify_signature};
use stash_schema::{
    DeviceId, LogEntry, MailboxToken, MembershipOp, SignedEntry, WireEnvelope, signed_entry_signing_bytes, wire,
};

use crate::rotation::{EpochState, MembershipSet};

#[derive(Debug)]
pub enum EnvelopeError {
    BadSignature,
    UnknownSender,
    /// Wrong epoch key or tampered envelope.
    Crypto(CryptoError),
    Malformed,
}

impl From<CryptoError> for EnvelopeError {
    fn from(e: CryptoError) -> Self {
        EnvelopeError::Crypto(e)
    }
}

impl std::fmt::Display for EnvelopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EnvelopeError::BadSignature => write!(f, "envelope signature verification failed"),
            EnvelopeError::UnknownSender => write!(f, "sender is not an active member"),
            EnvelopeError::Crypto(e) => write!(f, "envelope crypto error: {e}"),
            EnvelopeError::Malformed => write!(f, "envelope payload did not decode as a LogEntry"),
        }
    }
}

impl std::error::Error for EnvelopeError {}

/// The sender and its signature go inside the ciphertext, see `SignedEntry`.
pub fn seal_log_entry(
    identity: &DeviceIdentity,
    epoch: &EpochState,
    mailbox_token: MailboxToken,
    entry: &LogEntry,
) -> Result<WireEnvelope, EnvelopeError> {
    let entry = wire::encode(entry).map_err(|_| EnvelopeError::Malformed)?;
    let sender_id = identity.device_id();
    let signature = identity.sign(&signed_entry_signing_bytes(
        &mailbox_token,
        epoch.epoch,
        &sender_id,
        &entry,
    ));
    let plaintext = wire::encode(&SignedEntry {
        sender_id,
        entry,
        signature,
    })
    .map_err(|_| EnvelopeError::Malformed)?;
    let nonce = random_nonce();
    let ciphertext = aead_seal(&epoch.content_key(), &nonce, &plaintext)?;
    Ok(WireEnvelope {
        mailbox_token,
        epoch: epoch.epoch,
        nonce,
        ciphertext,
    })
}

/// Returns the sender and the entry. `epoch` must match the sealer's epoch,
/// otherwise this fails with `Crypto`.
///
/// A sender that isn't a member yet is accepted only if the envelope carries
/// its own self-signed join: holding the epoch key means some member admitted
/// it, and this device missed that join. The caller applies the join.
pub fn open_log_entry(
    epoch: &EpochState,
    membership: &MembershipSet,
    envelope: &WireEnvelope,
) -> Result<(DeviceId, LogEntry), EnvelopeError> {
    let plaintext = aead_open(&epoch.content_key(), &envelope.nonce, &envelope.ciphertext)?;
    let signed: SignedEntry = wire::decode(&plaintext).map_err(|_| EnvelopeError::Malformed)?;
    let entry: LogEntry = wire::decode(&signed.entry).map_err(|_| EnvelopeError::Malformed)?;
    let sender_key = match membership.get(&signed.sender_id) {
        Some(sender) => sender.ed25519_public,
        None if membership.is_removed(&signed.sender_id) => return Err(EnvelopeError::UnknownSender),
        None => match &entry {
            LogEntry::Membership(MembershipOp::Join { device, signature })
                if device.device_id == signed.sender_id && crate::rotation::verify_join(device, signature).is_ok() =>
            {
                device.ed25519_public
            }
            _ => return Err(EnvelopeError::UnknownSender),
        },
    };
    let signing_bytes = signed_entry_signing_bytes(
        &envelope.mailbox_token,
        envelope.epoch,
        &signed.sender_id,
        &signed.entry,
    );
    verify_signature(&sender_key, &signing_bytes, &signed.signature).map_err(|_| EnvelopeError::BadSignature)?;
    Ok((signed.sender_id, entry))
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

    fn sample_entry() -> LogEntry {
        LogEntry::Item(ItemOp::Remove {
            item_id: [1u8; 16],
            tombstone_at: 100,
        })
    }

    #[test]
    fn seal_then_open_roundtrips() {
        let sender = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let membership = membership_of(&[&sender, &recipient]);
        let epoch = EpochState {
            epoch: 1,
            secret: [9u8; 32],
        };

        let token = epoch.mailbox_token(&recipient.device_id());
        let envelope = seal_log_entry(&sender, &epoch, token, &sample_entry()).unwrap();

        assert_eq!(envelope.mailbox_token, token);
        let opened = open_log_entry(&epoch, &membership, &envelope).unwrap();
        assert_eq!(opened, (sender.device_id(), sample_entry()));
    }

    #[test]
    fn the_sender_is_not_visible_outside_the_ciphertext() {
        let sender = DeviceIdentity::generate();
        let epoch = EpochState {
            epoch: 1,
            secret: [9u8; 32],
        };
        let envelope = seal_log_entry(&sender, &epoch, [0u8; 32], &sample_entry()).unwrap();
        let bytes = wire::encode(&envelope).unwrap();
        let id = sender.device_id();
        assert!(!bytes.windows(id.len()).any(|w| w == id));
    }

    #[test]
    fn a_member_cannot_readdress_another_members_entry() {
        let sender = DeviceIdentity::generate();
        let membership = membership_of(&[&sender]);
        let epoch = EpochState {
            epoch: 1,
            secret: [9u8; 32],
        };
        let mut envelope = seal_log_entry(&sender, &epoch, [1u8; 32], &sample_entry()).unwrap();
        // The same signed entry, opened and sealed again for another mailbox.
        let plaintext = aead_open(&epoch.content_key(), &envelope.nonce, &envelope.ciphertext).unwrap();
        envelope.mailbox_token = [2u8; 32];
        envelope.ciphertext = aead_seal(&epoch.content_key(), &envelope.nonce, &plaintext).unwrap();

        assert!(matches!(
            open_log_entry(&epoch, &membership, &envelope),
            Err(EnvelopeError::BadSignature)
        ));
    }

    #[test]
    fn tampered_ciphertext_fails_to_open() {
        let sender = DeviceIdentity::generate();
        let membership = membership_of(&[&sender]);
        let epoch = EpochState {
            epoch: 1,
            secret: [9u8; 32],
        };
        let mut envelope = seal_log_entry(&sender, &epoch, [0u8; 32], &sample_entry()).unwrap();

        *envelope.ciphertext.last_mut().unwrap() ^= 0xFF;

        assert!(matches!(
            open_log_entry(&epoch, &membership, &envelope),
            Err(EnvelopeError::Crypto(_))
        ));
    }

    #[test]
    fn wrong_epoch_key_fails_to_open() {
        let sender = DeviceIdentity::generate();
        let membership = membership_of(&[&sender]);
        let epoch_1 = EpochState {
            epoch: 1,
            secret: [9u8; 32],
        };
        let envelope = seal_log_entry(&sender, &epoch_1, [0u8; 32], &sample_entry()).unwrap();

        let epoch_2 = EpochState {
            epoch: 2,
            secret: [8u8; 32],
        };
        assert!(matches!(
            open_log_entry(&epoch_2, &membership, &envelope),
            Err(EnvelopeError::Crypto(_))
        ));
    }

    #[test]
    fn unknown_sender_carrying_its_own_join_is_accepted() {
        let newcomer = DeviceIdentity::generate();
        let epoch = EpochState {
            epoch: 1,
            secret: [9u8; 32],
        };
        let join = LogEntry::Membership(self_signed_join(&newcomer));
        let envelope = seal_log_entry(&newcomer, &epoch, [0u8; 32], &join).unwrap();

        assert_eq!(
            open_log_entry(&epoch, &MembershipSet::new(), &envelope).unwrap(),
            (newcomer.device_id(), join)
        );
    }

    #[test]
    fn unknown_sender_carrying_someone_elses_join_is_rejected() {
        let sender = DeviceIdentity::generate();
        let other = DeviceIdentity::generate();
        let epoch = EpochState {
            epoch: 1,
            secret: [9u8; 32],
        };
        let join = LogEntry::Membership(self_signed_join(&other));
        let envelope = seal_log_entry(&sender, &epoch, [0u8; 32], &join).unwrap();

        assert!(matches!(
            open_log_entry(&epoch, &MembershipSet::new(), &envelope),
            Err(EnvelopeError::UnknownSender)
        ));
    }

    #[test]
    fn removed_sender_is_rejected_even_with_its_own_join() {
        let a = DeviceIdentity::generate();
        let c = DeviceIdentity::generate();
        let mut membership = membership_of(&[&a, &c]);
        membership
            .apply(&crate::rotation::signed_leave(&a, c.device_id()))
            .unwrap();
        let epoch = EpochState {
            epoch: 1,
            secret: [9u8; 32],
        };
        let join = LogEntry::Membership(self_signed_join(&c));
        let envelope = seal_log_entry(&c, &epoch, [0u8; 32], &join).unwrap();

        assert!(matches!(
            open_log_entry(&epoch, &membership, &envelope),
            Err(EnvelopeError::UnknownSender)
        ));
    }

    #[test]
    fn unknown_sender_is_rejected() {
        let sender = DeviceIdentity::generate();
        let membership = MembershipSet::new();
        let epoch = EpochState {
            epoch: 1,
            secret: [9u8; 32],
        };
        let envelope = seal_log_entry(&sender, &epoch, [0u8; 32], &sample_entry()).unwrap();

        assert!(matches!(
            open_log_entry(&epoch, &membership, &envelope),
            Err(EnvelopeError::UnknownSender)
        ));
    }
}
