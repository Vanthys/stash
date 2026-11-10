//! Membership convergence and epoch key rotation (technical.md section 9).

use std::collections::{HashMap, HashSet};

use stash_crypto::{CryptoError, DeviceIdentity, verify_signature};
use stash_schema::{
    DeviceId, DevicePublicIdentity, EpochCatchupRequest, EpochCatchupResponse, EpochRotate, EpochWrap, MembershipOp,
    leave_signing_bytes,
};

#[derive(Debug)]
pub enum RotationError {
    BadSignature,
    NotActiveMember,
    /// A join for a device that was removed. Rejoining takes a reset, which gives a new identity.
    Removed,
    /// A device id that isn't the hash of its key, or a second join with other keys.
    IdentityMismatch,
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
            RotationError::Removed => write!(f, "device was removed from the group"),
            RotationError::IdentityMismatch => write!(f, "device id and keys don't belong together"),
            RotationError::Crypto(e) => write!(f, "crypto error: {e}"),
        }
    }
}

impl std::error::Error for RotationError {}

/// Checks a join's self-signature and that its device id is the hash of its
/// signing key, so nobody can claim another device's id with keys of their own.
pub fn verify_join(device: &DevicePublicIdentity, signature: &[u8; 64]) -> Result<(), RotationError> {
    if stash_crypto::derive_device_id(&device.ed25519_public) != device.device_id {
        return Err(RotationError::IdentityMismatch);
    }
    verify_signature(&device.ed25519_public, &device.signing_bytes(), signature)
        .map_err(|_| RotationError::BadSignature)
}

pub fn self_signed_join(identity: &DeviceIdentity) -> MembershipOp {
    let device = DevicePublicIdentity {
        device_id: identity.device_id(),
        ed25519_public: identity.ed25519_public_bytes(),
        x25519_public: identity.x25519_public_bytes(),
    };
    let signature = identity.sign(&device.signing_bytes());
    MembershipOp::Join { device, signature }
}

pub fn signed_leave(identity: &DeviceIdentity, target: DeviceId) -> MembershipOp {
    let signature = identity.sign(&leave_signing_bytes(&target, &identity.device_id()));
    MembershipOp::Leave {
        device_id: target,
        removed_by: identity.device_id(),
        signature,
    }
}

/// Active devices. Converges without consensus: signature checks and idempotent apply.
/// Removal is permanent, so a late or replayed join can't bring a device back.
#[derive(Debug, Default)]
pub struct MembershipSet {
    members: HashMap<DeviceId, DevicePublicIdentity>,
    removed: HashSet<DeviceId>,
    /// Every verified join, including removed devices', for `history`.
    joins: HashMap<DeviceId, MembershipOp>,
    /// Applied leaves, in apply order.
    leaves: Vec<MembershipOp>,
}

