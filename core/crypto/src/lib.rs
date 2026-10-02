//! stash-crypto: device identity and cryptographic primitives.
//!
//! - AEAD: ChaCha20-Poly1305 for authenticated encryption of item payloads,
//!   blobs, and epoch-key wraps.
//! - Signatures: Ed25519 for device identity (`DeviceIdentity`) and frame signing.
//! - Key agreement: X25519 for per-device epoch-key wrapping (technical.md section 9).
//! - Derivation: HKDF (epoch subkeys) and HMAC-SHA256 (blind mailbox tokens).
//!
//! This crate deals only in raw bytes and key-agreement primitives — it has no
//! opinion on wire formats (that's `stash-schema`) or protocol state machines
//! (that's `stash-crdt`).

use chacha20poly1305::{
    aead::{Aead, KeyInit},
    ChaCha20Poly1305, Key, Nonce,
};
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey as X25519Public, StaticSecret as X25519Secret};

pub type DeviceId = [u8; 32];

#[derive(Debug)]
pub enum CryptoError {
    /// AEAD seal/open failed (wrong key, tampered ciphertext, or wrong nonce).
    Aead,
    /// Signature verification failed, or a signature/key byte slice had the wrong shape.
    BadSignature,
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CryptoError::Aead => write!(f, "AEAD seal/open failed"),
            CryptoError::BadSignature => write!(f, "signature verification failed"),
        }
    }
}

impl std::error::Error for CryptoError {}

/// A device's full identity: an Ed25519 signing keypair (identity/authentication)
/// and a separate X25519 keypair (key agreement, used only for epoch-key
/// wrapping — see technical.md section 9). Kept distinct rather than converted
/// from one another, to avoid mixing signing and Diffie-Hellman key material.
pub struct DeviceIdentity {
    device_id: DeviceId,
    signing_key: SigningKey,
    x25519_secret: X25519Secret,
}

impl DeviceIdentity {
    /// Generates a fresh device identity. `rand::rng()` returns a thread-local
    /// CSPRNG (`rand_core::CryptoRng`, periodically reseeded from the OS).
    pub fn generate() -> Self {
        let mut rng = rand::rng();
        let signing_key = SigningKey::generate(&mut rng);
        let x25519_secret = X25519Secret::random_from_rng(&mut rng);
        let device_id = derive_device_id(&signing_key.verifying_key().to_bytes());
        Self {
            device_id,
            signing_key,
            x25519_secret,
        }
    }

    /// Reconstructs a device identity from its raw private key material —
    /// e.g. to reload it from wherever the caller keeps it (a platform
    /// keystore, an encrypted file, ...). This crate has no opinion on
    /// where that is or how it's protected; it only turns the bytes back
    /// into usable keys.
    pub fn from_secret_bytes(ed25519_seed: [u8; 32], x25519_secret: [u8; 32]) -> Self {
        let signing_key = SigningKey::from_bytes(&ed25519_seed);
        let x25519_secret = X25519Secret::from(x25519_secret);
        let device_id = derive_device_id(&signing_key.verifying_key().to_bytes());
        Self {
            device_id,
            signing_key,
            x25519_secret,
        }
    }

    /// This device's raw private key material, for the caller to persist
    /// wherever it keeps secrets — see `from_secret_bytes` for the inverse.
    pub fn to_secret_bytes(&self) -> ([u8; 32], [u8; 32]) {
        (self.signing_key.to_bytes(), self.x25519_secret.to_bytes())
    }

    pub fn device_id(&self) -> DeviceId {
        self.device_id
    }

    pub fn ed25519_public_bytes(&self) -> [u8; 32] {
        self.signing_key.verifying_key().to_bytes()
    }

    pub fn x25519_public_bytes(&self) -> [u8; 32] {
        X25519Public::from(&self.x25519_secret).to_bytes()
    }

