//! Group membership convergence + epoch key rotation. Implements technical.md
//! section 9 end to end: `MembershipSet` (9.1), `initiate_rotation`/
//! `apply_rotation` (9.2), and the catch-up handshake (9.4).

use std::collections::HashMap;

use stash_crypto::{verify_signature, CryptoError, DeviceIdentity};
use stash_schema::{
    leave_signing_bytes, DeviceId, DevicePublicIdentity, EpochCatchupRequest,
    EpochCatchupResponse, EpochRotate, EpochWrap, MembershipOp,
};

#[derive(Debug)]
pub enum RotationError {
    BadSignature,
    /// The op/rotation/request referenced a device not currently active.
    NotActiveMember,
    Crypto(CryptoError),
}

impl From<CryptoError> for RotationError {
    fn from(e: CryptoError) -> Self {
        RotationError::Crypto(e)
    }
}

impl std::fmt::Display for RotationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RotationError::BadSignature => write!(f, "signature verification failed"),
            RotationError::NotActiveMember => write!(f, "device is not an active member"),
            RotationError::Crypto(e) => write!(f, "crypto error: {e}"),
        }
    }
}

impl std::error::Error for RotationError {}

/// Builds this device's own self-attested `Join` op (proof of possession of
/// its keys — see `MembershipSet::apply`).
pub fn self_signed_join(identity: &DeviceIdentity) -> MembershipOp {
    let device = DevicePublicIdentity {
        device_id: identity.device_id(),
        ed25519_public: identity.ed25519_public_bytes(),
        x25519_public: identity.x25519_public_bytes(),
    };
    let signature = identity.sign(&device.signing_bytes());
    MembershipOp::Join { device, signature }
}

/// Builds a signed `Leave` removing `target`, signed by `identity` (who must
/// be an active member for `MembershipSet::apply` to accept it).
pub fn signed_leave(identity: &DeviceIdentity, target: DeviceId) -> MembershipOp {
    let signature = identity.sign(&leave_signing_bytes(&target, &identity.device_id()));
    MembershipOp::Leave {
        device_id: target,
        removed_by: identity.device_id(),
        signature,
    }
}

/// The set of currently-active devices, converged via signed `MembershipOp`s.
/// See technical.md section 9.1 — this needs no consensus, only signature
/// checks and idempotent apply.
#[derive(Debug, Default)]
pub struct MembershipSet {
    members: HashMap<DeviceId, DevicePublicIdentity>,
}

impl MembershipSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies a signed membership op. `Join` is self-attested (proof of
    /// possession of the claimed keys, not an invitation/ACL check — group
    /// admission is gated upstream by out-of-band pairing). `Leave` requires
    /// `removed_by` to currently be an active member.
    pub fn apply(&mut self, op: &MembershipOp) -> Result<(), RotationError> {
        match op {
            MembershipOp::Join { device, signature } => {
                verify_signature(&device.ed25519_public, &device.signing_bytes(), signature)
                    .map_err(|_| RotationError::BadSignature)?;
                self.members.insert(device.device_id, device.clone());
                Ok(())
            }
            MembershipOp::Leave {
                device_id,
                removed_by,
                signature,
            } => {
                let remover = self
                    .members
                    .get(removed_by)
                    .ok_or(RotationError::NotActiveMember)?;
                verify_signature(
                    &remover.ed25519_public,
                    &leave_signing_bytes(device_id, removed_by),
                    signature,
                )
                .map_err(|_| RotationError::BadSignature)?;
                self.members.remove(device_id);
                Ok(())
            }
        }
    }

    pub fn is_active(&self, device_id: &DeviceId) -> bool {
        self.members.contains_key(device_id)
    }

    pub fn get(&self, device_id: &DeviceId) -> Option<&DevicePublicIdentity> {
        self.members.get(device_id)
    }

    pub fn active_members(&self) -> impl Iterator<Item = &DevicePublicIdentity> {
        self.members.values()
    }
}

/// What a device holds locally for the current epoch it knows about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpochState {
    pub epoch: u64,
    pub secret: [u8; 32],
}

impl EpochState {
    /// AEAD key for sealing/opening `WireEnvelope.ciphertext` — technical.md
    /// section 9.2's `content_key = HKDF(epoch_secret, "stash-content")`.
    pub fn content_key(&self) -> [u8; 32] {
        stash_crypto::hkdf_derive(&self.secret, b"stash-content")
    }

    /// HMAC key for deriving `mailbox_token`s — section 9.2's
    /// `mailbox_key = HKDF(epoch_secret, "stash-mailbox")`. Kept separate
    /// from `content_key` (distinct HKDF `info` labels) so a mailbox-token
    /// computation can never leak anything usable against content AEAD.
    pub fn mailbox_key(&self) -> [u8; 32] {
        stash_crypto::hkdf_derive(&self.secret, b"stash-mailbox")
    }

