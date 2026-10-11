//! Thin FRB adapter over `stash-engine`: converts types, pairs each mutation
//! with the right broadcast, and exposes one `StashEvent` stream to Dart.
//! No domain logic here.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use crate::frb_generated::StreamSink;
use tokio::sync::{Mutex as AsyncMutex, broadcast};

use stash_crypto::DeviceIdentity;
use stash_engine::background::{BackgroundSync, SyncTick};
use stash_engine::sync;
use stash_engine::{AttachmentError, Engine};
use stash_schema::{
    AttachmentRef, DeviceId, DevicePublicIdentity, ItemId, ItemOp, LogEntry, MembershipOp, PairResponse, StashItem,
    wire,
};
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

#[derive(Debug, Clone, PartialEq)]
pub struct ItemView {
    pub id: Vec<u8>,
    pub content_type: String,
    pub inline_payload: Vec<u8>,
    pub has_attachment: bool,
    /// The attachment's real MIME type. For attachments `content_type` is the file name.
    pub mime_type: Option<String>,
    /// Ciphertext size, slightly larger than the plaintext. For display only.
    pub attachment_size_bytes: Option<u64>,
    /// Wall-clock part of the HLC. For display only, not ordering.
    pub created_at_ms: u64,
    pub modified_at_ms: u64,
    /// Whether this device's last add/edit was broadcast. Not a delivery receipt.
    /// Session-local: every item reads as synced after a restart.
    pub synced: bool,
    pub kind: ItemKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Text,
    Link,
    Image,
    Video,
    Pdf,
    File,
}

impl From<stash_search::ItemKind> for ItemKind {
    fn from(kind: stash_search::ItemKind) -> Self {
        match kind {
            stash_search::ItemKind::Text => Self::Text,
            stash_search::ItemKind::Link => Self::Link,
            stash_search::ItemKind::Image => Self::Image,
            stash_search::ItemKind::Video => Self::Video,
            stash_search::ItemKind::Pdf => Self::Pdf,
            stash_search::ItemKind::File => Self::File,
        }
    }
}

