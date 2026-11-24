//! Device identity and crypto primitives: ChaCha20-Poly1305, Ed25519, X25519,
//! HKDF and HMAC-SHA256. Raw bytes only; no wire formats or protocol state.

pub mod chunked;

use chacha20poly1305::{
    ChaCha20Poly1305, Key, Nonce,
    aead::{Aead, KeyInit},
};
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey as X25519Public, StaticSecret as X25519Secret};

pub type DeviceId = [u8; 32];

#[derive(Debug)]
pub enum CryptoError {
    Aead,
    /// Verification failed or the key bytes were invalid.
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

/// Separate Ed25519 and X25519 keypairs, so signing and DH key material never mix.
pub struct DeviceIdentity {
    device_id: DeviceId,
    signing_key: SigningKey,
    x25519_secret: X25519Secret,
}

impl DeviceIdentity {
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

    /// Returns `(ed25519_seed, x25519_secret)`.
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

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing_key.sign(message).to_bytes()
    }

    /// The key for what `sender` seals for `recipient`. Both public keys go
    /// into the derivation, so the two directions of a pair use different
    /// keys and a message can't be handed back to its sender as the other's.
    fn pairwise_key(&self, their_public: &[u8; 32], label: &[u8], sending: bool) -> [u8; 32] {
        let shared = self.x25519_secret.diffie_hellman(&X25519Public::from(*their_public));
        let own_public = self.x25519_public_bytes();
        let (sender, recipient) = if sending {
            (&own_public, their_public)
        } else {
            (their_public, &own_public)
        };
        let info = [label, sender.as_slice(), recipient.as_slice()].concat();
        hkdf_derive(shared.as_bytes(), &info)
    }

    /// X25519 ECDH + HKDF + AEAD. Returns `(nonce, ciphertext)`.
    pub fn wrap_secret(
        &self,
        recipient_x25519_public: &[u8; 32],
        secret: &[u8; 32],
    ) -> Result<([u8; 12], Vec<u8>), CryptoError> {
        let wrap_key = self.pairwise_key(recipient_x25519_public, b"stash-epoch-wrap", true);
        let nonce = random_nonce();
        let ciphertext = aead_seal(&wrap_key, &nonce, secret)?;
        Ok((nonce, ciphertext))
    }

    pub fn unwrap_secret(
        &self,
        sender_x25519_public: &[u8; 32],
        nonce: &[u8; 12],
        ciphertext: &[u8],
    ) -> Result<[u8; 32], CryptoError> {
        let wrap_key = self.pairwise_key(sender_x25519_public, b"stash-epoch-wrap", false);
        let plaintext = aead_open(&wrap_key, nonce, ciphertext)?;
        plaintext.try_into().map_err(|_| CryptoError::Aead)
    }

    /// Where what `sender` sends `recipient` on the control channel waits.
    /// Only the two of them can compute it, and it never changes.
    pub fn control_token(&self, their_x25519_public: &[u8; 32], sending: bool) -> [u8; 32] {
        self.pairwise_key(their_x25519_public, b"stash-control-token", sending)
    }

    /// What a LAN receiver MACs its ack with: only it and the member that
    /// delivered can compute it, so an onlooker can't tell who acked.
    /// `acking` is true on the receiver's side.
    pub fn direct_ack_key(&self, their_x25519_public: &[u8; 32], acking: bool) -> [u8; 32] {
        self.pairwise_key(their_x25519_public, b"stash-direct-ack", acking)
    }

    /// Like `wrap_secret` for arbitrary plaintext. Uses a distinct HKDF label
    /// so its key never matches `wrap_secret`'s for the same ECDH input.
    pub fn wrap_bytes(
        &self,
        recipient_x25519_public: &[u8; 32],
        plaintext: &[u8],
    ) -> Result<([u8; 12], Vec<u8>), CryptoError> {
        let key = self.pairwise_key(recipient_x25519_public, b"stash-pairwise-wrap", true);
        let nonce = random_nonce();
        let ciphertext = aead_seal(&key, &nonce, plaintext)?;
        Ok((nonce, ciphertext))
    }

    /// A successful decrypt authenticates the sender, since only they share this pairwise key.
    pub fn unwrap_bytes(
        &self,
        sender_x25519_public: &[u8; 32],
        nonce: &[u8; 12],
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        let key = self.pairwise_key(sender_x25519_public, b"stash-pairwise-wrap", false);
        aead_open(&key, nonce, ciphertext)
    }
}