    /// `mailbox_token = HMAC-SHA256(mailbox_key, "mailbox:" || DeviceID || Epoch)`
    /// (technical.md section 2/9.2) — the address `device_id` receives mail
    /// at during this epoch. Any current member can compute any other
    /// member's token (that's the point: it routes mail without the relay
    /// ever learning a real device id).
    pub fn mailbox_token(&self, device_id: &DeviceId) -> stash_schema::MailboxToken {
        let mut data = Vec::with_capacity(8 + 32 + 8);
        data.extend_from_slice(b"mailbox:");
        data.extend_from_slice(device_id);
        data.extend_from_slice(&self.epoch.to_be_bytes());
        stash_crypto::hmac_sha256(&self.mailbox_key(), &data)
    }
}

/// The result of applying an `EpochRotate` to *this* device.
#[derive(Debug)]
pub enum RotationOutcome {
    /// This device received a wrap and now holds the new epoch's secret.
    Included(EpochState),
    /// This device is the one being removed — no wrap was addressed to it.
    /// Cryptographically excluded from `epoch` onward (technical.md 9.2/9.5).
    Excluded,
}

/// Removes `removed` and distributes a fresh epoch secret to every other
/// currently-active member (including the caller). See technical.md section 9.2.
///
/// The caller is responsible for also emitting the corresponding
/// `MembershipOp::Leave` to the `MembershipSet` — that's a separate,
/// orthogonal op (section 9.1 vs 9.2).
pub fn initiate_rotation(
    identity: &DeviceIdentity,
    membership: &MembershipSet,
    removed: DeviceId,
    next_epoch: u64,
) -> Result<(EpochRotate, EpochState), RotationError> {
    let secret = stash_crypto::random_secret();

    let mut wraps = Vec::new();
    for member in membership.active_members() {
        if member.device_id == removed {
            continue;
        }
        let (nonce, ciphertext) = identity.wrap_secret(&member.x25519_public, &secret)?;
        wraps.push(EpochWrap {
            recipient: member.device_id,
            nonce,
            ciphertext,
        });
    }

    let mut rotate = EpochRotate {
        epoch: next_epoch,
        initiator: identity.device_id(),
        removed,
        wraps,
        signature: [0u8; 64],
    };
    rotate.signature = identity.sign(&rotate.signing_bytes());

    Ok((rotate, EpochState {
        epoch: next_epoch,
        secret,
    }))
}

/// Applies an `EpochRotate` this device observed (via LAN or mailbox — the
/// mechanism doesn't matter, section 9.2). Returns `Excluded` rather than an
/// error when this device simply wasn't a wrap recipient (i.e. it's the
/// device that got removed) — that's the expected, correct outcome, not a
/// failure.
pub fn apply_rotation(
    identity: &DeviceIdentity,
    membership: &MembershipSet,
    rotate: &EpochRotate,
) -> Result<RotationOutcome, RotationError> {
    let initiator = membership
        .get(&rotate.initiator)
        .ok_or(RotationError::NotActiveMember)?;
    verify_signature(
        &initiator.ed25519_public,
        &rotate.signing_bytes(),
        &rotate.signature,
    )
    .map_err(|_| RotationError::BadSignature)?;

    let my_id = identity.device_id();
    match rotate.wraps.iter().find(|w| w.recipient == my_id) {
        Some(wrap) => {
            let secret = identity.unwrap_secret(&initiator.x25519_public, &wrap.nonce, &wrap.ciphertext)?;
            Ok(RotationOutcome::Included(EpochState {
                epoch: rotate.epoch,
                secret,
            }))
        }
        None => Ok(RotationOutcome::Excluded),
    }
}

/// Re-mints a wrap of the *current* epoch secret for a device that missed the
/// original rotation (offline, or newly joined) — technical.md section 9.4.
/// Refuses if the requester isn't (or is no longer) an active member.
pub fn handle_catchup_request(
    identity: &DeviceIdentity,
    membership: &MembershipSet,
    current: &EpochState,
    request: &EpochCatchupRequest,
) -> Result<EpochCatchupResponse, RotationError> {
    let requester = membership
        .get(&request.requester)
        .ok_or(RotationError::NotActiveMember)?;
    let (nonce, ciphertext) = identity.wrap_secret(&requester.x25519_public, &current.secret)?;
    Ok(EpochCatchupResponse {
        epoch: current.epoch,
        wrap: EpochWrap {
            recipient: request.requester,
            nonce,
            ciphertext,
        },
    })
}