    /// Signs a message with this device's Ed25519 identity key.
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing_key.sign(message).to_bytes()
    }

    /// Wraps `secret` for `recipient_x25519_public` via X25519 ECDH + HKDF +
    /// AEAD. Only the holder of the matching X25519 private key can unwrap it
    /// (see `unwrap_secret`). Returns `(nonce, ciphertext)`.
    pub fn wrap_secret(
        &self,
        recipient_x25519_public: &[u8; 32],
        secret: &[u8; 32],
    ) -> Result<([u8; 12], Vec<u8>), CryptoError> {
        let their_public = X25519Public::from(*recipient_x25519_public);
        let shared = self.x25519_secret.diffie_hellman(&their_public);
        let wrap_key = hkdf_derive(shared.as_bytes(), b"stash-epoch-wrap");
        let nonce = random_nonce();
        let ciphertext = aead_seal(&wrap_key, &nonce, secret)?;
        Ok((nonce, ciphertext))
    }

    /// Inverse of `wrap_secret`: unwraps a secret that `sender_x25519_public`
    /// wrapped for this device.
    pub fn unwrap_secret(
        &self,
        sender_x25519_public: &[u8; 32],
        nonce: &[u8; 12],
        ciphertext: &[u8],
    ) -> Result<[u8; 32], CryptoError> {
        let their_public = X25519Public::from(*sender_x25519_public);
        let shared = self.x25519_secret.diffie_hellman(&their_public);
        let wrap_key = hkdf_derive(shared.as_bytes(), b"stash-epoch-wrap");
        let plaintext = aead_open(&wrap_key, nonce, ciphertext)?;
        plaintext.try_into().map_err(|_| CryptoError::Aead)
    }

    /// Same X25519-ECDH-derived-key + AEAD construction as `wrap_secret`,
    /// generalized to arbitrary-length plaintext instead of a fixed 32-byte
    /// secret — for pairwise-sealing a whole message to one specific
    /// recipient (e.g. a stable "control channel" entry, see
    /// `stash_crdt::control`) rather than just wrapping a key. Uses a
    /// distinct HKDF label from `wrap_secret` so the two derived keys never
    /// collide even though they share the same ECDH input.
    pub fn wrap_bytes(&self, recipient_x25519_public: &[u8; 32], plaintext: &[u8]) -> Result<([u8; 12], Vec<u8>), CryptoError> {
        let their_public = X25519Public::from(*recipient_x25519_public);
        let shared = self.x25519_secret.diffie_hellman(&their_public);
        let key = hkdf_derive(shared.as_bytes(), b"stash-pairwise-wrap");
        let nonce = random_nonce();
        let ciphertext = aead_seal(&key, &nonce, plaintext)?;
        Ok((nonce, ciphertext))
    }

    /// Inverse of `wrap_bytes`. A successful decrypt is itself the
    /// authenticity proof: only someone holding `sender_x25519_public`'s
    /// matching private key could have produced a validly-tagged ciphertext
    /// under this exact pairwise key, so there's no separate signature to
    /// check — a spoofed sender simply fails to decrypt.
    pub fn unwrap_bytes(
        &self,
        sender_x25519_public: &[u8; 32],
        nonce: &[u8; 12],
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        let their_public = X25519Public::from(*sender_x25519_public);
        let shared = self.x25519_secret.diffie_hellman(&their_public);
        let key = hkdf_derive(shared.as_bytes(), b"stash-pairwise-wrap");
        aead_open(&key, nonce, ciphertext)
    }
}

/// `device_id = SHA-256(ed25519_public)`, per technical.md section 2.
pub fn derive_device_id(ed25519_public: &[u8; 32]) -> DeviceId {
    let mut hasher = Sha256::new();
    hasher.update(ed25519_public);
    hasher.finalize().into()
}

