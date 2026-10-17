//! Thin FRB adapter over `stash-engine`: converts types, pairs each mutation
//! with the right broadcast, and exposes one `StashEvent` stream to Dart.
//! No domain logic here.

pub mod attachments;
pub mod items;
pub mod members;
pub mod pairing;
pub mod syncing;
pub mod thumbnails;
pub mod types;

pub use types::*;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use crate::frb_generated::StreamSink;
use tokio::sync::{Mutex as AsyncMutex, broadcast};

use stash_crypto::DeviceIdentity;
use stash_engine::background::{BackgroundSync, SyncTick};
use stash_engine::sync;
use stash_engine::{AttachmentError, EditError, Engine};
use stash_schema::{
    Attachment, BlobId, DeviceId, DevicePublicIdentity, GroupId, ItemId, ItemOp, LogEntry, MembershipOp, PairResponse,
    StashItem, wire,
};
use stash_storage::ThumbnailStore;
use stash_transport::{DirectListener, MailboxClient};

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
    bytes.try_into().map_err(|v: Vec<u8>| ApiError {
        message: format!("item id must be 16 bytes, got {}", v.len()),
    })
}

fn to_blob_id(bytes: Vec<u8>) -> Result<BlobId, ApiError> {
    bytes.try_into().map_err(|v: Vec<u8>| ApiError {
        message: format!("blob id must be 32 bytes, got {}", v.len()),
    })
}

fn to_group_id(bytes: Vec<u8>) -> Result<GroupId, ApiError> {
    bytes.try_into().map_err(|v: Vec<u8>| ApiError {
        message: format!("group id must be 16 bytes, got {}", v.len()),
    })
}

fn to_device_id(bytes: Vec<u8>) -> Result<DeviceId, ApiError> {
    bytes.try_into().map_err(|v: Vec<u8>| ApiError {
        message: format!("device id must be 32 bytes, got {}", v.len()),
    })
}

/// A device's private keys. The caller must persist them and pass them back on every launch.
#[derive(Debug, Clone)]
pub struct IdentitySecretBytes {
    pub ed25519_seed: Vec<u8>,
    pub x25519_secret: Vec<u8>,
}

fn build_identity(ed25519_seed: Vec<u8>, x25519_secret: Vec<u8>) -> Result<DeviceIdentity, ApiError> {
    let seed: [u8; 32] = ed25519_seed.try_into().map_err(|_| ApiError {
        message: "ed25519 seed must be 32 bytes".to_string(),
    })?;
    let secret: [u8; 32] = x25519_secret.try_into().map_err(|_| ApiError {
        message: "x25519 secret must be 32 bytes".to_string(),
    })?;
    Ok(DeviceIdentity::from_secret_bytes(seed, secret))
}

fn build_storage_key(storage_key: Vec<u8>) -> Result<stash_storage::StorageKey, ApiError> {
    storage_key.try_into().map_err(|_| ApiError {
        message: "storage key must be 32 bytes".to_string(),
    })
}

fn open_thumbnails(data_dir: &str, storage_key: stash_storage::StorageKey) -> Result<ThumbnailStore, ApiError> {
    ThumbnailStore::open(Path::new(data_dir).join("thumbnails"), storage_key).map_err(err)
}

/// Shared with the background tick loop, which has no `StashHandle`.
fn report_removal(engine: &Engine, reported: &StdMutex<bool>, events: &broadcast::Sender<StashEvent>) {
    if !engine.is_removed() {
        return;
    }
    let mut reported = reported.lock().unwrap();
    if !*reported {
        *reported = true;
        let _ = events.send(StashEvent::RemovedFromGroup);
    }
}

/// The wire protocol version, see `stash_schema::PROTOCOL_VERSION`.
pub fn protocol_version() -> u32 {
    stash_schema::PROTOCOL_VERSION
}

/// A fresh id for `StashHandle::item_add`'s `group_id`.
pub fn new_group_id() -> Vec<u8> {
    stash_crdt::new_item_id().to_vec()
}

/// Owns all state. Dart only sees snapshots and the `StashEvent` stream.
pub struct StashHandle {
    engine: Arc<AsyncMutex<Engine>>,
    mailbox_client: MailboxClient,
    events: broadcast::Sender<StashEvent>,
    background: AsyncMutex<Option<BackgroundSync>>,
    /// Items whose last local add/edit failed to broadcast.
    pending_sync: StdMutex<HashSet<ItemId>>,
    /// Items with a `sync_item` run in progress.
    syncing: StdMutex<HashSet<ItemId>>,
    /// Encrypted by `attachment_stage`, waiting for `item_add`.
    staged: StdMutex<HashMap<BlobId, Attachment>>,
    /// Blobs uploaded this session, so a retry skips them. `resync_all` clears it.
    uploaded: StdMutex<HashSet<BlobId>>,
    /// Set once `StashEvent::RemovedFromGroup` was sent.
    removal_reported: Arc<StdMutex<bool>>,
    thumbnails: ThumbnailStore,
}

