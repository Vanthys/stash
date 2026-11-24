//! Epoch-independent channel for `EpochRotate` breadcrumbs, digests
//! and epoch catch-up, whose two ends may not share an epoch.
//!
//! Each direction of each pair of devices has its own token, from their
//! X25519 keys and the week, so only those two can compute it, even after a
//! removal. The token tells the recipient the sender, so the envelope carries
//! no sender id.
//!
//! Tokens can't follow epochs, since the two ends may be on different ones,
//! so they change every `CONTROL_PERIOD_MS` instead. A device pulls the
//! current and the previous period's tokens, so what was sent while it was
//! offline for up to a period still reaches it. That overlap lets a relay
//! watching every pull follow a pair across periods; one that looks later,
//! or misses a period, can't (technical.md section 9.6).
//!
//! No outer signature is needed: the AEAD key is pairwise X25519, so a
//! successful decrypt already authenticates the sender.

use stash_crypto::{CryptoError, DeviceIdentity, hmac_sha256_parts};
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

/// How long a control token is used: a week.
pub const CONTROL_PERIOD_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// The period `now_ms` falls in.
pub fn control_period(now_ms: u64) -> u64 {
    now_ms / CONTROL_PERIOD_MS
}

fn period_token(pair_key: &[u8; 32], period: u64) -> ControlToken {
    hmac_sha256_parts(pair_key, &[b"stash-control-period", &period.to_be_bytes()])
}

/// Where `identity` leaves control messages for `recipient` in `period`.
pub fn control_token_to(identity: &DeviceIdentity, recipient: &DevicePublicIdentity, period: u64) -> ControlToken {
    period_token(&identity.control_key(&recipient.x25519_public, true), period)
}

/// Where `sender` leaves control messages for `identity` in `period`.
pub fn control_token_from(identity: &DeviceIdentity, sender: &DevicePublicIdentity, period: u64) -> ControlToken {
    period_token(&identity.control_key(&sender.x25519_public, false), period)
}

/// The tokens `identity` pulls at `now_ms`: the current and the previous
/// period's, for each other active member. Sorted, so the order of a pull
/// doesn't tell the relay which of them belong to one pair.
pub fn control_tokens_to_pull(identity: &DeviceIdentity, membership: &MembershipSet, now_ms: u64) -> Vec<ControlToken> {
    let own = identity.device_id();
    let period = control_period(now_ms);
    let mut tokens: Vec<_> = membership
        .active_members()
        .filter(|member| member.device_id != own)
        .flat_map(|member| {
            let pair_key = identity.control_key(&member.x25519_public, false);
            [period, period.saturating_sub(1)].map(|period| period_token(&pair_key, period))
        })
        .collect();
    tokens.sort_unstable();
    tokens
}

/// Sent to the current period's token. `recipient` may be a removed device,
/// to tell it about its removal.
pub fn seal_control_entry(
    identity: &DeviceIdentity,
    membership: &MembershipSet,
    recipient: DeviceId,
    entry: &LogEntry,
    now_ms: u64,
) -> Result<ControlEnvelope, ControlError> {
    let recipient_device = membership.identity(&recipient).ok_or(ControlError::UnknownDevice)?;
    let plaintext = wire::encode(entry).map_err(|_| ControlError::Malformed)?;
    let (nonce, ciphertext) = identity.wrap_bytes(&recipient_device.x25519_public, &plaintext)?;
    Ok(ControlEnvelope {
        control_token: control_token_to(identity, recipient_device, control_period(now_ms)),
        nonce,
        ciphertext,
    })
}