/// Verifies a detached Ed25519 signature.
pub fn verify_signature(
    ed25519_public: &[u8; 32],
    message: &[u8],
    signature: &[u8; 64],
) -> Result<(), CryptoError> {
    let verifying_key =
        VerifyingKey::from_bytes(ed25519_public).map_err(|_| CryptoError::BadSignature)?;
    let signature = ed25519_dalek::Signature::from_bytes(signature);
    verifying_key
        .verify(message, &signature)
        .map_err(|_| CryptoError::BadSignature)
}

pub fn aead_seal(key: &[u8; 32], nonce: &[u8; 12], plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let cipher = ChaCha20Poly1305::new(&Key::from(*key));
    cipher
        .encrypt(&Nonce::from(*nonce), plaintext)
        .map_err(|_| CryptoError::Aead)
}

pub fn aead_open(key: &[u8; 32], nonce: &[u8; 12], ciphertext: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let cipher = ChaCha20Poly1305::new(&Key::from(*key));
    cipher
        .decrypt(&Nonce::from(*nonce), ciphertext)
        .map_err(|_| CryptoError::Aead)
}

pub fn random_nonce() -> [u8; 12] {
    let mut nonce = [0u8; 12];
    rand::fill(&mut nonce);
    nonce
}

/// A fresh random 256-bit secret (e.g. a new epoch secret).
pub fn random_secret() -> [u8; 32] {
    let mut secret = [0u8; 32];
    rand::fill(&mut secret);
    secret
}

/// HKDF-SHA256 with no salt (the input key material is already high-entropy
/// key material, not a low-entropy password) and a domain-separating `info`.
pub fn hkdf_derive(ikm: &[u8], info: &[u8]) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(None, ikm);
    let mut okm = [0u8; 32];
    hk.expand(info, &mut okm)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    okm
}

/// HMAC-SHA256, used for blind mailbox token derivation (technical.md section 2).
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// Iteration count for `derive_relay_token` — in line with OWASP's 2023
/// guidance for PBKDF2-HMAC-SHA256 (600k). This runs once per relay
/// connection setup (the caller caches the result, e.g.
/// `MailboxClient::with_auth`), not per request, so the ~hundred-ms cost is
/// a deliberate one-time tax, not overhead on the hot path.
const RELAY_TOKEN_PBKDF2_ROUNDS: u32 = 600_000;

/// Fixed domain-separation salt, not a per-user random one: there's no
/// shared password database here to protect against a cross-user rainbow
/// table (a private relay's operator holds exactly one accepted token, not
/// a table of many users' hashes) — this only needs to stop a precomputed
/// table built against plain PBKDF2-HMAC-SHA256 in general from being
/// reusable against Stash specifically, the same reasoning behind every
/// other fixed `"stash-..."` label used for domain separation elsewhere in
/// this crate (`hkdf_derive`'s callers, `wrap_secret` vs `wrap_bytes`).
const RELAY_TOKEN_SALT: &[u8] = b"stash-relay-token-v1";

/// Derives a private relay's bearer-auth token from a human-chosen
/// passphrase. Deliberately symmetric and stateless: the relay operator
/// runs this same derivation once (however they generate their config —
/// see `server/DEPLOY.md`) and configures the *output* as an accepted
/// token; a connecting device runs it again from the passphrase a person
/// typed in. Neither side ever transmits or stores the passphrase itself —
/// only its derived output ever crosses the wire (as the `Authorization`
/// bearer value) or touches a config file. See technical.md section 2/9
/// for why this and `mailbox_token` deliberately use different
/// constructions (HMAC there, keyed by a group's rotating `mailbox_key`, vs
/// PBKDF2 here, stretching a low-entropy human passphrase against offline
/// brute force — different threat, different primitive).
pub fn derive_relay_token(passphrase: &[u8]) -> [u8; 32] {
    pbkdf2_hmac_sha256_single_block(passphrase, RELAY_TOKEN_SALT, RELAY_TOKEN_PBKDF2_ROUNDS)
}