impl From<ItemKind> for stash_search::ItemKind {
    fn from(kind: ItemKind) -> Self {
        match kind {
            ItemKind::Text => Self::Text,
            ItemKind::Link => Self::Link,
            ItemKind::Image => Self::Image,
            ItemKind::Video => Self::Video,
            ItemKind::Pdf => Self::Pdf,
            ItemKind::File => Self::File,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    CreatedDesc,
    CreatedAsc,
    ModifiedDesc,
    /// Best text match first. Same as `CreatedDesc` with no search text.
    Relevance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    None,
    Kind,
    Date,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemQuery {
    /// Every term must prefix-match. Empty = no text filter.
    pub text: String,
    /// Empty = every kind.
    pub kinds: Vec<ItemKind>,
    /// Inclusive, wall-clock ms.
    pub created_after_ms: Option<u64>,
    /// Exclusive, wall-clock ms.
    pub created_before_ms: Option<u64>,
    pub unsynced_only: bool,
    pub sort: SortOrder,
    pub group_by: GroupBy,
}

/// One section of `items_query` results. Never empty.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemGroup {
    /// Stable id ("all", "kind:pdf", "date:today", ...) for widget keys.
    pub key: String,
    /// Section header; empty for the single ungrouped section.
    pub label: String,
    pub items: Vec<ItemView>,
}

impl ItemView {
    fn from_item(item: &StashItem, synced: bool) -> Self {
        let (created_ms, _, _) = stash_crdt_hlc_unpack(item.created_at);
        let (modified_ms, _, _) = stash_crdt_hlc_unpack(item.modified_at);
        Self {
            id: item.item_id.to_vec(),
            content_type: item.content_type.clone(),
            inline_payload: item.inline_payload.clone(),
            has_attachment: item.attachment.is_some(),
            mime_type: item.attachment.as_ref().map(|a| a.mime_type.clone()),
            attachment_size_bytes: item.attachment.as_ref().map(|a| a.size_bytes),
            created_at_ms: created_ms,
            modified_at_ms: modified_ms,
            synced,
            kind: stash_search::classify(item).into(),
        }
    }
}

fn stash_crdt_hlc_unpack(hlc: u64) -> (u64, u16, u8) {
    stash_crdt::hlc::unpack(hlc)
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceView {
    pub device_id: Vec<u8>,
    pub is_self: bool,
}

impl DeviceView {
    fn from_identity(device: &DevicePublicIdentity, me: DeviceId) -> Self {
        Self {
            device_id: device.device_id.to_vec(),
            is_self: device.device_id == me,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPathView {
    Direct,
    Relay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncSummaryView {
    pub applied: usize,
    pub rejected: usize,
}

impl From<sync::SyncSummary> for SyncSummaryView {
    fn from(s: sync::SyncSummary) -> Self {
        Self {
            applied: s.applied,
            rejected: s.rejected,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Debug, Clone)]
pub enum StashEvent {
    ItemUpsert(ItemView),
    ItemRemoved {
        id: Vec<u8>,
    },
    MemberJoined(DeviceView),
    MemberLeft {
        device_id: Vec<u8>,
    },
    EpochChanged {
        epoch: u64,
    },
    SyncCompleted {
        path: SyncPathView,
        summary: SyncSummaryView,
    },
    /// `total_bytes` is 0 when unknown.
    TransferProgress {
        item_id: Vec<u8>,
        direction: TransferDirection,
        sent_bytes: u64,
        total_bytes: u64,
    },
    /// A background poll failed.
    SyncError {
        message: String,
    },
}

#[derive(Debug, Clone)]
pub struct PairAcceptResult {
    pub device_id: Vec<u8>,
    /// For the manual QR/paste fallback.
    pub response_bytes: Vec<u8>,
    pub relay_delivered: bool,
    /// `None` when `relay_delivered` is true.
    pub relay_error: Option<String>,
}

/// Owns all state. Dart only sees snapshots and the `StashEvent` stream.
pub struct StashHandle {
    engine: Arc<AsyncMutex<Engine>>,
    mailbox_client: MailboxClient,
    events: broadcast::Sender<StashEvent>,
    background: AsyncMutex<Option<BackgroundSync>>,
    /// Items whose last local add/edit failed to broadcast.
    pending_sync: StdMutex<HashSet<ItemId>>,
}

impl StashHandle {
    async fn from_engine(engine: Engine, relay_url: Option<String>, relay_passphrase: Option<String>) -> Self {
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
        }
    }

    fn emit(&self, event: StashEvent) {
        let _ = self.events.send(event);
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
        Ok(Self::from_engine(engine, relay_url, relay_passphrase).await)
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
        Ok(Self::from_engine(engine, relay_url, relay_passphrase).await)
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
        Ok(Self::from_engine(engine, relay_url, relay_passphrase).await)
    }

    // --- Pairing ----------------------------------------------------------

    pub async fn pairing_request_bytes(&self) -> Result<Vec<u8>, ApiError> {
        let engine = self.engine.lock().await;
        wire::encode(&engine.pair_request()).map_err(err)
    }

    /// Existing-device side of pairing. Admits the new device, broadcasts the join,
    /// and pushes the response to the new device via the relay.
    pub async fn pairing_accept(&self, request_bytes: Vec<u8>) -> Result<PairAcceptResult, ApiError> {
        let request: MembershipOp = wire::decode(&request_bytes).map_err(err)?;
        let new_device_id = match &request {
            MembershipOp::Join { device, .. } => device.device_id.to_vec(),
            _ => Vec::new(),
        };
        let mut engine = self.engine.lock().await;
        let response = engine.accept_pair_request(&request).map_err(err)?;

        if let Err(e) = sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Membership(request.clone())).await {
            eprintln!("stash-bridge: failed to broadcast new member join: {e}");
        }
        drop(engine);
        let mut relay_error = None;
        if let MembershipOp::Join { device, .. } = &request {
            if let Err(e) = sync::deliver_pair_response(&self.mailbox_client, &device.device_id, &response).await {
                eprintln!("stash-bridge: failed to deliver pair response via relay (manual QR/paste still works): {e}");
                relay_error = Some(e.to_string());
            }
            self.emit(StashEvent::MemberJoined(DeviceView {
                device_id: device.device_id.to_vec(),
                is_self: false,
            }));
        }
        Ok(PairAcceptResult {
            device_id: new_device_id,
            response_bytes: wire::encode(&response).map_err(err)?,
            relay_delivered: relay_error.is_none(),
            relay_error,
        })
    }

    /// New-device side of pairing.
    pub async fn pairing_apply_response(&self, response_bytes: Vec<u8>) -> Result<(), ApiError> {
        let response: PairResponse = wire::decode(&response_bytes).map_err(err)?;
        let mut engine = self.engine.lock().await;
        engine.apply_pair_response(&response).map_err(err)
    }

    /// Tells the group the join completed. Call only after the relay settings are final,
    /// since the pair response may switch relays.
    pub async fn pairing_announce(&self) -> Result<(), ApiError> {
        let engine = self.engine.lock().await;
        sync::broadcast(
            &engine,
            &self.mailbox_client,
            &LogEntry::Membership(engine.own_join_op()),
        )
        .await
        .map_err(err)
    }

    /// Whether `device_id` has sent anything valid since the process started.
    pub async fn member_heard_from(&self, device_id: Vec<u8>) -> bool {
        let Ok(id) = <DeviceId>::try_from(device_id.as_slice()) else {
            return false;
        };
        self.engine.lock().await.heard_from(&id)
    }

    /// Checks the relay for a pair response. `Ok(None)` means nothing yet; keep polling.
    pub async fn pairing_poll_response(&self) -> Result<Option<Vec<u8>>, ApiError> {
        let own_id = self.engine.lock().await.device_id();
        let response = sync::poll_pair_response(&self.mailbox_client, &own_id)
            .await
            .map_err(err)?;
        response.map(|r| wire::encode(&r).map_err(err)).transpose()
    }

    pub async fn own_device_id(&self) -> Vec<u8> {
        self.engine.lock().await.device_id().to_vec()
    }

    // --- Items --------------------------------------------------------------

    pub async fn items_list(&self) -> Result<Vec<ItemView>, ApiError> {
        let query = ItemQuery {
            text: String::new(),
            kinds: Vec::new(),
            created_after_ms: None,
            created_before_ms: None,
            unsynced_only: false,
            sort: SortOrder::CreatedDesc,
            group_by: GroupBy::None,
        };
        Ok(self
            .items_query(query, 0)
            .await?
            .into_iter()
            .flat_map(|group| group.items)
            .collect())
    }

    /// `utc_offset_minutes` makes `GroupBy::Date` follow the viewer's local days.
    pub async fn items_query(&self, query: ItemQuery, utc_offset_minutes: i32) -> Result<Vec<ItemGroup>, ApiError> {
        let only = query.unsynced_only.then(|| self.pending_sync.lock().unwrap().clone());
        let search_query = stash_search::Query {
            text: query.text,
            kinds: query.kinds.into_iter().map(Into::into).collect(),
            created_after_ms: query.created_after_ms,
            created_before_ms: query.created_before_ms,
            only,
            sort: match query.sort {
                SortOrder::CreatedDesc => stash_search::SortOrder::CreatedDesc,
                SortOrder::CreatedAsc => stash_search::SortOrder::CreatedAsc,
                SortOrder::ModifiedDesc => stash_search::SortOrder::ModifiedDesc,
                SortOrder::Relevance => stash_search::SortOrder::Relevance,
            },
            group_by: match query.group_by {
                GroupBy::None => stash_search::GroupBy::None,
                GroupBy::Kind => stash_search::GroupBy::Kind,
                GroupBy::Date => stash_search::GroupBy::Date,
            },
            now_ms: now_ms(),
            utc_offset_ms: i64::from(utc_offset_minutes) * 60_000,
        };
        let engine = self.engine.lock().await;
        Ok(engine
            .query_items(&search_query)
            .into_iter()
            .map(|(key, items)| ItemGroup {
                key: key.id().to_string(),
                label: key.label().to_string(),
                items: items
                    .into_iter()
                    .map(|item| ItemView::from_item(item, self.is_synced(&item.item_id)))
                    .collect(),
            })
            .collect())
    }

    /// Returns whether the upload succeeded. Failures are logged, not propagated.
    async fn upload_attachment_blob(&self, engine: &Engine, item_id: ItemId, attachment: &AttachmentRef) -> bool {
        let ciphertext = match engine.attachment_ciphertext(&attachment.blob_id) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                eprintln!("stash-bridge: attachment blob unexpectedly missing locally, can't upload it");
                return false;
            }
            Err(e) => {
                eprintln!("stash-bridge: failed to read attachment ciphertext for upload: {e}");
                return false;
            }
        };
        let events = self.events.clone();
        let id_for_events = item_id.to_vec();
        if let Err(e) = self
            .mailbox_client
            .put_blob_with_progress(ciphertext, move |sent_bytes, total_bytes| {
                let _ = events.send(StashEvent::TransferProgress {
                    item_id: id_for_events.clone(),
                    direction: TransferDirection::Upload,
                    sent_bytes,
                    total_bytes,
                });
            })
            .await
        {
            eprintln!("stash-bridge: failed to upload attachment blob: {e}");
            return false;
        }
        true
    }

    /// Re-broadcasts every active item and re-uploads every blob. Needed because the
    /// relay mailbox is a bounded ring buffer, so late joiners miss old broadcasts and
    /// failed uploads never retry. Returns the item count.
    pub async fn resync_all(&self) -> Result<usize, ApiError> {
        let engine = self.engine.lock().await;
        let items: Vec<StashItem> = engine.active_items().cloned().collect();
        let count = items.len();
        for item in items {
            let item_id = item.item_id;
            let attachment = item.attachment.clone();
            let mut synced = match sync::broadcast(
                &engine,
                &self.mailbox_client,
                &LogEntry::Item(ItemOp::Add(item.clone())),
            )
            .await
            {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("stash-bridge: failed to re-broadcast item during resync: {e}");
                    false
                }
            };
            if let Some(attachment) = &attachment {
                if !self.upload_attachment_blob(&engine, item_id, attachment).await {
                    synced = false;
                }
            }
            self.set_synced(item_id, synced);
            // Clears the UI's TransferProgress entry for this item.
            self.emit(StashEvent::ItemUpsert(ItemView::from_item(&item, synced)));
        }
        Ok(count)
    }

    /// `resync_all` for one item. `Ok(None)` if the item no longer exists.
    pub async fn item_retry_sync(&self, id: Vec<u8>) -> Result<Option<ItemView>, ApiError> {
        let item_id = to_item_id(id)?;
        let engine = self.engine.lock().await;
        let Some(item) = engine.item(&item_id).cloned() else {
            return Ok(None);
        };
        let attachment = item.attachment.clone();
        let mut synced = match sync::broadcast(
            &engine,
            &self.mailbox_client,
            &LogEntry::Item(ItemOp::Add(item.clone())),
        )
        .await
        {
            Ok(()) => true,
            Err(e) => {
                eprintln!("stash-bridge: failed to re-broadcast item during retry: {e}");
                false
            }
        };
        if let Some(attachment) = &attachment {
            if !self.upload_attachment_blob(&engine, item_id, attachment).await {
                synced = false;
            }
        }
        self.set_synced(item_id, synced);
        let view = ItemView::from_item(&item, synced);
        drop(engine);
        self.emit(StashEvent::ItemUpsert(view.clone()));
        Ok(Some(view))
    }

    pub async fn item_add(&self, content_type: String, payload: Vec<u8>) -> Result<ItemView, ApiError> {
        let mut engine = self.engine.lock().await;
        let op = engine.add_item(now_ms(), content_type, payload);
        let item = match &op {
            ItemOp::Add(item) => item.clone(),
            ItemOp::Remove { .. } => unreachable!("add_item always produces ItemOp::Add"),
        };
        let synced = match sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Item(op)).await {
            Ok(()) => true,
            Err(e) => {
                eprintln!("stash-bridge: failed to broadcast new item: {e}");
                false
            }
        };
        self.set_synced(item.item_id, synced);
        let view = ItemView::from_item(&item, synced);
        drop(engine);
        self.emit(StashEvent::ItemUpsert(view.clone()));
        Ok(view)
    }

    pub async fn item_edit(&self, id: Vec<u8>, payload: Vec<u8>) -> Result<Option<ItemView>, ApiError> {
        let item_id = to_item_id(id)?;
        let mut engine = self.engine.lock().await;
        let Some(op) = engine.edit_item(now_ms(), item_id, payload) else {
            return Ok(None);
        };
        let item = match &op {
            ItemOp::Add(item) => item.clone(),
            ItemOp::Remove { .. } => unreachable!("edit_item always produces ItemOp::Add"),
        };
        let synced = match sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Item(op)).await {
            Ok(()) => true,
            Err(e) => {
                eprintln!("stash-bridge: failed to broadcast item edit: {e}");
                false
            }
        };
        self.set_synced(item.item_id, synced);
        let view = ItemView::from_item(&item, synced);
        drop(engine);
        self.emit(StashEvent::ItemUpsert(view.clone()));
        Ok(Some(view))
    }

    pub async fn item_remove(&self, id: Vec<u8>) -> Result<(), ApiError> {
        let item_id = to_item_id(id.clone())?;
        let mut engine = self.engine.lock().await;
        let op = engine.remove_item(now_ms(), item_id);
        if let Err(e) = sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Item(op)).await {
            eprintln!("stash-bridge: failed to broadcast item removal: {e}");
        }
        drop(engine);
        self.pending_sync.lock().unwrap().remove(&item_id);
        self.emit(StashEvent::ItemRemoved { id });
        Ok(())
    }

