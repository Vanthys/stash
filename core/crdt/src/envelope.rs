//! Seal/open a `LogEntry` into/out of a `WireEnvelope` — the actual
//! encryption + signing that `stash-transport`'s mailbox client only ever
//! sees as opaque bytes (technical.md section 2). This is what turns "push
//! some bytes to a mailbox" into "send this device an authenticated,
//! encrypted item mutation."

use stash_crypto::{aead_open, aead_seal, random_nonce, verify_signature, CryptoError, DeviceIdentity};
use stash_schema::{wire, LogEntry, MailboxToken, WireEnvelope};

use crate::rotation::{EpochState, MembershipSet};

#[derive(Debug)]
pub enum EnvelopeError {
    /// `signature` didn't verify against the claimed sender's key.
    BadSignature,
    /// `sender_id` isn't a currently-active member, so there's no key to
    /// verify the signature against in the first place.
    UnknownSender,
    /// AEAD open/seal failed — wrong epoch key, or a tampered envelope.
    Crypto(CryptoError),
    /// The decrypted plaintext didn't decode as a `LogEntry` (or the
    /// `LogEntry` itself failed to encode — practically never, but a real
    /// possible outcome of a malformed/adversarial frame).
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

/// Encrypts `entry` under `epoch`'s content key and signs the result —
/// ready to hand to `stash_transport::MailboxClient::push` at
/// `epoch.mailbox_token(&recipient_device_id)`.
pub fn seal_log_entry(
    identity: &DeviceIdentity,
    epoch: &EpochState,
    mailbox_token: MailboxToken,
    entry: &LogEntry,
) -> Result<WireEnvelope, EnvelopeError> {
    let plaintext = wire::encode(entry).map_err(|_| EnvelopeError::Malformed)?;
    let nonce = random_nonce();
    let ciphertext = aead_seal(&epoch.content_key(), &nonce, &plaintext)?;

    let mut envelope = WireEnvelope {
        mailbox_token,
        epoch: epoch.epoch,
        sender_id: identity.device_id(),
        nonce,
        ciphertext,
        signature: [0u8; 64],
    };
    envelope.signature = identity.sign(&envelope.signing_bytes());
    Ok(envelope)
}

/// Verifies `envelope`'s signature (against `membership`'s record of
/// `sender_id`) and decrypts it under `epoch`'s content key. `epoch` must be
/// the same epoch the sealer used — a different (e.g. stale, or post-
/// rotation) `EpochState` fails as an AEAD/`Crypto` error, not a silent
/// wrong answer.
pub fn open_log_entry(
    epoch: &EpochState,
    membership: &MembershipSet,
    envelope: &WireEnvelope,
) -> Result<LogEntry, EnvelopeError> {
    let sender = membership
        .get(&envelope.sender_id)
        .ok_or(EnvelopeError::UnknownSender)?;
    verify_signature(&sender.ed25519_public, &envelope.signing_bytes(), &envelope.signature)
        .map_err(|_| EnvelopeError::BadSignature)?;

    let plaintext = aead_open(&epoch.content_key(), &envelope.nonce, &envelope.ciphertext)?;
    wire::decode(&plaintext).map_err(|_| EnvelopeError::Malformed)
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
        assert_eq!(envelope.sender_id, sender.device_id());

        let opened = open_log_entry(&epoch, &membership, &envelope).unwrap();
        assert_eq!(opened, sample_entry());
    }

    #[test]
    fn tampered_ciphertext_fails_signature_check() {
        let sender = DeviceIdentity::generate();
        let membership = membership_of(&[&sender]);
        let epoch = EpochState {
            epoch: 1,
            secret: [9u8; 32],
        };
        let mut envelope = seal_log_entry(&sender, &epoch, [0u8; 32], &sample_entry()).unwrap();

        *envelope.ciphertext.last_mut().unwrap() ^= 0xFF;

        // The signature covers the ciphertext bytes, so tampering with them
        // is caught by signature verification before AEAD is ever consulted.
        assert!(matches!(
            open_log_entry(&epoch, &membership, &envelope),
            Err(EnvelopeError::BadSignature)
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

        // A device that only has epoch 2's secret (e.g. after a rotation it
        // wasn't excluded from, but this is a stale envelope from before it)
        // cannot decrypt it — the AEAD tag simply won't verify.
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
    fn unknown_sender_is_rejected() {
        let sender = DeviceIdentity::generate();
        // membership doesn't include `sender` at all.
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