impl MembershipSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Join` only proves key possession; admission is gated by out-of-band
    /// pairing. `Leave` requires `removed_by` to be an active member.
    pub fn apply(&mut self, op: &MembershipOp) -> Result<(), RotationError> {
        self.apply_op(op, false)
    }

    /// Like `apply`, for an op an active member vouches for, say inside its
    /// rotation, or one this device accepted before: a leave also counts if
    /// its remover was removed since. Whether that leave reached this device
    /// before or after the remover's own removal then makes no difference.
    pub fn apply_vouched(&mut self, op: &MembershipOp) -> Result<(), RotationError> {
        self.apply_op(op, true)
    }

    fn apply_op(&mut self, op: &MembershipOp, vouched: bool) -> Result<(), RotationError> {
        match op {
            MembershipOp::Join { device, signature } => {
                verify_join(device, signature)?;
                if self.removed.contains(&device.device_id) {
                    return Err(RotationError::Removed);
                }
                // The first join stands: a device can't swap its keys later.
                if self.identity(&device.device_id).is_some_and(|known| known != device) {
                    return Err(RotationError::IdentityMismatch);
                }
                self.members.insert(device.device_id, device.clone());
                self.joins.entry(device.device_id).or_insert_with(|| op.clone());
                Ok(())
            }
            MembershipOp::Leave {
                device_id,
                removed_by,
                signature,
            } => {
                let remover = if vouched {
                    self.identity(removed_by)
                } else {
                    self.members.get(removed_by)
                }
                .ok_or(RotationError::NotActiveMember)?;
                verify_signature(
                    &remover.ed25519_public,
                    &leave_signing_bytes(device_id, removed_by),
                    signature,
                )
                .map_err(|_| RotationError::BadSignature)?;
                self.members.remove(device_id);
                if self.removed.insert(*device_id) {
                    self.leaves.push(op.clone());
                }
                Ok(())
            }
        }
    }

    pub fn is_active(&self, device_id: &DeviceId) -> bool {
        self.members.contains_key(device_id)
    }

    pub fn is_removed(&self, device_id: &DeviceId) -> bool {
        self.removed.contains(device_id)
    }

    /// Ops that rebuild this set when applied in order to an empty one: every
    /// join, then the leaves in the order they were applied. Joins go first so
    /// each leave's remover is still a member when the leave is checked.
    pub fn history(&self) -> Vec<MembershipOp> {
        let mut joins: Vec<_> = self.joins.iter().collect();
        joins.sort_by_key(|(device_id, _)| **device_id);
        joins
            .into_iter()
            .map(|(_, op)| op.clone())
            .chain(self.leaves.iter().cloned())
            .collect()
    }

    /// Every applied leave, in apply order.
    pub fn leaves(&self) -> &[MembershipOp] {
        &self.leaves
    }

    pub fn get(&self, device_id: &DeviceId) -> Option<&DevicePublicIdentity> {
        self.members.get(device_id)
    }

    /// Like `get`, but also finds removed devices, so they can be told.
    pub fn identity(&self, device_id: &DeviceId) -> Option<&DevicePublicIdentity> {
        self.members.get(device_id).or_else(|| match self.joins.get(device_id) {
            Some(MembershipOp::Join { device, .. }) => Some(device),
            _ => None,
        })
    }

    pub fn active_members(&self) -> impl Iterator<Item = &DevicePublicIdentity> {
        self.members.values()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpochState {
    pub epoch: u64,
    pub secret: [u8; 32],
}

impl EpochState {
    pub fn content_key(&self) -> [u8; 32] {
        stash_crypto::hkdf_derive(&self.secret, b"stash-content")
    }

    /// Separate HKDF label from `content_key`, so mailbox tokens leak nothing about content encryption.
    pub fn mailbox_key(&self) -> [u8; 32] {
        stash_crypto::hkdf_derive(&self.secret, b"stash-mailbox")
    }

    /// Proves holding the epoch secret on the LAN. Separate label again.
    pub fn lan_key(&self) -> [u8; 32] {
        stash_crypto::hkdf_derive(&self.secret, b"stash-lan")
    }

    /// What `device_id` advertises over mDNS during `hour` (Unix time / 3600).
    /// Members can match it to the device; anyone else sees random bytes that
    /// change every hour and every epoch.
    pub fn presence_token(&self, device_id: &DeviceId, hour: u64) -> [u8; 32] {
        stash_crypto::hmac_sha256_parts(
            &self.lan_key(),
            &[b"presence:", device_id, &self.epoch.to_be_bytes(), &hour.to_be_bytes()],
        )
    }

    /// Per-epoch address; any member can compute it, the relay can't link it to a device.
    pub fn mailbox_token(&self, device_id: &DeviceId) -> stash_schema::MailboxToken {
        let mut data = Vec::with_capacity(8 + 32 + 8);
        data.extend_from_slice(b"mailbox:");
        data.extend_from_slice(device_id);
        data.extend_from_slice(&self.epoch.to_be_bytes());
        stash_crypto::hmac_sha256(&self.mailbox_key(), &data)
    }
}

#[derive(Debug)]
pub enum RotationOutcome {
    Included(EpochState),
    /// No wrap for this device: it was removed.
    Excluded,
    /// Not newer than the current epoch, e.g. a late second copy. Ignored.
    Stale,
}

/// Wraps a fresh epoch secret for every active member. The caller applies
/// the removal to `membership` first: the rotation carries every leave in it.
pub fn initiate_rotation(
    identity: &DeviceIdentity,
    membership: &MembershipSet,
    next_epoch: u64,
) -> Result<(EpochRotate, EpochState), RotationError> {
    let secret = stash_crypto::random_secret();

    let mut wraps = Vec::new();
    for member in membership.active_members() {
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
        leaves: membership.leaves().to_vec(),
        wraps,
        signature: [0u8; 64],
    };
    rotate.signature = identity.sign(&rotate.signing_bytes());

    Ok((
        rotate,
        EpochState {
            epoch: next_epoch,
            secret,
        },
    ))
}

/// Whether an active member signed `rotate`.
pub fn verify_rotation(membership: &MembershipSet, rotate: &EpochRotate) -> Result<(), RotationError> {
    let initiator = membership
        .get(&rotate.initiator)
        .ok_or(RotationError::NotActiveMember)?;
    verify_signature(&initiator.ed25519_public, &rotate.signing_bytes(), &rotate.signature)
        .map_err(|_| RotationError::BadSignature)
}

/// The caller applies `rotate.leaves` to `membership` first.
pub fn apply_rotation(
    identity: &DeviceIdentity,
    membership: &MembershipSet,
    rotate: &EpochRotate,
) -> Result<RotationOutcome, RotationError> {
    verify_rotation(membership, rotate)?;
    let initiator = membership
        .get(&rotate.initiator)
        .ok_or(RotationError::NotActiveMember)?;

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

/// Wraps the current epoch secret for an active member that missed a rotation.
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

pub fn apply_catchup_response(
    identity: &DeviceIdentity,
    responder_x25519_public: &[u8; 32],
    response: &EpochCatchupResponse,
) -> Result<EpochState, RotationError> {
    let secret = identity.unwrap_secret(responder_x25519_public, &response.wrap.nonce, &response.wrap.ciphertext)?;
    Ok(EpochState {
        epoch: response.epoch,
        secret,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_tokens_change_with_device_hour_and_epoch() {
        let epoch = EpochState {
            epoch: 1,
            secret: [7u8; 32],
        };
        let next = EpochState {
            epoch: 2,
            secret: [8u8; 32],
        };
        let token = epoch.presence_token(&[1u8; 32], 10);
        assert_eq!(token, epoch.presence_token(&[1u8; 32], 10));
        assert_ne!(token, epoch.presence_token(&[2u8; 32], 10));
        assert_ne!(token, epoch.presence_token(&[1u8; 32], 11));
        assert_ne!(token, next.presence_token(&[1u8; 32], 10));
    }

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

    #[test]
    fn full_membership_and_rotation_flow() {
        let a = DeviceIdentity::generate();
        let b = DeviceIdentity::generate();
        let c = DeviceIdentity::generate();
        let d = DeviceIdentity::generate();

        // 9.1: A, B, C join.
        let mut membership = MembershipSet::new();
        membership.apply(&self_signed_join(&a)).unwrap();
        membership.apply(&self_signed_join(&b)).unwrap();
        membership.apply(&self_signed_join(&c)).unwrap();
        assert!(membership.is_active(&c.device_id()));

        // 9.2: A removes C and rotates to epoch 2.
        membership.apply(&signed_leave(&a, c.device_id())).unwrap();
        assert!(!membership.is_active(&c.device_id()));

        let (rotate, a_epoch2) = initiate_rotation(&a, &membership, 2).unwrap();
        assert_eq!(rotate.leaves, vec![signed_leave(&a, c.device_id())]);
        assert_eq!(rotate.wraps.len(), 2); // A and B, not C

        let b_outcome = apply_rotation(&b, &membership, &rotate).unwrap();
        let b_epoch2 = match b_outcome {
            RotationOutcome::Included(state) => state,
            _ => panic!("B should be included in the new epoch"),
        };
        assert_eq!(b_epoch2, a_epoch2);

        let c_outcome = apply_rotation(&c, &membership, &rotate).unwrap();
        assert!(matches!(c_outcome, RotationOutcome::Excluded));

        // 9.4: D joins after the rotation and wasn't a wrap recipient.
        membership.apply(&self_signed_join(&d)).unwrap();
        let request = EpochCatchupRequest {
            requester: d.device_id(),
            known_epoch: 0,
        };
        let response = handle_catchup_request(&b, &membership, &b_epoch2, &request).unwrap();
        let d_epoch2 = apply_catchup_response(&d, &b.x25519_public_bytes(), &response).unwrap();
        assert_eq!(d_epoch2, a_epoch2);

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
    fn a_removed_device_cannot_rejoin() {
        let a = DeviceIdentity::generate();
        let c = DeviceIdentity::generate();
        let mut membership = MembershipSet::new();
        membership.apply(&self_signed_join(&a)).unwrap();
        membership.apply(&self_signed_join(&c)).unwrap();
        membership.apply(&signed_leave(&a, c.device_id())).unwrap();

        assert!(matches!(
            membership.apply(&self_signed_join(&c)),
            Err(RotationError::Removed)
        ));
        assert!(!membership.is_active(&c.device_id()));
        assert!(membership.is_removed(&c.device_id()));
    }

    #[test]
    fn history_rebuilds_the_same_set_even_when_a_remover_was_removed_later() {
        let a = DeviceIdentity::generate();
        let b = DeviceIdentity::generate();
        let c = DeviceIdentity::generate();
        let mut membership = MembershipSet::new();
        for identity in [&a, &b, &c] {
            membership.apply(&self_signed_join(identity)).unwrap();
        }
        // B removes C, then A removes B.
        membership.apply(&signed_leave(&b, c.device_id())).unwrap();
        membership.apply(&signed_leave(&a, b.device_id())).unwrap();

        let mut rebuilt = MembershipSet::new();
        for op in membership.history() {
            rebuilt.apply(&op).unwrap();
        }
        let active: Vec<_> = rebuilt.active_members().map(|d| d.device_id).collect();
        assert_eq!(active, vec![a.device_id()]);
        assert!(rebuilt.is_removed(&b.device_id()) && rebuilt.is_removed(&c.device_id()));
    }

    #[test]
    fn a_join_under_another_devices_id_is_rejected() {
        let b = DeviceIdentity::generate();
        let evil = DeviceIdentity::generate();
        let mut membership = MembershipSet::new();
        membership.apply(&self_signed_join(&b)).unwrap();

        let device = DevicePublicIdentity {
            device_id: b.device_id(),
            ed25519_public: evil.ed25519_public_bytes(),
            x25519_public: evil.x25519_public_bytes(),
        };
        let signature = evil.sign(&device.signing_bytes());
        assert!(matches!(
            membership.apply(&MembershipOp::Join { device, signature }),
            Err(RotationError::IdentityMismatch)
        ));
        assert_eq!(
            membership.get(&b.device_id()).unwrap().ed25519_public,
            b.ed25519_public_bytes()
        );
    }

    #[test]
    fn a_second_join_cannot_swap_a_devices_encryption_key() {
        let b = DeviceIdentity::generate();
        let mut membership = MembershipSet::new();
        membership.apply(&self_signed_join(&b)).unwrap();

        let device = DevicePublicIdentity {
            device_id: b.device_id(),
            ed25519_public: b.ed25519_public_bytes(),
            x25519_public: DeviceIdentity::generate().x25519_public_bytes(),
        };
        let signature = b.sign(&device.signing_bytes());
        assert!(matches!(
            membership.apply(&MembershipOp::Join { device, signature }),
            Err(RotationError::IdentityMismatch)
        ));
        // The same join again is fine.
        membership.apply(&self_signed_join(&b)).unwrap();
    }

    #[test]
    fn a_vouched_leave_counts_after_its_remover_was_removed() {
        let a = DeviceIdentity::generate();
        let b = DeviceIdentity::generate();
        let c = DeviceIdentity::generate();
        let mut membership = MembershipSet::new();
        for identity in [&a, &b, &c] {
            membership.apply(&self_signed_join(identity)).unwrap();
        }
        // This device heard that A removed B before it heard that B had removed C.
        membership.apply(&signed_leave(&a, b.device_id())).unwrap();
        let late = signed_leave(&b, c.device_id());
        assert!(matches!(membership.apply(&late), Err(RotationError::NotActiveMember)));
        membership.apply_vouched(&late).unwrap();
        assert!(membership.is_removed(&c.device_id()));
    }

    #[test]
    fn leave_by_non_member_is_rejected() {
        let a = DeviceIdentity::generate();
        let b = DeviceIdentity::generate();
        let outsider = DeviceIdentity::generate();

        let mut membership = MembershipSet::new();
        membership.apply(&self_signed_join(&a)).unwrap();

        assert!(matches!(
            membership.apply(&signed_leave(&outsider, b.device_id())),
            Err(RotationError::NotActiveMember)
        ));
    }
}