    pub async fn item_add_attachment(
        &self,
        content_type: String,
        mime_type: String,
        plaintext: Vec<u8>,
    ) -> Result<ItemView, ApiError> {
        let mut engine = self.engine.lock().await;
        let op = engine
            .add_attachment(now_ms(), content_type, mime_type, &plaintext)
            .map_err(err)?;
        let item = match &op {
            ItemOp::Add(item) => item.clone(),
            ItemOp::Remove { .. } => unreachable!("add_attachment always produces ItemOp::Add"),
        };
        let mut synced = match sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Item(op)).await {
            Ok(()) => true,
            Err(e) => {
                eprintln!("stash-bridge: failed to broadcast new attachment: {e}");
                false
            }
        };
        // The log entry only carries metadata. The blob is uploaded separately.
        if let Some(attachment) = &item.attachment {
            if !self.upload_attachment_blob(&engine, item.item_id, attachment).await {
                synced = false;
            }
        }
        self.set_synced(item.item_id, synced);
        let view = ItemView::from_item(&item, synced);
        drop(engine);
        self.emit(StashEvent::ItemUpsert(view.clone()));
        Ok(view)
    }

    pub async fn item_get_attachment(&self, id: Vec<u8>) -> Result<Option<Vec<u8>>, ApiError> {
        let item_id = to_item_id(id)?;
        let engine = self.engine.lock().await;
        match engine.get_attachment_plaintext(&item_id) {
            Ok(plaintext) => Ok(plaintext),
            Err(AttachmentError::BlobMissing) => {
                // Metadata synced but the blob didn't. Fetch it from the relay on demand.
                let Some(item) = engine.item(&item_id) else {
                    return Ok(None);
                };
                let Some(attachment) = &item.attachment else {
                    return Ok(None);
                };
                let blob_id = attachment.blob_id;
                let events = self.events.clone();
                let id_for_events = item_id.to_vec();
                let ciphertext = self
                    .mailbox_client
                    .get_blob_with_progress(&blob_id, move |sent_bytes, total_bytes| {
                        let _ = events.send(StashEvent::TransferProgress {
                            item_id: id_for_events.clone(),
                            direction: TransferDirection::Download,
                            sent_bytes,
                            total_bytes,
                        });
                    })
                    .await
                    .map_err(err)?
                    .ok_or_else(|| {
                        err("attachment not found on the relay either, it may have expired or never finished uploading")
                    })?;
                engine.store_attachment_ciphertext(&ciphertext).map_err(err)?;
                engine.get_attachment_plaintext(&item_id).map_err(err)
            }
            Err(e) => Err(err(e)),
        }
    }

    // --- Membership -----------------------------------------------------

    pub async fn members_list(&self) -> Result<Vec<DeviceView>, ApiError> {
        let engine = self.engine.lock().await;
        let me = engine.device_id();
        Ok(engine
            .active_members()
            .map(|d| DeviceView::from_identity(d, me))
            .collect())
    }

    /// Removes `device_id` and rotates the epoch.
    pub async fn member_remove(&self, device_id: Vec<u8>) -> Result<(), ApiError> {
        let target = to_device_id(device_id.clone())?;
        let mut engine = self.engine.lock().await;
        let next_epoch = engine.current_epoch().map(|e| e.epoch + 1).unwrap_or(1);
        let (leave, rotate) = engine.remove_device(target, next_epoch).map_err(err)?;

        if let Err(e) = sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Membership(leave)).await {
            eprintln!("stash-bridge: failed to broadcast member removal: {e}");
        }
        if let Err(e) = sync::broadcast_epoch_rotate(&engine, &self.mailbox_client, &rotate).await {
            eprintln!("stash-bridge: failed to broadcast epoch rotation: {e}");
        }
        drop(engine);
        self.emit(StashEvent::MemberLeft { device_id });
        self.emit(StashEvent::EpochChanged { epoch: rotate.epoch });
        Ok(())
    }

    // --- Sync -------------------------------------------------------------

    /// Starts background sync, replacing any running loop. `direct_listen_addr` also accepts LAN peers.
    pub async fn sync_start(&self, direct_listen_addr: Option<String>) -> Result<(), ApiError> {
        let listener = match direct_listen_addr {
            Some(addr) => Some(DirectListener::bind(addr).await.map_err(err)?),
            None => None,
        };
        let background = BackgroundSync::spawn(
            Arc::clone(&self.engine),
            self.mailbox_client.clone(),
            listener,
            Duration::from_secs(15),
        );

        let mut ticks = background.subscribe();
        let events = self.events.clone();
        tokio::spawn(async move {
            while let Ok(tick) = ticks.recv().await {
                let (path, summary) = match tick {
                    SyncTick::MailboxPolled(s) => (SyncPathView::Relay, s),
                    SyncTick::ControlPolled(s) => (SyncPathView::Relay, s),
                    SyncTick::DirectReceived(s) => (SyncPathView::Direct, s),
                    SyncTick::PollFailed(message) => {
                        let _ = events.send(StashEvent::SyncError { message });
                        continue;
                    }
                };
                let _ = events.send(StashEvent::SyncCompleted {
                    path,
                    summary: summary.into(),
                });
            }
        });

        *self.background.lock().await = Some(background);
        Ok(())
    }

    pub async fn sync_stop(&self) {
        *self.background.lock().await = None;
    }

    pub async fn sync_now(&self) -> Result<SyncSummaryView, ApiError> {
        let mut engine = self.engine.lock().await;
        let now = now_ms();
        let mailbox = sync::pull_and_apply(&mut engine, &self.mailbox_client, now)
            .await
            .map_err(err)?;
        let control = sync::pull_and_apply_control(&mut engine, &self.mailbox_client, now)
            .await
            .map_err(err)?;
        Ok(SyncSummaryView {
            applied: mailbox.applied + control.applied,
            rejected: mailbox.rejected + control.rejected,
        })
    }

    /// Event stream for Rust callers. Private so FRB skips it.
    #[allow(dead_code)] // Only used by tests.
    fn events_stream(&self) -> impl futures_core::Stream<Item = StashEvent> {
        let mut rx = self.events.subscribe();
        async_stream::stream! {
            loop {
                match rx.recv().await {
                    Ok(event) => yield event,
                    Err(broadcast::error::RecvError::Closed) => break,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                }
            }
        }
    }

    /// Must stay `async`: `#[frb(sync)]` runs without a Tokio runtime, so `tokio::spawn` would panic.
    pub async fn subscribe_events(&self, sink: StreamSink<StashEvent>) {
        let mut rx = self.events.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        if sink.add(event).is_err() {
                            break; // Dart side unsubscribed / stream closed.
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                }
            }
        });
    }
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
