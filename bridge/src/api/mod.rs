//! Thin FRB adapter over `stash_session::Session`: converts ids,
//! views and errors, and exposes its events as one `StashEvent` stream.
//! No domain logic here.

pub mod attachments;
pub mod items;
pub mod members;
pub mod pairing;
pub mod syncing;
pub mod thumbnails;
pub mod types;

pub use types::*;

use std::path::PathBuf;

use crate::frb_generated::StreamSink;
use stash_session::{BlobId, DeviceId, DeviceIdentity, GroupId, ItemId, Session, SessionConfig, SessionError, Start};

#[derive(Debug, Clone)]
pub struct ApiError {
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for ApiError {}

impl From<SessionError> for ApiError {
    fn from(e: SessionError) -> Self {
        err(e)
    }
}

fn err(e: impl std::fmt::Display) -> ApiError {
    ApiError { message: e.to_string() }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock is before the Unix epoch")
        .as_millis() as u64
}

fn to_item_id(bytes: Vec<u8>) -> Result<ItemId, ApiError> {
    bytes
        .try_into()
        .map_err(|v: Vec<u8>| err(format!("item id must be 16 bytes, got {}", v.len())))
}

fn to_blob_id(bytes: Vec<u8>) -> Result<BlobId, ApiError> {
    bytes
        .try_into()
        .map_err(|v: Vec<u8>| err(format!("blob id must be 32 bytes, got {}", v.len())))
}

fn to_group_id(bytes: Vec<u8>) -> Result<GroupId, ApiError> {
    bytes
        .try_into()
        .map_err(|v: Vec<u8>| err(format!("group id must be 16 bytes, got {}", v.len())))
}

fn to_device_id(bytes: Vec<u8>) -> Result<DeviceId, ApiError> {
    bytes
        .try_into()
        .map_err(|v: Vec<u8>| err(format!("device id must be 32 bytes, got {}", v.len())))
}

/// A device's private keys. The caller must persist them and pass them back on every launch.
#[derive(Debug, Clone)]
pub struct IdentitySecretBytes {
    pub ed25519_seed: Vec<u8>,
    pub x25519_secret: Vec<u8>,
}

fn build_identity(ed25519_seed: Vec<u8>, x25519_secret: Vec<u8>) -> Result<DeviceIdentity, ApiError> {
    let seed: [u8; 32] = ed25519_seed
        .try_into()
        .map_err(|_| err("ed25519 seed must be 32 bytes"))?;
    let secret: [u8; 32] = x25519_secret
        .try_into()
        .map_err(|_| err("x25519 secret must be 32 bytes"))?;
    Ok(DeviceIdentity::from_secret_bytes(seed, secret))
}

/// The wire protocol version.
pub fn protocol_version() -> u32 {
    stash_session::PROTOCOL_VERSION
}

/// A fresh id for `StashHandle::item_add`'s `group_id`.
pub fn new_group_id() -> Vec<u8> {
    stash_session::new_item_id().to_vec()
}

/// Owns all state. Dart only sees snapshots and the `StashEvent` stream.
pub struct StashHandle {
    session: Session,
}

impl StashHandle {
    async fn start(
        start: Start,
        ed25519_seed: Vec<u8>,
        x25519_secret: Vec<u8>,
        data_dir: String,
        storage_key: Vec<u8>,
        relay_url: Option<String>,
        relay_passphrase: Option<String>,
    ) -> Result<Self, ApiError> {
        let config = SessionConfig {
            identity: build_identity(ed25519_seed, x25519_secret)?,
            data_dir: PathBuf::from(data_dir),
            storage_key: storage_key
                .try_into()
                .map_err(|_| err("storage key must be 32 bytes"))?,
            relay_url,
            relay_passphrase,
        };
        Ok(Self {
            session: Session::open(config, start).await?,
        })
    }

    // --- Identity & lifecycle -------------------------------------------

    pub fn generate_identity() -> IdentitySecretBytes {
        let (ed25519_seed, x25519_secret) = DeviceIdentity::generate().to_secret_bytes();
        IdentitySecretBytes {
            ed25519_seed: ed25519_seed.to_vec(),
            x25519_secret: x25519_secret.to_vec(),
        }
    }

    /// Starts a new single-device stash. `storage_key` (32 bytes) encrypts local data
    /// at rest. `relay_url: None` means no relay. `relay_passphrase` is only for a private relay.
    pub async fn create_new(
        ed25519_seed: Vec<u8>,
        x25519_secret: Vec<u8>,
        data_dir: String,
        storage_key: Vec<u8>,
        relay_url: Option<String>,
        relay_passphrase: Option<String>,
    ) -> Result<Self, ApiError> {
        Self::start(
            Start::Genesis,
            ed25519_seed,
            x25519_secret,
            data_dir,
            storage_key,
            relay_url,
            relay_passphrase,
        )
        .await
    }

    /// Starts a device that hasn't joined a group yet.
    pub async fn start_unpaired(
        ed25519_seed: Vec<u8>,
        x25519_secret: Vec<u8>,
        data_dir: String,
        storage_key: Vec<u8>,
        relay_url: Option<String>,
        relay_passphrase: Option<String>,
    ) -> Result<Self, ApiError> {
        Self::start(
            Start::Unpaired,
            ed25519_seed,
            x25519_secret,
            data_dir,
            storage_key,
            relay_url,
            relay_passphrase,
        )
        .await
    }

    /// A wrong `storage_key` returns an error. A wrong `relay_passphrase` only shows up later as sync failures.
    pub async fn open(
        ed25519_seed: Vec<u8>,
        x25519_secret: Vec<u8>,
        data_dir: String,
        storage_key: Vec<u8>,
        relay_url: Option<String>,
        relay_passphrase: Option<String>,
    ) -> Result<Self, ApiError> {
        Self::start(
            Start::Existing,
            ed25519_seed,
            x25519_secret,
            data_dir,
            storage_key,
            relay_url,
            relay_passphrase,
        )
        .await
    }

    /// Must stay `async`: `#[frb(sync)]` runs without a Tokio runtime, so `tokio::spawn` would panic.
    pub async fn subscribe_events(&self, sink: StreamSink<StashEvent>) {
        let mut events = self.session.subscribe();
        let me = self.session.device_id().await;
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(event) => {
                        if sink.add(StashEvent::from_session(event, me)).is_err() {
                            break; // Dart side unsubscribed / stream closed.
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                }
            }
        });
    }
}

#[cfg(test)]
mod tests;