/// Marks an item as syncing until dropped. `None` if it already is.
struct SyncClaim<'a> {
    syncing: &'a StdMutex<HashSet<ItemId>>,
    item_id: ItemId,
}

impl<'a> SyncClaim<'a> {
    fn new(syncing: &'a StdMutex<HashSet<ItemId>>, item_id: ItemId) -> Option<Self> {
        syncing
            .lock()
            .unwrap()
            .insert(item_id)
            .then_some(Self { syncing, item_id })
    }
}

impl Drop for SyncClaim<'_> {
    fn drop(&mut self) {
        self.syncing.lock().unwrap().remove(&self.item_id);
    }
}

impl StashHandle {
    async fn from_engine(
        engine: Engine,
        thumbnails: ThumbnailStore,
        relay_url: Option<String>,
        relay_passphrase: Option<String>,
    ) -> Self {
        let (events, _) = broadcast::channel(256);
        // An empty passphrase means no auth, not a token derived from "".
        // The KDF is slow, so run it on the blocking pool.
        let auth_token = match relay_passphrase.filter(|p| !p.is_empty()) {
            Some(p) => Some(
                tokio::task::spawn_blocking(move || stash_crypto::derive_relay_token(p.as_bytes()))
                    .await
                    .expect("relay token derivation never panics"),
            ),
            None => None,
        };
        let mailbox_client = match relay_url {
            Some(url) => MailboxClient::with_auth(url, auth_token),
            None => MailboxClient::disabled(),
        };
        Self {
            engine: Arc::new(AsyncMutex::new(engine)),
            mailbox_client,
            events,
            background: AsyncMutex::new(None),
            pending_sync: StdMutex::new(HashSet::new()),
            thumbnails,
            syncing: StdMutex::new(HashSet::new()),
            staged: StdMutex::new(HashMap::new()),
            uploaded: StdMutex::new(HashSet::new()),
            removal_reported: Arc::new(StdMutex::new(false)),
        }
    }

    fn emit(&self, event: StashEvent) {
        let _ = self.events.send(event);
    }

    /// Sends `RemovedFromGroup` the first time the engine reports a removal.
    fn report_removal(&self, engine: &Engine) {
        report_removal(engine, &self.removal_reported, &self.events);
    }

    fn set_synced(&self, item_id: ItemId, synced: bool) {
        let mut pending = self.pending_sync.lock().unwrap();
        if synced {
            pending.remove(&item_id);
        } else {
            pending.insert(item_id);
        }
    }

    fn is_synced(&self, item_id: &ItemId) -> bool {
        !self.pending_sync.lock().unwrap().contains(item_id)
    }

    // --- Identity & lifecycle -------------------------------------------

    pub fn generate_identity() -> IdentitySecretBytes {
        let identity = DeviceIdentity::generate();
        let (ed25519_seed, x25519_secret) = identity.to_secret_bytes();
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
        let identity = build_identity(ed25519_seed, x25519_secret)?;
        let storage_key = build_storage_key(storage_key)?;
        let engine = Engine::new_genesis_with_storage(identity, Path::new(&data_dir), storage_key).map_err(err)?;
        let thumbnails = open_thumbnails(&data_dir, storage_key)?;
        Ok(Self::from_engine(engine, thumbnails, relay_url, relay_passphrase).await)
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
        let identity = build_identity(ed25519_seed, x25519_secret)?;
        let storage_key = build_storage_key(storage_key)?;
        let engine = Engine::new_unpaired_with_storage(identity, Path::new(&data_dir), storage_key).map_err(err)?;
        let thumbnails = open_thumbnails(&data_dir, storage_key)?;
        Ok(Self::from_engine(engine, thumbnails, relay_url, relay_passphrase).await)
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
        let identity = build_identity(ed25519_seed, x25519_secret)?;
        let storage_key = build_storage_key(storage_key)?;
        let engine = Engine::open(identity, Path::new(&data_dir), storage_key).map_err(err)?;
        let thumbnails = open_thumbnails(&data_dir, storage_key)?;
        Ok(Self::from_engine(engine, thumbnails, relay_url, relay_passphrase).await)
    }
}

#[cfg(test)]
mod tests;