/// Single-block PBKDF2-HMAC-SHA256 (RFC 8018 section 5.2): valid whenever
/// the requested output is no longer than the underlying HMAC's output (32
/// bytes here, exactly SHA-256's), which is the only case `derive_relay_token`
/// needs — implemented directly against the `hmac`/`sha2` this crate already
/// depends on rather than pulling in the `pbkdf2` crate, which as of writing
/// depends on an older `digest`/`hmac` major version than `hmac_sha256`/
/// `hkdf_derive` above already use. `rounds` is a parameter (rather than
/// baking `RELAY_TOKEN_PBKDF2_ROUNDS` in directly) purely so tests can check
/// correctness/determinism at a cheap round count without paying the real
/// ~hundred-ms production cost on every `cargo test` — `derive_relay_token`
/// itself always calls this with the real constant.
fn pbkdf2_hmac_sha256_single_block(passphrase: &[u8], salt: &[u8], rounds: u32) -> [u8; 32] {
    // Key the HMAC once and clone the keyed state per round: re-keying
    // (hashing the padded key) on every one of 600k rounds roughly doubled
    // the derivation's cost for nothing.
    let keyed = Hmac::<Sha256>::new_from_slice(passphrase).expect("HMAC accepts any key length");
    let hmac_with = |data: &[u8]| -> [u8; 32] {
        let mut mac = keyed.clone();
        mac.update(data);
        mac.finalize().into_bytes().into()
    };

    let mut salt_and_block_index = salt.to_vec();
    salt_and_block_index.extend_from_slice(&1u32.to_be_bytes()); // INT(1), big-endian

    let mut u = hmac_with(&salt_and_block_index);
    let mut token = u;

    for _ in 1..rounds {
        u = hmac_with(&u);
        for (t, u_byte) in token.iter_mut().zip(u.iter()) {
            *t ^= u_byte;
        }
    }
    token
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_survives_a_secret_bytes_roundtrip() {
        let original = DeviceIdentity::generate();
        let (ed25519_seed, x25519_secret) = original.to_secret_bytes();
        let restored = DeviceIdentity::from_secret_bytes(ed25519_seed, x25519_secret);

        assert_eq!(restored.device_id(), original.device_id());
        assert_eq!(restored.ed25519_public_bytes(), original.ed25519_public_bytes());
        assert_eq!(restored.x25519_public_bytes(), original.x25519_public_bytes());

        // Not just matching public bytes — the restored identity must
        // actually be able to sign/unwrap as the same device.
        let sig = restored.sign(b"still me");
        assert!(verify_signature(&original.ed25519_public_bytes(), b"still me", &sig).is_ok());
    }

    #[test]
    fn seal_open_roundtrip() {
        let key = random_secret();
        let nonce = random_nonce();
        let ciphertext = aead_seal(&key, &nonce, b"hello stash").unwrap();
        let plaintext = aead_open(&key, &nonce, &ciphertext).unwrap();
        assert_eq!(plaintext, b"hello stash");
    }

    #[test]
    fn tampered_ciphertext_fails_to_open() {
        let key = random_secret();
        let nonce = random_nonce();
        let mut ciphertext = aead_seal(&key, &nonce, b"hello stash").unwrap();
        *ciphertext.last_mut().unwrap() ^= 0xFF;
        assert!(aead_open(&key, &nonce, &ciphertext).is_err());
    }

    #[test]
    fn sign_verify_roundtrip() {
        let identity = DeviceIdentity::generate();
        let sig = identity.sign(b"membership op");
        assert!(verify_signature(&identity.ed25519_public_bytes(), b"membership op", &sig).is_ok());
        assert!(verify_signature(&identity.ed25519_public_bytes(), b"tampered", &sig).is_err());
    }

    #[test]
    fn wrap_unwrap_roundtrip() {
        let sender = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let secret = random_secret();

        let (nonce, ciphertext) = sender
            .wrap_secret(&recipient.x25519_public_bytes(), &secret)
            .unwrap();
        let recovered = recipient
            .unwrap_secret(&sender.x25519_public_bytes(), &nonce, &ciphertext)
            .unwrap();
        assert_eq!(recovered, secret);
    }

    #[test]
    fn wrap_bytes_unwrap_bytes_roundtrip_arbitrary_length() {
        let sender = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let message = b"a much longer message than a 32-byte secret, to prove length isn't fixed";

        let (nonce, ciphertext) = sender.wrap_bytes(&recipient.x25519_public_bytes(), message).unwrap();
        let recovered = recipient
            .unwrap_bytes(&sender.x25519_public_bytes(), &nonce, &ciphertext)
            .unwrap();
        assert_eq!(recovered, message);
    }

    #[test]
    fn wrap_bytes_and_wrap_secret_use_different_keys() {
        // Same ECDH input (same sender/recipient pair), but the two label
        // domains must never collide — a `wrap_secret` ciphertext shouldn't
        // open via `unwrap_bytes`, and vice versa.
        let sender = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let secret = random_secret();

        let (nonce, ciphertext) = sender.wrap_secret(&recipient.x25519_public_bytes(), &secret).unwrap();
        assert!(recipient
            .unwrap_bytes(&sender.x25519_public_bytes(), &nonce, &ciphertext)
            .is_err());
    }

    #[test]
    fn outsider_cannot_unwrap() {
        let sender = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let outsider = DeviceIdentity::generate();
        let secret = random_secret();

        let (nonce, ciphertext) = sender
            .wrap_secret(&recipient.x25519_public_bytes(), &secret)
            .unwrap();
        // outsider tries to unwrap a wrap that wasn't addressed to them
        let result = outsider.unwrap_secret(&sender.x25519_public_bytes(), &nonce, &ciphertext);
        assert!(result.is_err());
    }

    // These exercise `pbkdf2_hmac_sha256_single_block` directly at a cheap
    // round count — the property being tested (determinism, sensitivity to
    // the passphrase/salt) doesn't depend on the round count, and paying
    // `derive_relay_token`'s real ~hundred-ms production cost per test
    // would make `cargo test` noticeably slower for no added confidence.
    const TEST_ROUNDS: u32 = 10;

    #[test]
    fn pbkdf2_is_deterministic() {
        assert_eq!(
            pbkdf2_hmac_sha256_single_block(b"correct horse battery staple", RELAY_TOKEN_SALT, TEST_ROUNDS),
            pbkdf2_hmac_sha256_single_block(b"correct horse battery staple", RELAY_TOKEN_SALT, TEST_ROUNDS),
            "the relay operator and a connecting device must derive the same token from the same passphrase"
        );
    }

    #[test]
    fn pbkdf2_differs_for_different_passphrases() {
        assert_ne!(
            pbkdf2_hmac_sha256_single_block(b"correct horse battery staple", RELAY_TOKEN_SALT, TEST_ROUNDS),
            pbkdf2_hmac_sha256_single_block(b"incorrect horse battery staple", RELAY_TOKEN_SALT, TEST_ROUNDS),
        );
    }

    #[test]
    fn pbkdf2_differs_for_different_round_counts() {
        // Guards against an accidental no-op loop body: different rounds
        // must produce different output, not silently converge.
        assert_ne!(
            pbkdf2_hmac_sha256_single_block(b"passphrase", RELAY_TOKEN_SALT, 1),
            pbkdf2_hmac_sha256_single_block(b"passphrase", RELAY_TOKEN_SALT, 2),
        );
    }

    #[test]
    fn relay_token_round_count_meets_owasp_2023_pbkdf2_hmac_sha256_guidance() {
        // A cheap guard against silently weakening the production KDF cost
        // — deliberately not re-running `derive_relay_token` itself here
        // (that pays the real ~hundred-ms cost; this test doesn't need to).
        assert_eq!(RELAY_TOKEN_PBKDF2_ROUNDS, 600_000);
    }
}
