//! Device pairing (technical.md section 7). The request is the new device's
//! self-signed `MembershipOp::Join`. Trust comes from the human completing the
//! out-of-band exchange (QR, NFC), not from any pre-shared key.

use stash_crypto::{
    CryptoError, DeviceIdentity, aead_open, aead_seal, hkdf_derive, hmac_sha256_parts, random_nonce, verify_signature,
};
use stash_schema::{
    DevicePublicIdentity, EpochWrap, MailboxToken, MembershipOp, PairCode, PairResponse, RelayPairFrame, SealedBytes,
    wire,
};

use crate::rotation::{EpochState, MembershipSet, self_signed_join};

/// Where a pairing by code leaves frames for one side on the relay: the
/// joiner if `to_joiner`, else the inviter. It comes from the request's
/// secret, so only who saw the request can find them.
pub fn pair_channel_token(secret: &[u8; 32], to_joiner: bool) -> MailboxToken {
    hkdf_derive(secret, direction(b"stash-pair-token", to_joiner).as_slice())
}

/// Seals a frame for `pair_channel_token`, so the relay sees none of the
/// device ids in it.
pub fn seal_pair_frame(
    secret: &[u8; 32],
    to_joiner: bool,
    frame: &RelayPairFrame,
) -> Result<SealedBytes, PairingError> {
    let plaintext = wire::encode(frame).map_err(|_| PairingError::InvalidRequest)?;
    seal_under(
        &hkdf_derive(secret, &direction(b"stash-pair-frame", to_joiner)),
        &plaintext,
    )
}

/// `None` if it wasn't sealed with this secret for this side.
pub fn open_pair_frame(secret: &[u8; 32], to_joiner: bool, sealed: &SealedBytes) -> Option<RelayPairFrame> {
    let plaintext = open_under(&hkdf_derive(secret, &direction(b"stash-pair-frame", to_joiner)), sealed)?;
    wire::decode(&plaintext).ok()
}

/// Seals the response code shown when the two devices aren't on one relay.
pub fn seal_pair_code(secret: &[u8; 32], code: &PairCode) -> Result<SealedBytes, PairingError> {
    let plaintext = wire::encode(code).map_err(|_| PairingError::InvalidRequest)?;
    seal_under(&hkdf_derive(secret, b"stash-pair-code"), &plaintext)
}

/// `None` if it wasn't sealed with this secret. The response still has to be
/// checked, see `apply_pair_response`.
pub fn open_pair_code(secret: &[u8; 32], sealed: &SealedBytes) -> Option<PairCode> {
    wire::decode(&open_under(&hkdf_derive(secret, b"stash-pair-code"), sealed)?).ok()
}

fn direction(label: &[u8], to_joiner: bool) -> Vec<u8> {
    [label, if to_joiner { b":joiner" } else { b":invite" }].concat()
}

fn seal_under(key: &[u8; 32], plaintext: &[u8]) -> Result<SealedBytes, PairingError> {
    let nonce = random_nonce();
    let ciphertext = aead_seal(key, &nonce, plaintext)?;
    Ok(SealedBytes { nonce, ciphertext })
}

