//! Device pairing: establishing a brand-new device's membership + current
//! epoch secret via an already-in-the-group device, over an out-of-band
//! channel (QR code, NFC, ...) — technical.md section 7's
//! `PAIR_REQUEST`/`PAIR_RESPONSE`.
//!
//! The request has no dedicated type: it's just the new device's own
//! self-signed `MembershipOp::Join` (`self_signed_join`) — scanned or
//! otherwise received by the existing device. This module is the
//! responding device's half (`accept_pair_request`) and the requesting
//! device's half for consuming the reply (`apply_pair_response`).
//!
//! Trust comes entirely from the out-of-band channel, not from any
//! pre-shared key: whoever the requester shows its `Join` to (or whoever's
//! `PairResponse` the requester scans back) is trusted because the *human*
//! completed that exchange physically, the same model as a messaging app's
//! "link new device" QR flow. Neither side authenticates the other against
//! any prior knowledge.

use stash_crypto::{hmac_sha256, verify_signature, CryptoError, DeviceIdentity};
use stash_schema::{DeviceId, EpochWrap, MailboxToken, MembershipOp, PairResponse};

use crate::rotation::{self_signed_join, EpochState};

/// A device's stable pairing-response rendezvous address. Deliberately
/// separate from `crate::control::control_token`'s general control channel:
/// that channel is drained wholesale by `stash_engine::sync::pull_and_apply_control`,
/// which would silently discard (and count as rejected) a `PairResponse`
/// sitting there if the two ever shared a token — this HMAC uses its own
/// domain string for exactly that reason. Computable from a device's public
/// id alone, same as `control_token` and for the same reason: the requester
/// isn't a member of anything yet when it needs this.
pub fn pair_response_token(device_id: &DeviceId) -> MailboxToken {
    hmac_sha256(device_id, b"stash-pairing-response")
}

#[derive(Debug)]
pub enum PairingError {
    /// The request/response wasn't a `Join`, or its self-signature over the
    /// device's own identity didn't verify.
    InvalidRequest,
    /// The response's outer signature didn't verify.
    BadSignature,
    /// The response's wrap was addressed to a different device.
    WrongRecipient,
    Crypto(CryptoError),
}

impl From<CryptoError> for PairingError {
    fn from(e: CryptoError) -> Self {
        PairingError::Crypto(e)
    }
}

impl std::fmt::Display for PairingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PairingError::InvalidRequest => write!(f, "invalid pairing request"),
            PairingError::BadSignature => write!(f, "pair response signature verification failed"),
            PairingError::WrongRecipient => write!(f, "pair response was wrapped for a different device"),
            PairingError::Crypto(e) => write!(f, "pairing crypto error: {e}"),
        }
    }
}

impl std::error::Error for PairingError {}

/// The existing device's half: verifies `request` (a scanned/received
/// `MembershipOp::Join`) and produces a `PairResponse` handing the new
/// device the current epoch secret.
///
/// Does *not* itself update any `MembershipSet` — the caller applies
/// `request` the normal way (so it converges to the rest of the group
/// exactly like any other `Join`, via the usual sync path) and sends the
/// returned response back over whatever out-of-band channel carried the
/// request.
pub fn accept_pair_request(
    identity: &DeviceIdentity,
    epoch: &EpochState,
    request: &MembershipOp,
) -> Result<PairResponse, PairingError> {
    let MembershipOp::Join { device, signature } = request else {
        return Err(PairingError::InvalidRequest);
    };
    verify_signature(&device.ed25519_public, &device.signing_bytes(), signature)
        .map_err(|_| PairingError::InvalidRequest)?;

    let (nonce, ciphertext) = identity.wrap_secret(&device.x25519_public, &epoch.secret)?;
    let wrap = EpochWrap {
        recipient: device.device_id,
        nonce,
        ciphertext,
    };

    let mut response = PairResponse {
        sender_join: self_signed_join(identity),
        epoch: epoch.epoch,
        wrap,
        signature: [0u8; 64],
    };
    response.signature = identity.sign(&response.signing_bytes());
    Ok(response)
}

/// The new device's half: verifies `response` and recovers the responder's
/// membership entry + the current epoch. Returns `(sender_join, epoch)` —
/// the caller applies `sender_join` to its own `MembershipSet` (alongside
/// its own self-join) and adopts `epoch` as current.
pub fn apply_pair_response(
    identity: &DeviceIdentity,
    response: &PairResponse,
) -> Result<(MembershipOp, EpochState), PairingError> {
    let MembershipOp::Join {
        device: sender_device,
        signature: sender_join_sig,
    } = &response.sender_join
    else {
        return Err(PairingError::InvalidRequest);
    };
    verify_signature(&sender_device.ed25519_public, &sender_device.signing_bytes(), sender_join_sig)
        .map_err(|_| PairingError::InvalidRequest)?;
    verify_signature(&sender_device.ed25519_public, &response.signing_bytes(), &response.signature)
        .map_err(|_| PairingError::BadSignature)?;

    if response.wrap.recipient != identity.device_id() {
        return Err(PairingError::WrongRecipient);
    }
    let secret = identity.unwrap_secret(&sender_device.x25519_public, &response.wrap.nonce, &response.wrap.ciphertext)?;

    Ok((
        response.sender_join.clone(),
        EpochState {
            epoch: response.epoch,
            secret,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_pairing_flow_converges_on_the_same_epoch() {
        let existing = DeviceIdentity::generate();
        let new_device = DeviceIdentity::generate();
        let existing_epoch = EpochState {
            epoch: 3,
            secret: [42u8; 32],
        };

        let request = self_signed_join(&new_device);
        let response = accept_pair_request(&existing, &existing_epoch, &request).unwrap();

        let (sender_join, adopted_epoch) = apply_pair_response(&new_device, &response).unwrap();
        assert_eq!(adopted_epoch, existing_epoch);
        assert_eq!(sender_join, self_signed_join(&existing));
    }

    #[test]
    fn response_wrapped_for_a_different_device_is_rejected() {
        let existing = DeviceIdentity::generate();
        let requester = DeviceIdentity::generate();
        let eavesdropper = DeviceIdentity::generate();
        let epoch = EpochState {
            epoch: 1,
            secret: [1u8; 32],
        };

        let request = self_signed_join(&requester);
        let response = accept_pair_request(&existing, &epoch, &request).unwrap();

        // A third device that somehow observes the response cannot apply it
        // as its own — the wrap simply isn't addressed to it.
        assert!(matches!(
            apply_pair_response(&eavesdropper, &response),
            Err(PairingError::WrongRecipient)
        ));
    }

    #[test]
    fn tampered_response_fails_signature_check() {
        let existing = DeviceIdentity::generate();
        let requester = DeviceIdentity::generate();
        let epoch = EpochState {
            epoch: 1,
            secret: [1u8; 32],
        };
        let request = self_signed_join(&requester);
        let mut response = accept_pair_request(&existing, &epoch, &request).unwrap();

        response.epoch = 999; // tamper with a signed field

        assert!(matches!(
            apply_pair_response(&requester, &response),
            Err(PairingError::BadSignature)
        ));
    }

    #[test]
    fn a_leave_op_is_not_a_valid_pair_request() {
        let existing = DeviceIdentity::generate();
        let epoch = EpochState {
            epoch: 1,
            secret: [1u8; 32],
        };
        let bogus_request = MembershipOp::Leave {
            device_id: [0u8; 32],
            removed_by: [0u8; 32],
            signature: [0u8; 64],
        };
        assert!(matches!(
            accept_pair_request(&existing, &epoch, &bogus_request),
            Err(PairingError::InvalidRequest)
        ));
    }
}
