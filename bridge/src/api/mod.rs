//! Thin FRB adapter over `stash_session::Session`: converts ids,
//! views and errors, and exposes its events as one `StashEvent` stream.
//! No domain logic here.

pub mod attachments;
pub mod audio;
pub mod items;
pub mod logging;
pub mod members;
pub mod pairing;
pub mod syncing;
pub mod thumbnails;
pub mod tray;
pub mod types;
pub mod updates;

pub use types::*;

use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use crate::frb_generated::StreamSink;
use flutter_rust_bridge::frb;
use stash_session::{
    BlobId, DeviceId, DeviceIdentity, GroupId, ItemId, Relay, Session, SessionConfig, SessionError, Start,
};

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

/// Ids cross to Dart as standard base64, so they compare and key maps as
/// plain strings, and match what the app already stores.
fn id_string(id: &[u8]) -> String {
    BASE64.encode(id)
}

fn parse_id<const N: usize>(what: &str, id: &str) -> Result<[u8; N], ApiError> {
    let bytes = BASE64
        .decode(id)
        .map_err(|_| err(format!("{what} id is not base64: {id:?}")))?;
    bytes
        .try_into()
        .map_err(|v: Vec<u8>| err(format!("{what} id must be {N} bytes, got {}", v.len())))
}

fn to_item_id(id: String) -> Result<ItemId, ApiError> {
    parse_id("item", &id)
}

fn to_blob_id(id: String) -> Result<BlobId, ApiError> {
    parse_id("blob", &id)
}

fn to_group_id(id: String) -> Result<GroupId, ApiError> {
    parse_id("group", &id)
}

fn to_device_id(id: String) -> Result<DeviceId, ApiError> {
    parse_id("device", &id)
}

fn to_relay(url: Option<String>, passphrase: Option<String>) -> Option<Relay> {
    url.map(|url| Relay { url, passphrase })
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

/// The token a relay passphrase stands for, as hex, to check it against the
/// relay's `/health` before using it. The derivation is slow, so this runs off
/// the UI thread.
pub fn relay_token(passphrase: String) -> String {
    stash_crypto::derive_relay_token(passphrase.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A fresh id for `StashHandle::item_add`'s `group_id`.
pub fn new_group_id() -> String {
    id_string(&stash_session::new_item_id())
}

/// Where an item of `kind` added now shows in `items_query` results, to
/// place it before it's stored.
#[frb(sync)]
pub fn new_item_section(kind: ItemKind, group_by: GroupBy) -> ItemSection {
    let key = stash_session::GroupKey::for_new_item(kind, group_by);
    ItemSection {
        key: key.id().to_string(),
        label: key.label().to_string(),
    }
}

/// What an item made of these files counts as, to show it before it's
/// stored. `Text` for none.
#[frb(sync)]
pub fn files_kind(files: Vec<FileMeta>) -> ItemKind {
    let kinds = files
        .iter()
        .map(|file| stash_session::classify_file(&file.mime_type, &file.name));
    stash_session::shared_kind(kinds).unwrap_or(ItemKind::Text)
}

/// LaTeX for a formula written in Typst math, for the note renderer. `None`
/// if it doesn't parse or uses code, so the note shows its source.
#[frb(sync)]
pub fn typst_math_to_latex(typst: String) -> Option<String> {
    stash_typst_math::to_latex(&typst).ok()
}

/// Owns all state. Dart only sees snapshots and the `StashEvent` stream.
pub struct StashHandle {
    session: Arc<Session>,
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
            relay: to_relay(relay_url, relay_passphrase),
        };
        Ok(Self {
            session: Arc::new(Session::open(config, start).await?),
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
            while let Some(event) = events.recv().await {
                if sink.add(StashEvent::from_session(event, me)).is_err() {
                    break; // Dart side unsubscribed / stream closed.
                }
            }
        });
    }
}

#[cfg(test)]
mod tests;
