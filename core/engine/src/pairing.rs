//! Pairing a new device, and sealing bytes for a single device.

use stash_crdt::{
    PairingError, accept_pair_request as crdt_accept_pair_request, apply_pair_response as crdt_apply_pair_response,
};
use stash_schema::{DeviceId, DevicePublicIdentity, MembershipOp, PairRequest, PairResponse, SealedBytes};

use crate::{Engine, EngineError};

impl Engine {
    /// What this device shows to join, with a new secret each time. The
    /// caller keeps the secret for as long as it accepts answers to it.
    pub fn pair_request(&self, now_ms: u64) -> PairRequest {
        PairRequest {
            join: self.own_join_op(),
            secret: stash_crypto::random_secret(),
            created_at: now_ms,
        }
    }

    /// Existing device's half. The join still has to be broadcast to the
    /// rest of the group through normal sync.
    pub fn accept_pair_request(&mut self, request: &MembershipOp) -> Result<PairResponse, EngineError> {
        self.apply_membership_op(request)?;
        let epoch = self.epoch.as_ref().ok_or(EngineError::NoEpoch)?;
        Ok(crdt_accept_pair_request(
            &self.identity,
            epoch,
            &self.membership,
            request,
        )?)
    }

    /// Encrypts `plaintext` for `recipient` alone, e.g. the relay settings for
    /// a device joining nearby.
    pub fn seal_for_device(
        &self,
        recipient: &DevicePublicIdentity,
        plaintext: &[u8],
    ) -> Result<SealedBytes, EngineError> {
        let (nonce, ciphertext) = self
            .identity
            .wrap_bytes(&recipient.x25519_public, plaintext)
            .map_err(PairingError::Crypto)?;
        Ok(SealedBytes { nonce, ciphertext })
    }

    /// Opens what `sender` sealed with `seal_for_device`. Success also shows
    /// it came from `sender`.
    pub fn open_from_device(
        &self,
        sender: &DevicePublicIdentity,
        sealed: &SealedBytes,
    ) -> Result<Vec<u8>, EngineError> {
        Ok(self
            .identity
            .unwrap_bytes(&sender.x25519_public, &sealed.nonce, &sealed.ciphertext)
            .map_err(PairingError::Crypto)?)
    }

    /// The key that MACs LAN acks between this device and `member`, see
    /// `direct::serve` and `direct::deliver`; `acking` on the receiver's side.
    /// `None` if it isn't a member.
    pub fn direct_ack_key(&self, member: &DeviceId, acking: bool) -> Option<[u8; 32]> {
        let member = self.membership.get(member)?;
        Some(self.identity.direct_ack_key(&member.x25519_public, acking))
    }

    /// An active member's signing key, to check what it signs.
    pub fn member_key(&self, device_id: &DeviceId) -> Option<[u8; 32]> {
        self.membership.get(device_id).map(|d| d.ed25519_public)
    }

    /// Whether `apply_pair_response` would accept `response`, without applying it.
    pub fn check_pair_response(&self, response: &PairResponse) -> Result<(), EngineError> {
        crdt_apply_pair_response(&self.identity, response)?;
        Ok(())
    }

    /// New device's half: adopts the responder's members and its epoch.
    pub fn apply_pair_response(&mut self, response: &PairResponse) -> Result<(), EngineError> {
        let (sender_join, epoch_state) = crdt_apply_pair_response(&self.identity, response)?;
        self.apply_membership_op(&sender_join)?;
        for op in &response.members {
            // Includes our own join. One bad op shouldn't cost the others.
            if let Err(e) = self.apply_membership_op(op) {
                log::warn!("skipped a membership op from the pair response: {e}");
            }
        }
        self.set_epoch(epoch_state);
        Ok(())
    }
}
