//! Device pairing (technical.md section 7). The request is the new device's
//! self-signed `MembershipOp::Join`. Trust comes from the human completing the
//! out-of-band exchange (QR, NFC), not from any pre-shared key.

use stash_crypto::{CryptoError, DeviceIdentity, hmac_sha256, verify_signature};
use stash_schema::{DeviceId, EpochWrap, MailboxToken, MembershipOp, PairResponse};

use crate::rotation::{EpochState, MembershipSet, self_signed_join};

/// Stable pairing-response address. Must differ from `control_token`, because
/// the control-channel drain would discard a `PairResponse` found there.
pub fn pair_response_token(device_id: &DeviceId) -> MailboxToken {
    hmac_sha256(device_id, b"stash-pairing-response")
}

#[derive(Debug)]
pub enum PairingError {
    /// Not a `Join`, or its self-signature didn't verify.
    InvalidRequest,
    BadSignature,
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

/// Existing device's half. Does not touch membership: the caller applies
/// `request` like any other `Join`. The response carries `membership`'s
/// history so the new device learns every member, not just this one.
pub fn accept_pair_request(
    identity: &DeviceIdentity,
    epoch: &EpochState,
    membership: &MembershipSet,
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
        members: membership.history(),
        epoch: epoch.epoch,
        wrap,
        signature: [0u8; 64],
    };
    response.signature = identity.sign(&response.signing_bytes());
    Ok(response)
}

/// New device's half. The caller applies the returned `sender_join` and
/// `response.members`, and adopts the epoch. Member ops are checked on apply.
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
    verify_signature(
        &sender_device.ed25519_public,
        &sender_device.signing_bytes(),
        sender_join_sig,
    )
    .map_err(|_| PairingError::InvalidRequest)?;
    verify_signature(
        &sender_device.ed25519_public,
        &response.signing_bytes(),
        &response.signature,
    )
    .map_err(|_| PairingError::BadSignature)?;

    if response.wrap.recipient != identity.device_id() {
        return Err(PairingError::WrongRecipient);
    }
    let secret = identity.unwrap_secret(
        &sender_device.x25519_public,
        &response.wrap.nonce,
        &response.wrap.ciphertext,
    )?;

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
        let response = accept_pair_request(&existing, &existing_epoch, &MembershipSet::new(), &request).unwrap();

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
        let response = accept_pair_request(&existing, &epoch, &MembershipSet::new(), &request).unwrap();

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
        let mut response = accept_pair_request(&existing, &epoch, &MembershipSet::new(), &request).unwrap();

        response.epoch = 999; // tamper with a signed field

        assert!(matches!(
            apply_pair_response(&requester, &response),
            Err(PairingError::BadSignature)
        ));
    }

    #[test]
    fn tampered_member_list_fails_signature_check() {
        let existing = DeviceIdentity::generate();
        let requester = DeviceIdentity::generate();
        let epoch = EpochState {
            epoch: 1,
            secret: [1u8; 32],
        };
        let request = self_signed_join(&requester);
        let mut response = accept_pair_request(&existing, &epoch, &MembershipSet::new(), &request).unwrap();

        response.members.push(self_signed_join(&DeviceIdentity::generate()));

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
            accept_pair_request(&existing, &epoch, &MembershipSet::new(), &bogus_request),
            Err(PairingError::InvalidRequest)
        ));
    }
}
