//! The engine's error types.

use stash_crdt::{ControlError, EnvelopeError, PairingError, RotationError};
use stash_crypto::CryptoError;
use stash_schema::MAX_INLINE_TEXT;
use stash_storage::StorageError;

#[derive(Debug)]
pub enum OpenError {
    Storage(StorageError),
    Io(std::io::Error),
}

impl From<StorageError> for OpenError {
    fn from(e: StorageError) -> Self {
        OpenError::Storage(e)
    }
}

impl From<std::io::Error> for OpenError {
    fn from(e: std::io::Error) -> Self {
        OpenError::Io(e)
    }
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Storage(e) => write!(f, "item log storage error: {e}"),
            OpenError::Io(e) => write!(f, "blob storage error: {e}"),
        }
    }
}

impl std::error::Error for OpenError {}

#[derive(Debug)]
pub enum AttachmentError {
    NoBlobStore,
    Io(std::io::Error),
    /// The ciphertext isn't on this device yet. Fetch it into the blob
    /// store, then retry.
    BlobMissing,
    Crypto(CryptoError),
    /// Damaged or incomplete.
    Corrupt,
}

impl From<std::io::Error> for AttachmentError {
    fn from(e: std::io::Error) -> Self {
        AttachmentError::Io(e)
    }
}

impl From<CryptoError> for AttachmentError {
    fn from(e: CryptoError) -> Self {
        AttachmentError::Crypto(e)
    }
}

impl std::fmt::Display for AttachmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AttachmentError::NoBlobStore => write!(f, "this engine has no local blob store configured"),
            AttachmentError::Io(e) => write!(f, "blob I/O error: {e}"),
            AttachmentError::BlobMissing => write!(f, "referenced blob is not present locally"),
            AttachmentError::Crypto(e) => write!(f, "attachment crypto error: {e}"),
            AttachmentError::Corrupt => write!(f, "the attachment is damaged or incomplete"),
        }
    }
}

impl std::error::Error for AttachmentError {}

#[derive(Debug)]
pub enum EditError {
    NotFound,
    /// Attachments are fixed once sent, so long text can't move into one.
    TextTooLong,
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EditError::NotFound => write!(f, "the item no longer exists"),
            EditError::TextTooLong => write!(
                f,
                "text is too long to edit, the limit is {} KB",
                MAX_INLINE_TEXT / 1024
            ),
        }
    }
}

impl std::error::Error for EditError {}

#[derive(Debug)]
pub enum EngineError {
    NoEpoch,
    Rotation(RotationError),
    Envelope(EnvelopeError),
    Pairing(PairingError),
    Control(ControlError),
}

impl From<RotationError> for EngineError {
    fn from(e: RotationError) -> Self {
        EngineError::Rotation(e)
    }
}

impl From<EnvelopeError> for EngineError {
    fn from(e: EnvelopeError) -> Self {
        EngineError::Envelope(e)
    }
}

impl From<PairingError> for EngineError {
    fn from(e: PairingError) -> Self {
        EngineError::Pairing(e)
    }
}

impl From<ControlError> for EngineError {
    fn from(e: ControlError) -> Self {
        EngineError::Control(e)
    }
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::NoEpoch => write!(f, "this engine has no current epoch"),
            EngineError::Rotation(e) => write!(f, "{e}"),
            EngineError::Envelope(e) => write!(f, "{e}"),
            EngineError::Pairing(e) => write!(f, "{e}"),
            EngineError::Control(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for EngineError {}