/// SHA-256 of the Ed25519 public key.
pub fn derive_device_id(ed25519_public: &[u8; 32]) -> DeviceId {
    let mut hasher = Sha256::new();
    hasher.update(ed25519_public);
    hasher.finalize().into()
}

pub fn verify_signature(ed25519_public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<(), CryptoError> {
    let verifying_key = VerifyingKey::from_bytes(ed25519_public).map_err(|_| CryptoError::BadSignature)?;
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

pub fn random_secret() -> [u8; 32] {
    let mut secret = [0u8; 32];
    rand::fill(&mut secret);
    secret
}

/// HKDF-SHA256 without salt, since `ikm` is already high-entropy. `info` separates domains.
pub fn hkdf_derive(ikm: &[u8], info: &[u8]) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(None, ikm);
    let mut okm = [0u8; 32];
    hk.expand(info, &mut okm)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    okm
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    hmac_sha256_parts(key, &[data])
}

/// `hmac_sha256` over the concatenation of `parts`, without copying them.
pub fn hmac_sha256_parts(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

/// Whether `tag` is `hmac_sha256_parts(key, parts)`, compared in constant time.
pub fn hmac_sha256_parts_matches(key: &[u8], parts: &[&[u8]], tag: &[u8; 32]) -> bool {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    for part in parts {
        mac.update(part);
    }
    mac.verify_slice(tag).is_ok()
}

/// OWASP 2023 guidance for PBKDF2-HMAC-SHA256. Runs once per relay connection setup.
const RELAY_TOKEN_PBKDF2_ROUNDS: u32 = 600_000;

/// Fixed domain-separation salt. A relay holds a single token, so per-user salts add nothing.
const RELAY_TOKEN_SALT: &[u8] = b"stash-relay-token-v1";

/// Derives a relay bearer token from a passphrase. The relay operator runs the
/// same derivation and configures the output, so the passphrase never leaves either side.
pub fn derive_relay_token(passphrase: &[u8]) -> [u8; 32] {
    pbkdf2_hmac_sha256_single_block(passphrase, RELAY_TOKEN_SALT, RELAY_TOKEN_PBKDF2_ROUNDS)
}

/// PBKDF2-HMAC-SHA256 for a single 32-byte output block (RFC 8018 section 5.2).
/// The `pbkdf2` crate depends on an older `hmac`/`digest` major version.
fn pbkdf2_hmac_sha256_single_block(passphrase: &[u8], salt: &[u8], rounds: u32) -> [u8; 32] {
    // Key once and clone per round; re-keying every round doubles the cost.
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

        let (nonce, ciphertext) = sender.wrap_secret(&recipient.x25519_public_bytes(), &secret).unwrap();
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
        let sender = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let secret = random_secret();

        let (nonce, ciphertext) = sender.wrap_secret(&recipient.x25519_public_bytes(), &secret).unwrap();
        assert!(
            recipient
                .unwrap_bytes(&sender.x25519_public_bytes(), &nonce, &ciphertext)
                .is_err()
        );
    }

    #[test]
    fn a_message_cannot_be_handed_back_to_its_sender() {
        let a = DeviceIdentity::generate();
        let b = DeviceIdentity::generate();
        let (nonce, ciphertext) = a.wrap_bytes(&b.x25519_public_bytes(), b"from a").unwrap();
        // As if B had sent it to A.
        assert!(a.unwrap_bytes(&b.x25519_public_bytes(), &nonce, &ciphertext).is_err());
        assert!(b.unwrap_bytes(&a.x25519_public_bytes(), &nonce, &ciphertext).is_ok());
    }

    #[test]
    fn outsider_cannot_unwrap() {
        let sender = DeviceIdentity::generate();
        let recipient = DeviceIdentity::generate();
        let outsider = DeviceIdentity::generate();
        let secret = random_secret();

        let (nonce, ciphertext) = sender.wrap_secret(&recipient.x25519_public_bytes(), &secret).unwrap();
        let result = outsider.unwrap_secret(&sender.x25519_public_bytes(), &nonce, &ciphertext);
        assert!(result.is_err());
    }

    // Cheap round count; the real one is slow.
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
        assert_ne!(
            pbkdf2_hmac_sha256_single_block(b"passphrase", RELAY_TOKEN_SALT, 1),
            pbkdf2_hmac_sha256_single_block(b"passphrase", RELAY_TOKEN_SALT, 2),
        );
    }

    #[test]
    fn relay_token_round_count_meets_owasp_2023_pbkdf2_hmac_sha256_guidance() {
        assert_eq!(RELAY_TOKEN_PBKDF2_ROUNDS, 600_000);
    }
}