fn open_under(key: &[u8; 32], sealed: &SealedBytes) -> Option<Vec<u8>> {
    aead_open(key, &sealed.nonce, &sealed.ciphertext).ok()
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

/// The device in a pairing `Join`, once its self-signature checks out.
pub fn verified_join(join: &MembershipOp) -> Result<&DevicePublicIdentity, PairingError> {
    let MembershipOp::Join { device, signature } = join else {
        return Err(PairingError::InvalidRequest);
    };
    crate::rotation::verify_join(device, signature).map_err(|_| PairingError::InvalidRequest)?;
    Ok(device)
}

/// What the inviter of a nearby pairing sends before it sees the joiner's
/// nonce. It can't change its join or nonce afterwards, so it can't pick them
/// to make `short_code` come out the same as on a device it's impersonating.
pub fn pair_commitment(inviter: &DevicePublicIdentity, nonce: &[u8; 32]) -> [u8; 32] {
    hmac_sha256_parts(b"stash-pair-commit", &[&inviter.signing_bytes(), nonce])
}

/// The 6-digit code both users compare. Equal codes mean both devices saw the
/// same two identities, with a one-in-a-million chance of a lucky guess.
pub fn short_code(
    inviter: &DevicePublicIdentity,
    joiner: &DevicePublicIdentity,
    inviter_nonce: &[u8; 32],
    joiner_nonce: &[u8; 32],
) -> u32 {
    let digest = hmac_sha256_parts(
        b"stash-pair-code",
        &[
            &inviter.signing_bytes(),
            &joiner.signing_bytes(),
            inviter_nonce,
            joiner_nonce,
        ],
    );
    u32::from_be_bytes(digest[..4].try_into().unwrap()) % 1_000_000
}

/// Existing device's half. Does not touch membership: the caller applies
/// `request` like any other `Join`. The response carries `membership`'s
/// history so the new device learns every member, not just this one.
pub fn accept_pair_request(
    identity: &DeviceIdentity,
    epoch: &EpochState,
    membership: &MembershipSet,
    request: &MembershipOp,
) -> Result<PairResponse, PairingError> {
    let device = verified_join(request)?;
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
    let sender_device = verified_join(&response.sender_join)?;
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
    fn a_response_code_opens_only_with_the_request_secret() {
        let existing = DeviceIdentity::generate();
        let new_device = DeviceIdentity::generate();
        let epoch = EpochState {
            epoch: 1,
            secret: [1u8; 32],
        };
        let response =
            accept_pair_request(&existing, &epoch, &MembershipSet::new(), &self_signed_join(&new_device)).unwrap();
        let code = PairCode {
            response,
            relay: Some(stash_schema::PairRelay {
                url: "https://relay".to_string(),
                passphrase: Some("secret passphrase".to_string()),
            }),
        };

        let sealed = seal_pair_code(&[7u8; 32], &code).unwrap();
        assert_eq!(open_pair_code(&[7u8; 32], &sealed), Some(code));
        assert_eq!(open_pair_code(&[8u8; 32], &sealed), None);
        let id = new_device.device_id();
        assert!(!sealed.ciphertext.windows(id.len()).any(|w| w == id));
        assert!(!sealed.ciphertext.windows(17).any(|w| w == b"secret passphrase"));
    }

    #[test]
    fn each_side_of_a_pairing_by_code_has_its_own_mailbox_and_key() {
        let secret = [7u8; 32];
        assert_ne!(pair_channel_token(&secret, true), pair_channel_token(&secret, false));
        assert_ne!(pair_channel_token(&secret, true), pair_channel_token(&[8u8; 32], true));

        let frame = RelayPairFrame {
            attempt: [1u8; 16],
            frame: stash_schema::PairFrame::Confirm,
        };
        let sealed = seal_pair_frame(&secret, true, &frame).unwrap();
        assert_eq!(open_pair_frame(&secret, true, &sealed), Some(frame));
        assert_eq!(open_pair_frame(&secret, false, &sealed), None, "not the other side's");
        assert_eq!(open_pair_frame(&[8u8; 32], true, &sealed), None);
    }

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

    fn device(identity: &DeviceIdentity) -> DevicePublicIdentity {
        verified_join(&self_signed_join(identity)).unwrap().clone()
    }

    #[test]
    fn both_sides_get_the_same_short_code() {
        let (inviter, joiner) = (device(&DeviceIdentity::generate()), device(&DeviceIdentity::generate()));
        let code = short_code(&inviter, &joiner, &[1; 32], &[2; 32]);
        assert_eq!(code, short_code(&inviter, &joiner, &[1; 32], &[2; 32]));
        assert!(code < 1_000_000);
    }

    #[test]
    fn the_short_code_depends_on_both_devices_and_both_nonces() {
        let (inviter, joiner) = (device(&DeviceIdentity::generate()), device(&DeviceIdentity::generate()));
        let other = device(&DeviceIdentity::generate());
        let code = short_code(&inviter, &joiner, &[1; 32], &[2; 32]);
        // Each differs with odds of one in a million; these keys are fixed by the test run.
        assert_ne!(code, short_code(&other, &joiner, &[1; 32], &[2; 32]));
        assert_ne!(code, short_code(&inviter, &other, &[1; 32], &[2; 32]));
        assert_ne!(code, short_code(&inviter, &joiner, &[3; 32], &[2; 32]));
        assert_ne!(code, short_code(&inviter, &joiner, &[1; 32], &[3; 32]));
    }

    #[test]
    fn a_commitment_binds_the_device_and_the_nonce() {
        let (inviter, other) = (device(&DeviceIdentity::generate()), device(&DeviceIdentity::generate()));
        let commitment = pair_commitment(&inviter, &[1; 32]);
        assert_eq!(commitment, pair_commitment(&inviter, &[1; 32]));
        assert_ne!(commitment, pair_commitment(&other, &[1; 32]));
        assert_ne!(commitment, pair_commitment(&inviter, &[2; 32]));
    }

    #[test]
    fn a_join_with_a_bad_signature_is_not_verified() {
        let mut join = self_signed_join(&DeviceIdentity::generate());
        if let MembershipOp::Join { signature, .. } = &mut join {
            signature[0] ^= 1;
        }
        assert!(matches!(verified_join(&join), Err(PairingError::InvalidRequest)));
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