/// Returns the sender, the active member whose token the envelope came on,
/// and the entry. Takes the previous, current and next period's tokens: the
/// previous for what waited on the relay, the next for a sender whose clock
/// is a little ahead.
pub fn open_control_entry(
    identity: &DeviceIdentity,
    membership: &MembershipSet,
    envelope: &ControlEnvelope,
    now_ms: u64,
) -> Result<(DeviceId, LogEntry), ControlError> {
    let own = identity.device_id();
    let period = control_period(now_ms);
    let periods = [period.saturating_sub(1), period, period + 1];
    let sender = membership
        .active_members()
        .filter(|member| member.device_id != own)
        .find(|member| {
            let pair_key = identity.control_key(&member.x25519_public, false);
            periods
                .iter()
                .any(|period| period_token(&pair_key, *period) == envelope.control_token)
        })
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

    const NOW: u64 = 1_700_000_000_000;

    #[test]
    fn only_the_two_ends_of_a_pair_compute_its_token() {
        let a = DeviceIdentity::generate();
        let b = DeviceIdentity::generate();
        let c = DeviceIdentity::generate();
        let (a_pub, b_pub) = (public(&a), public(&b));
        let period = control_period(NOW);

        let a_to_b = control_token_to(&a, &b_pub, period);
        assert_eq!(a_to_b, control_token_from(&b, &a_pub, period));
        assert_ne!(
            a_to_b,
            control_token_to(&b, &a_pub, period),
            "each direction has its own"
        );
        // C, say after its removal, only reaches the tokens of pairs it is in.
        for token in [
            control_token_to(&c, &a_pub, period),
            control_token_to(&c, &b_pub, period),
            control_token_from(&c, &a_pub, period),
            control_token_from(&c, &b_pub, period),
        ] {
            assert_ne!(token, a_to_b);
        }
    }

    #[test]
    fn a_pairs_token_changes_every_period() {
        let a = DeviceIdentity::generate();
        let b_pub = public(&DeviceIdentity::generate());
        let period = control_period(NOW);
        assert_eq!(control_period(NOW + CONTROL_PERIOD_MS), period + 1);
        assert_ne!(
            control_token_to(&a, &b_pub, period),
            control_token_to(&a, &b_pub, period + 1)
        );
    }

    #[test]
    fn a_device_pulls_this_period_and_the_last_for_each_member() {
        let me = DeviceIdentity::generate();
        let (a, b) = (DeviceIdentity::generate(), DeviceIdentity::generate());
        let membership = membership_of(&[&me, &a, &b]);
        let period = control_period(NOW);

        let pulled = control_tokens_to_pull(&me, &membership, NOW);
        assert_eq!(pulled.len(), 4);
        assert!(pulled.is_sorted(), "the order says nothing about pairs");
        for sender in [&a, &b] {
            for period in [period, period - 1] {
                assert!(pulled.contains(&control_token_from(&me, &public(sender), period)));
            }
        }
    }

    #[test]
    fn seal_then_open_roundtrips_without_any_epoch() {
        let sender = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let membership = membership_of(&[&sender, &recipient]);

        let entry = LogEntry::ItemsWanted(vec![[3u8; 16]]);
        let envelope = seal_control_entry(&sender, &membership, recipient.device_id(), &entry, NOW).unwrap();
        assert_eq!(
            envelope.control_token,
            control_token_from(&recipient, &public(&sender), control_period(NOW))
        );

        let opened = open_control_entry(&recipient, &membership, &envelope, NOW).unwrap();
        assert_eq!(opened, (sender.device_id(), entry));
    }

    /// What waited on the relay over a period change still opens, and a
    /// sender a little ahead is still recognised; older tokens aren't.
    #[test]
    fn an_envelope_opens_from_the_period_before_or_after() {
        let sender = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let membership = membership_of(&[&sender, &recipient]);
        let entry = LogEntry::ItemsWanted(vec![[3u8; 16]]);
        let envelope = seal_control_entry(&sender, &membership, recipient.device_id(), &entry, NOW).unwrap();

        let opens_at = |now| open_control_entry(&recipient, &membership, &envelope, now).is_ok();
        assert!(opens_at(NOW + CONTROL_PERIOD_MS), "sent last period");
        assert!(opens_at(NOW - CONTROL_PERIOD_MS), "sender ahead");
        assert!(!opens_at(NOW + 2 * CONTROL_PERIOD_MS));
        assert!(
            control_tokens_to_pull(&recipient, &membership, NOW + CONTROL_PERIOD_MS).contains(&envelope.control_token),
            "still pulled a period later"
        );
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
        let mut envelope = seal_control_entry(&real_sender, &membership, recipient.device_id(), &entry, NOW).unwrap();
        envelope.control_token = control_token_from(&recipient, &public(&impostor), control_period(NOW));

        assert!(matches!(
            open_control_entry(&recipient, &membership, &envelope, NOW),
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
            seal_control_entry(&sender, &membership, stranger.device_id(), &entry, NOW),
            Err(ControlError::UnknownDevice)
        ));
    }
}