/// Unwraps a `EpochCatchupResponse` received from `responder`.
pub fn apply_catchup_response(
    identity: &DeviceIdentity,
    responder_x25519_public: &[u8; 32],
    response: &EpochCatchupResponse,
) -> Result<EpochState, RotationError> {
    let secret = identity.unwrap_secret(
        responder_x25519_public,
        &response.wrap.nonce,
        &response.wrap.ciphertext,
    )?;
    Ok(EpochState {
        epoch: response.epoch,
        secret,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_key_derivations_are_deterministic_and_distinct() {
        let epoch = EpochState {
            epoch: 1,
            secret: [7u8; 32],
        };
        assert_eq!(epoch.content_key(), epoch.content_key());
        assert_ne!(
            epoch.content_key(),
            epoch.mailbox_key(),
            "content and mailbox subkeys must not collide"
        );

        let device_a = [1u8; 32];
        let device_b = [2u8; 32];
        assert_eq!(epoch.mailbox_token(&device_a), epoch.mailbox_token(&device_a));
        assert_ne!(
            epoch.mailbox_token(&device_a),
            epoch.mailbox_token(&device_b),
            "different devices must land at different mailbox addresses"
        );

        let next_epoch = EpochState { epoch: 2, ..epoch };
        assert_ne!(
            epoch.mailbox_token(&device_a),
            next_epoch.mailbox_token(&device_a),
            "the same device's mailbox address must rotate with the epoch"
        );
    }

    /// End-to-end run of technical.md section 9: three devices join, one
    /// removes another and rotates the epoch, and a fourth device joins late
    /// and catches up via the self-healing request/response flow.
    #[test]
    fn full_membership_and_rotation_flow() {
        let a = DeviceIdentity::generate();
        let b = DeviceIdentity::generate();
        let c = DeviceIdentity::generate();
        let d = DeviceIdentity::generate();

        // 9.1: A, B, C converge on membership. (Bootstrap epoch 1 is assumed
        // established out of band via PAIR_REQUEST/RESPONSE — out of scope here.)
        let mut membership = MembershipSet::new();
        membership.apply(&self_signed_join(&a)).unwrap();
        membership.apply(&self_signed_join(&b)).unwrap();
        membership.apply(&self_signed_join(&c)).unwrap();
        assert!(membership.is_active(&c.device_id()));

        // 9.2: A removes C and rotates to epoch 2.
        membership.apply(&signed_leave(&a, c.device_id())).unwrap();
        assert!(!membership.is_active(&c.device_id()));

        let (rotate, a_epoch2) = initiate_rotation(&a, &membership, c.device_id(), 2).unwrap();
        assert_eq!(rotate.wraps.len(), 2); // A and B, not C

        // B applies the rotation and is included.
        let b_outcome = apply_rotation(&b, &membership, &rotate).unwrap();
        let b_epoch2 = match b_outcome {
            RotationOutcome::Included(state) => state,
            RotationOutcome::Excluded => panic!("B should be included in the new epoch"),
        };
        assert_eq!(b_epoch2, a_epoch2);

        // C observes the same rotation (relay doesn't hide control-plane
        // metadata from a removed device) but is cryptographically excluded.
        let c_outcome = apply_rotation(&c, &membership, &rotate).unwrap();
        assert!(matches!(c_outcome, RotationOutcome::Excluded));

        // 9.4: D joins after the rotation and wasn't a wrap recipient.
        membership.apply(&self_signed_join(&d)).unwrap();
        let request = EpochCatchupRequest {
            requester: d.device_id(),
            known_epoch: 0,
        };
        // Any active peer holding the current epoch can answer — here, B.
        let response = handle_catchup_request(&b, &membership, &b_epoch2, &request).unwrap();
        let d_epoch2 = apply_catchup_response(&d, &b.x25519_public_bytes(), &response).unwrap();
        assert_eq!(d_epoch2, a_epoch2);

        // A removed device catching up is refused outright.
        let c_request = EpochCatchupRequest {
            requester: c.device_id(),
            known_epoch: 0,
        };
        assert!(matches!(
            handle_catchup_request(&b, &membership, &b_epoch2, &c_request),
            Err(RotationError::NotActiveMember)
        ));
    }

    #[test]
    fn leave_by_non_member_is_rejected() {
        let a = DeviceIdentity::generate();
        let b = DeviceIdentity::generate();
        let outsider = DeviceIdentity::generate();

        let mut membership = MembershipSet::new();
        membership.apply(&self_signed_join(&a)).unwrap();

        // `outsider` is not a member, so it cannot remove B (who also isn't a
        // member yet, but the point is the signature check rejects the remover).
        assert!(matches!(
            membership.apply(&signed_leave(&outsider, b.device_id())),
            Err(RotationError::NotActiveMember)
        ));
    }
}
