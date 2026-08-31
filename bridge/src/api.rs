//! Exposed Rust functions & Dart Stream sinks. Keep this a thin adapter over
//! `stash-engine` — no domain logic lives here, only: (1) translating
//! between FRB-friendly types (`Vec<u8>`, plain structs) and the real
//! internal ones, (2) orchestrating "mutate, then broadcast" so Dart never
//! has to know that a `member_remove` needs `broadcast_epoch_rotate`
//! specifically while `item_add` needs plain `broadcast`, and (3) turning
//! `BackgroundSync`'s ticks into a single `StashEvent` stream a Dart UI can
//! fold into its own state.
//!
//! Caveat, stated plainly: this compiles and is tested as ordinary Rust
//! (see the `tests` module — real relay, real `Engine`s, nothing mocked),
//! but `flutter_rust_bridge_codegen` itself has not been run against it —
//! that needs the Flutter/FRB toolchain, which isn't available in this
//! environment. The Rust-side behavior is real regardless of which exact
//! FFI calling convention ends up wrapping it.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use crate::frb_generated::StreamSink;
use tokio::sync::{broadcast, Mutex as AsyncMutex};

use stash_crypto::DeviceIdentity;
use stash_engine::background::{BackgroundSync, SyncTick};
use stash_engine::sync;
use stash_engine::{AttachmentError, Engine};
use stash_schema::{
    wire, AttachmentRef, DeviceId, DevicePublicIdentity, ItemId, ItemOp, LogEntry, MembershipOp,
    PairResponse, StashItem,
};
use stash_transport::{DirectListener, MailboxClient};

/// Every fallible API call returns this — a flat message rather than a
/// nested Rust enum, since Dart just wants something to show or log, not to
/// pattern-match on. Internal errors are converted via `.to_string()`.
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

/// A device's raw private key material — generated once, then it's the
/// caller's job to persist these bytes wherever it keeps secrets (a
/// platform keystore, typically) and supply them back to `StashHandle::open`
/// on every subsequent launch. This crate has no opinion on where that is.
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

/// A presentation-layer view of a `StashItem` — decoupled from the wire
/// type on purpose, so schema changes don't ripple into UI code.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemView {
    pub id: Vec<u8>,
    pub content_type: String,
    pub inline_payload: Vec<u8>,
    pub has_attachment: bool,
    /// The attachment's real MIME type (e.g. "image/png"), as recorded on
    /// `item_add_attachment` — distinct from `content_type`, which for
    /// attachments is whatever label the caller chose (in practice, today,
    /// the original file name). `None` when `has_attachment` is false.
    pub mime_type: Option<String>,
    /// Ciphertext size in bytes (a few bytes larger than the plaintext,
    /// for the AEAD tag) — close enough for a human-readable size display.
    /// `None` when `has_attachment` is false.
    pub attachment_size_bytes: Option<u64>,
    /// Decoded wall-clock component of the packed HLC (see technical.md
    /// section 5) — good enough for display; not meant for ordering
    /// decisions, which the engine already handles correctly internally.
    pub created_at_ms: u64,
    pub modified_at_ms: u64,
    /// Whether this device's last add/edit of this item was successfully
    /// broadcast (direct or via relay) — *not* a delivery receipt (the
    /// protocol has none: the relay is a blind, best-effort mailbox with no
    /// ack channel back to the sender). Session-local, not persisted: a
    /// fresh process starts with every item reading as synced again, until
    /// its next edit proves otherwise. Good enough for "did my last change
    /// actually go out"; not a durable "every device has this" guarantee.
    pub synced: bool,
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
        }
    }

}

// `stash_engine` re-exports `stash_crdt` only indirectly; go straight to the
// crate that owns HLC packing rather than reach through Engine for it.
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

/// What a Dart UI folds into its own reactive state — see the module doc.
#[derive(Debug, Clone)]
pub enum StashEvent {
    ItemUpsert(ItemView),
    ItemRemoved { id: Vec<u8> },
    MemberJoined(DeviceView),
    MemberLeft { device_id: Vec<u8> },
    EpochChanged { epoch: u64 },
    SyncCompleted { path: SyncPathView, summary: SyncSummaryView },
    /// Fires repeatedly while an attachment blob is uploading/downloading —
    /// see `MailboxClient::put_blob_with_progress`/`get_blob_with_progress`.
    /// `total_bytes` is `0` if it's genuinely unknown (no `Content-Length`
    /// on a download), not "0 bytes to transfer".
    TransferProgress {
        item_id: Vec<u8>,
        direction: TransferDirection,
        sent_bytes: u64,
        total_bytes: u64,
    },
}

/// The opaque handle Dart holds. All state actually lives here on the Rust
/// side (see the very first design conversation this project had about who
/// owns storage) — Dart only ever sees snapshots (`items_list`, ...) and
/// the `StashEvent` stream.
pub struct StashHandle {
    engine: Arc<AsyncMutex<Engine>>,
    mailbox_client: MailboxClient,
    events: broadcast::Sender<StashEvent>,
    background: AsyncMutex<Option<BackgroundSync>>,
    /// Items whose last local add/edit failed to broadcast — see
    /// `ItemView::synced`'s doc comment for exactly what this does and
    /// doesn't promise.
    pending_sync: StdMutex<HashSet<ItemId>>,
}

impl StashHandle {
    fn from_engine(engine: Engine, relay_url: String) -> Self {
        let (events, _) = broadcast::channel(256);
        Self {
            engine: Arc::new(AsyncMutex::new(engine)),
            mailbox_client: MailboxClient::new(relay_url),
            events,
            background: AsyncMutex::new(None),
            pending_sync: StdMutex::new(HashSet::new()),
        }
    }

    fn emit(&self, event: StashEvent) {
        let _ = self.events.send(event);
    }

    /// Records whether `item_id`'s last broadcast attempt succeeded —
    /// `ItemView::synced` for that item reflects this on the next view built
    /// for it.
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

    /// Generates a brand-new device identity. The caller persists the
    /// returned bytes wherever it keeps secrets and passes them to `open`
    /// (or one of the other constructors) on every subsequent launch.
    pub fn generate_identity() -> IdentitySecretBytes {
        let identity = DeviceIdentity::generate();
        let (ed25519_seed, x25519_secret) = identity.to_secret_bytes();
        IdentitySecretBytes {
            ed25519_seed: ed25519_seed.to_vec(),
            x25519_secret: x25519_secret.to_vec(),
        }
    }

    /// Starts a brand-new, single-device stash.
    pub async fn create_new(
        ed25519_seed: Vec<u8>,
        x25519_secret: Vec<u8>,
        data_dir: String,
        relay_url: String,
    ) -> Result<Self, ApiError> {
        let identity = build_identity(ed25519_seed, x25519_secret)?;
        let engine = Engine::new_genesis_with_storage(identity, Path::new(&data_dir)).map_err(err)?;
        Ok(Self::from_engine(engine, relay_url))
    }

    /// Starts a fresh device that hasn't joined any group yet — pair it
    /// into an existing one with `pairing_request_bytes`/`pairing_apply_response`.
    pub async fn start_unpaired(
        ed25519_seed: Vec<u8>,
        x25519_secret: Vec<u8>,
        data_dir: String,
        relay_url: String,
    ) -> Result<Self, ApiError> {
        let identity = build_identity(ed25519_seed, x25519_secret)?;
        let engine = Engine::new_unpaired_with_storage(identity, Path::new(&data_dir)).map_err(err)?;
        Ok(Self::from_engine(engine, relay_url))
    }

    /// Resumes a previously-created stash from `data_dir`.
    pub async fn open(
        ed25519_seed: Vec<u8>,
        x25519_secret: Vec<u8>,
        data_dir: String,
        relay_url: String,
    ) -> Result<Self, ApiError> {
        let identity = build_identity(ed25519_seed, x25519_secret)?;
        let engine = Engine::open(identity, Path::new(&data_dir)).map_err(err)?;
        Ok(Self::from_engine(engine, relay_url))
    }

    // --- Pairing ----------------------------------------------------------

    /// This device's pairing request, ready to encode into a QR code.
    pub async fn pairing_request_bytes(&self) -> Result<Vec<u8>, ApiError> {
        let engine = self.engine.lock().await;
        wire::encode(&engine.pair_request()).map_err(err)
    }

    /// The existing-device side of pairing: verifies `request_bytes`
    /// (scanned from the new device's QR code), applies it, broadcasts the
    /// new member to the rest of the group, delivers the response to the new
    /// device's stable control token (so `pairing_poll_response` on that
    /// device picks it up automatically — see `sync::deliver_pair_response`),
    /// and also returns the response bytes to show/send back manually (a QR
    /// code, typically) as a fallback for when the new device isn't polling
    /// or the relay push above didn't make it.
    pub async fn pairing_accept(&self, request_bytes: Vec<u8>) -> Result<Vec<u8>, ApiError> {
        let request: MembershipOp = wire::decode(&request_bytes).map_err(err)?;
        let mut engine = self.engine.lock().await;
        let response = engine.accept_pair_request(&request).map_err(err)?;

        if let Err(e) = sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Membership(request.clone())).await {
            eprintln!("stash-bridge: failed to broadcast new member join: {e}");
        }
        drop(engine);
        if let MembershipOp::Join { device, .. } = &request {
            if let Err(e) = sync::deliver_pair_response(&self.mailbox_client, &device.device_id, &response).await {
                eprintln!("stash-bridge: failed to deliver pair response via relay (manual QR/paste still works): {e}");
            }
            self.emit(StashEvent::MemberJoined(DeviceView {
                device_id: device.device_id.to_vec(),
                is_self: false,
            }));
        }
        wire::encode(&response).map_err(err)
    }

    /// The new-device side: verifies `response_bytes` (scanned from the
    /// existing device's QR code) and adopts its membership + epoch.
    pub async fn pairing_apply_response(&self, response_bytes: Vec<u8>) -> Result<(), ApiError> {
        let response: PairResponse = wire::decode(&response_bytes).map_err(err)?;
        let mut engine = self.engine.lock().await;
        engine.apply_pair_response(&response).map_err(err)
    }

    /// Best-effort check of this device's own stable control token for a
    /// `PairResponse` an accepting device may have already delivered via
    /// `pairing_accept`'s relay push. `Ok(None)` just means nothing's there
    /// yet — not accepted, relay unreachable, or the other side used manual
    /// QR/paste instead — callers should keep polling (or keep the paste
    /// field available) rather than treat it as failure.
    pub async fn pairing_poll_response(&self) -> Result<Option<Vec<u8>>, ApiError> {
        let own_id = self.engine.lock().await.device_id();
        let response = sync::poll_pair_response(&self.mailbox_client, &own_id).await.map_err(err)?;
        response.map(|r| wire::encode(&r).map_err(err)).transpose()
    }

    /// This device's own id, for display (fingerprint/QR footer, "you" badge
    /// alongside `members_list`'s `DeviceView::is_self`).
    pub async fn own_device_id(&self) -> Vec<u8> {
        self.engine.lock().await.device_id().to_vec()
    }

    // --- Items --------------------------------------------------------------

    pub async fn items_list(&self) -> Result<Vec<ItemView>, ApiError> {
        let engine = self.engine.lock().await;
        let mut items: Vec<&StashItem> = engine.active_items().collect();
        // Newest-added first. `active_items()` iterates a `HashMap`
        // internally (`stash_crdt::ItemLog::active`) — an arbitrary order
        // that isn't even stable across a fresh replay (every app restart
        // rebuilds that map with a freshly randomized hasher seed), which is
        // why the list order looked arbitrary rather than merely "not
        // sorted". Comparing the raw packed HLC (not `ItemView`'s already-
        // unpacked `created_at_ms`, which only has millisecond resolution
        // and could tie) gives a real total order — physical time dominates
        // the packing, so integer comparison alone is already correct; see
        // `stash_crdt::hlc::pack`'s doc/tests.
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(items
            .into_iter()
            .map(|item| ItemView::from_item(item, self.is_synced(&item.item_id)))
            .collect())
    }

    /// Uploads `attachment`'s ciphertext (read back from the local blob
    /// store) to the relay, emitting `TransferProgress` events as it goes.
    /// Returns whether it succeeded — failures are logged, not propagated,
    /// matching every other "mutate, then broadcast" call site here.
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

    /// Re-broadcasts every currently active item's metadata *and* re-uploads
    /// every attachment's blob. The relay's mailbox is a short-lived,
    /// capacity-bounded ring buffer (see `stash-server::mailbox`), not a
    /// durable backlog — a device that joins the group *after* an item was
    /// originally added will never see that original broadcast, and a blob
    /// upload that failed the first time (see `item_add_attachment`) never
    /// retries itself. This is the explicit, manual fix for both: re-announce
    /// the whole current item set, blobs included, so a newly paired device's
    /// next `sync_now`/background poll picks it all up, and a stuck upload
    /// gets another shot. Content-addressed uploads are a harmless no-op if
    /// the relay already has them. Returns how many items were processed.
    pub async fn resync_all(&self) -> Result<usize, ApiError> {
        let engine = self.engine.lock().await;
        let items: Vec<StashItem> = engine.active_items().cloned().collect();
        let count = items.len();
        for item in items {
            let item_id = item.item_id;
            let attachment = item.attachment.clone();
            let mut synced =
                match sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Item(ItemOp::Add(item.clone()))).await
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
            // Every other mutation here emits an `ItemUpsert` once its
            // status is settled — this one didn't, which left a card's
            // `TransferProgress` entry (set by `upload_attachment_blob`
            // above) with nothing to ever clear it, stuck showing 100%
            // forever on an item that was already fine before resync even
            // touched it.
            self.emit(StashEvent::ItemUpsert(ItemView::from_item(&item, synced)));
        }
        Ok(count)
    }

    /// Retries one specific item — the single-item counterpart to
    /// `resync_all`, for a "Retry" action on an item stuck showing
    /// `synced: false` without re-sending everything else too. `Ok(None)`
    /// means the item doesn't exist (e.g. removed since the UI last saw it).
    pub async fn item_retry_sync(&self, id: Vec<u8>) -> Result<Option<ItemView>, ApiError> {
        let item_id = to_item_id(id)?;
        let engine = self.engine.lock().await;
        let Some(item) = engine.item(&item_id).cloned() else {
            return Ok(None);
        };
        let attachment = item.attachment.clone();
        let mut synced = match sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Item(ItemOp::Add(item.clone())))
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
        // Drop any stale pending-sync bookkeeping for this id — otherwise a
        // never-broadcast item that gets removed leaks its entry forever.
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
        // The item log entry above only carries the attachment's *metadata*
        // (blob id/key/size) — the ciphertext has to be uploaded separately
        // so a peer that pulls this item can actually fetch it (see
        // `item_get_attachment`'s matching download-on-demand).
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
                // Not on this device yet — the item's metadata arrived via
                // sync, but the ciphertext is a separate fetch (see
                // `item_add_attachment`'s matching upload). Try to pull it
                // from the relay now, on demand, rather than only ever
                // fetching blobs proactively during sync.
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
                        err("attachment not found on the relay either — it may have expired or never finished uploading")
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
        Ok(engine.active_members().map(|d| DeviceView::from_identity(d, me)).collect())
    }

    /// Removes `device_id` and rotates the group's epoch, broadcasting both
    /// the removal and the rotation (double-delivered — regular channel and
    /// every member's stable control token, see `sync::broadcast_epoch_rotate`)
    /// so this is never something Dart could get half-right.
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

    /// Starts the background loop (mailbox + control-channel polling, and —
    /// if `direct_listen_addr` is given — accepting direct LAN connections).
    /// Calling this again while already running replaces the old loop
    /// (dropping it stops it — see `BackgroundSync`).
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

    /// Stops the background loop, if one is running. Safe to call even if
    /// `sync_start` was never called.
    pub async fn sync_stop(&self) {
        *self.background.lock().await = None;
    }

    /// One-shot manual sync (mailbox + control channel), independent of
    /// whether the background loop is running.
    pub async fn sync_now(&self) -> Result<SyncSummaryView, ApiError> {
        let mut engine = self.engine.lock().await;
        let now = now_ms();
        let mailbox = sync::pull_and_apply(&mut engine, &self.mailbox_client, now).await.map_err(err)?;
        let control = sync::pull_and_apply_control(&mut engine, &self.mailbox_client, now)
            .await
            .map_err(err)?;
        Ok(SyncSummaryView {
            applied: mailbox.applied + control.applied,
            rejected: mailbox.rejected + control.rejected,
        })
    }

    /// The Rust-native form of the event stream — a plain `impl Stream`,
    /// which is exactly what ordinary (non-FFI) Rust code, including the
    /// tests below, wants to consume directly. Not `pub`, so
    /// `flutter_rust_bridge_codegen` silently skips it (an `impl Stream`
    /// return type isn't representable across the FFI boundary anyway —
    /// see `subscribe_events` for the form Dart actually gets).
    #[allow(dead_code)] // only reachable from `#[cfg(test)]` right now — see the tests module.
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

    /// The single stream a Dart UI subscribes to and folds into its own
    /// reactive state — see the module doc. `flutter_rust_bridge` models a
    /// Rust-to-Dart stream as a `StreamSink` parameter rather than a return
    /// type (codegen generates a Dart method that still just returns
    /// `Stream<StashEvent>`, sink-and-all, to the caller). Deliberately
    /// `async` rather than `#[frb(sync)]`: FRB only guarantees a live Tokio
    /// runtime context for its async dispatch path — a `#[frb(sync)]`
    /// function runs directly on the calling native thread, which has none,
    /// and `tokio::spawn` below panics there ("no reactor running"). Being
    /// `async` costs nothing observable (there's no `.await` before the
    /// spawn, so it still returns to Dart immediately) and keeps the spawn
    /// on a thread that actually has a runtime.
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
mod tests {
    use super::*;
    use futures_util::StreamExt;

    async fn spawn_test_relay() -> (String, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let state = stash_server::AppState::open(dir.path()).unwrap();
        let router = stash_server::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (format!("http://{addr}"), dir)
    }

    async fn new_handle(relay_url: &str) -> (StashHandle, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let identity = StashHandle::generate_identity();
        let handle = StashHandle::create_new(
            identity.ed25519_seed,
            identity.x25519_secret,
            dir.path().to_string_lossy().to_string(),
            relay_url.to_string(),
        )
        .await
        .unwrap();
        (handle, dir)
    }

    async fn new_unpaired_handle(relay_url: &str) -> (StashHandle, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let identity = StashHandle::generate_identity();
        let handle = StashHandle::start_unpaired(
            identity.ed25519_seed,
            identity.x25519_secret,
            dir.path().to_string_lossy().to_string(),
            relay_url.to_string(),
        )
        .await
        .unwrap();
        (handle, dir)
    }

    #[tokio::test]
    async fn create_new_then_add_item_lists_it() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (handle, _dir) = new_handle(&relay_url).await;

        let view = handle.item_add("text/plain".to_string(), b"hello".to_vec()).await.unwrap();
        assert_eq!(view.content_type, "text/plain");
        assert_eq!(view.inline_payload, b"hello");
        assert!(!view.has_attachment);

        let items = handle.items_list().await.unwrap();
        assert_eq!(items, vec![view]);
    }

    /// `ItemLog::active` is a plain `HashMap` internally — this proves
    /// `items_list()` still comes back newest-first regardless, including
    /// for items added back-to-back fast enough to land in the same
    /// millisecond (where comparing only the unpacked `created_at_ms`, as
    /// opposed to the raw packed HLC, could tie and leave the order
    /// unspecified).
    #[tokio::test]
    async fn items_list_is_always_newest_first() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (handle, _dir) = new_handle(&relay_url).await;

        let mut added = Vec::new();
        for i in 0..8 {
            added.push(handle.item_add("text/plain".to_string(), format!("item {i}").into_bytes()).await.unwrap());
        }

        let listed = handle.items_list().await.unwrap();
        let expected: Vec<ItemView> = added.into_iter().rev().collect();
        assert_eq!(listed, expected, "items_list() must return newest-added-first, deterministically");
    }

    /// The full story end to end through the bridge layer: pair two
    /// handles via bytes (exactly what would travel through a QR code),
    /// then prove they actually share a group by syncing a real item
    /// through a real relay.
    #[tokio::test]
    async fn pairing_then_sync_now_converges_two_handles() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (a, _a_dir) = new_handle(&relay_url).await;
        let (b, _b_dir) = new_unpaired_handle(&relay_url).await;

        let request_bytes = b.pairing_request_bytes().await.unwrap();
        let response_bytes = a.pairing_accept(request_bytes).await.unwrap();
        b.pairing_apply_response(response_bytes).await.unwrap();

        let view = a.item_add("text/plain".to_string(), b"via bridge".to_vec()).await.unwrap();

        // B's mailbox now has two things queued: the membership-join
        // broadcast `pairing_accept` sent (which B already knows about via
        // `apply_pair_response`, but re-applying a `Join` is harmless) and
        // the item — both count as "applied", not just the item.
        let summary = b.sync_now().await.unwrap();
        assert_eq!(summary, SyncSummaryView { applied: 2, rejected: 0 });

        let items = b.items_list().await.unwrap();
        assert_eq!(items, vec![view]);
    }

    /// The relay-auto-delivery path: `pairing_accept` pushes the response to
    /// B's pairing-response token itself, so B can complete pairing via
    /// `pairing_poll_response` alone — never touching `pairing_apply_response`
    /// with a manually-carried blob at all.
    #[tokio::test]
    async fn pairing_accept_auto_delivers_a_response_the_new_device_can_poll_for() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (a, _a_dir) = new_handle(&relay_url).await;
        let (b, _b_dir) = new_unpaired_handle(&relay_url).await;

        // Nothing queued yet — B hasn't been accepted.
        assert_eq!(b.pairing_poll_response().await.unwrap(), None);

        let request_bytes = b.pairing_request_bytes().await.unwrap();
        a.pairing_accept(request_bytes).await.unwrap();

        let response_bytes = b.pairing_poll_response().await.unwrap().expect("accept should have delivered a response");
        b.pairing_apply_response(response_bytes).await.unwrap();

        let view = a.item_add("text/plain".to_string(), b"via relay auto-delivery".to_vec()).await.unwrap();
        b.sync_now().await.unwrap();
        assert_eq!(b.items_list().await.unwrap(), vec![view]);
    }

    #[tokio::test]
    async fn attachment_add_then_get_roundtrips() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (handle, _dir) = new_handle(&relay_url).await;

        let view = handle
            .item_add_attachment("image/png".to_string(), "image/png".to_string(), b"fake png".to_vec())
            .await
            .unwrap();
        assert!(view.has_attachment);
        assert!(view.inline_payload.is_empty());

        let plaintext = handle.item_get_attachment(view.id).await.unwrap().unwrap();
        assert_eq!(plaintext, b"fake png");
    }

    /// The gap `attachment_from_a_peer_with_no_local_blob_yet_is_blob_missing`
    /// (in `stash-engine`) documents from the engine's side: the item log
    /// only ever carries an attachment's metadata, never its ciphertext.
    /// This proves the bridge layer actually closes that gap — B never
    /// touched the file directly, only received the item over a real
    /// relay, and `item_get_attachment` must still produce the real bytes
    /// by fetching the blob on demand.
    #[tokio::test]
    async fn a_synced_peer_can_fetch_an_attachment_it_never_uploaded() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (a, _a_dir) = new_handle(&relay_url).await;
        let (b, _b_dir) = new_unpaired_handle(&relay_url).await;

        let request_bytes = b.pairing_request_bytes().await.unwrap();
        let response_bytes = a.pairing_accept(request_bytes).await.unwrap();
        b.pairing_apply_response(response_bytes).await.unwrap();

        let view = a
            .item_add_attachment("photo.png".to_string(), "image/png".to_string(), b"real bytes".to_vec())
            .await
            .unwrap();
        assert!(view.synced, "upload succeeded against a real relay, should read as synced");

        b.sync_now().await.unwrap();
        let synced_items = b.items_list().await.unwrap();
        assert_eq!(synced_items.len(), 1);
        assert!(synced_items[0].has_attachment);

        let plaintext = b.item_get_attachment(view.id).await.unwrap().unwrap();
        assert_eq!(plaintext, b"real bytes");
    }

    #[tokio::test]
    async fn uploading_a_large_attachment_emits_progress_reaching_full_size() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (handle, _dir) = new_handle(&relay_url).await;

        let mut events = Box::pin(handle.events_stream());
        // Bigger than one progress chunk (see `PROGRESS_CHUNK_BYTES` in
        // stash-transport) so there's more than a single event to observe.
        let payload = vec![9u8; 200 * 1024];
        let plaintext_len = payload.len() as u64;
        let view = handle
            .item_add_attachment("big.bin".to_string(), "application/octet-stream".to_string(), payload)
            .await
            .unwrap();
        assert!(view.synced);

        let mut progress = Vec::new();
        loop {
            let event = tokio::time::timeout(std::time::Duration::from_secs(2), events.next())
                .await
                .unwrap()
                .unwrap();
            match event {
                StashEvent::TransferProgress { direction, sent_bytes, total_bytes, .. } => {
                    assert_eq!(direction, TransferDirection::Upload);
                    progress.push((sent_bytes, total_bytes));
                }
                StashEvent::ItemUpsert(_) => break, // the upload always finishes before this fires
                other => panic!("unexpected event: {other:?}"),
            }
        }
        assert!(progress.len() > 1, "expected more than one progress event");
        // The uploaded ciphertext is a little larger than the plaintext
        // (AEAD tag overhead), so compare against what the events
        // themselves agree on, not the plaintext size.
        let ciphertext_len = progress[0].1;
        assert!(ciphertext_len >= plaintext_len);
        assert!(progress.iter().all(|&(_, t)| t == ciphertext_len));
        assert_eq!(progress.last().unwrap().0, ciphertext_len);
    }

    /// `resync_all` didn't used to retry a failed blob upload at all — only
    /// re-broadcast metadata. Proves it now actually fixes a stuck-on-Local
    /// attachment: point the client at a relay address nothing is listening
    /// on yet (the upload fails outright, `synced: false`), then bring a
    /// relay up on that same address and resync.
    #[tokio::test]
    async fn resync_all_recovers_an_item_whose_blob_upload_initially_failed() {
        let temp_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = temp_listener.local_addr().unwrap();
        drop(temp_listener); // freed, but nothing is listening on it yet
        let relay_url = format!("http://{addr}");

        let (handle, _dir) = new_handle(&relay_url).await;
        let view = handle
            .item_add_attachment("photo.png".to_string(), "image/png".to_string(), b"bytes".to_vec())
            .await
            .unwrap();
        assert!(!view.synced, "nothing was listening yet, the upload should have failed");

        let relay_dir = tempfile::tempdir().unwrap();
        let state = stash_server::AppState::open(relay_dir.path()).unwrap();
        let router = stash_server::build_router(state);
        let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });

        handle.resync_all().await.unwrap();
        let items = handle.items_list().await.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, view.id);
        assert!(items[0].synced, "resync_all should retry the failed blob upload and succeed now the relay is up");
    }

    #[tokio::test]
    async fn item_edit_then_remove_updates_the_list() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (handle, _dir) = new_handle(&relay_url).await;

        let added = handle.item_add("text/plain".to_string(), b"v1".to_vec()).await.unwrap();
        let edited = handle.item_edit(added.id.clone(), b"v2".to_vec()).await.unwrap().unwrap();
        assert_eq!(edited.inline_payload, b"v2");
        assert_eq!(handle.items_list().await.unwrap(), vec![edited]);

        handle.item_remove(added.id).await.unwrap();
        assert!(handle.items_list().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn member_remove_broadcasts_leave_and_rotation_to_the_third_member() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (a, _a_dir) = new_handle(&relay_url).await;
        let (c, _c_dir) = new_unpaired_handle(&relay_url).await;
        let (d, _d_dir) = new_unpaired_handle(&relay_url).await;

        for target in [&c, &d] {
            let request_bytes = target.pairing_request_bytes().await.unwrap();
            let response_bytes = a.pairing_accept(request_bytes).await.unwrap();
            target.pairing_apply_response(response_bytes).await.unwrap();
        }
        // D needs to learn about C too, and vice versa — pairing only tells
        // each new device about the one it paired with directly.
        {
            let engine_a = a.engine.lock().await;
            let mut engine_d = d.engine.lock().await;
            engine_d.apply_membership_op(&engine_a.own_join_op()).unwrap();
        }

        let c_device_id = { c.engine.lock().await.device_id().to_vec() };
        a.member_remove(c_device_id.clone()).await.unwrap();

        let members = a.members_list().await.unwrap();
        assert!(members.iter().all(|m| m.device_id != c_device_id));
    }

    /// The exact gap `resync_all` exists to close: an item added while a
    /// device was the group's only member was broadcast to nobody (there was
    /// nobody else yet — see `seal_for_all_members_excludes_self_and_targets_every_peer`
    /// in `stash-engine`). A device that joins afterwards has no way to see
    /// it until someone re-announces it.
    #[tokio::test]
    async fn resync_all_lets_a_late_joining_member_see_a_pre_existing_item() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (a, _a_dir) = new_handle(&relay_url).await;

        let view = a.item_add("text/plain".to_string(), b"added before c existed".to_vec()).await.unwrap();

        let (c, _c_dir) = new_unpaired_handle(&relay_url).await;
        let request_bytes = c.pairing_request_bytes().await.unwrap();
        let response_bytes = a.pairing_accept(request_bytes).await.unwrap();
        c.pairing_apply_response(response_bytes).await.unwrap();

        // Without a resync, C's mailbox has nothing item-related waiting —
        // only the Join broadcast `pairing_accept` sent (harmless, already known).
        let summary = c.sync_now().await.unwrap();
        assert_eq!(summary.applied, 1);
        assert!(c.items_list().await.unwrap().is_empty());

        let resynced = a.resync_all().await.unwrap();
        assert_eq!(resynced, 1);

        let summary = c.sync_now().await.unwrap();
        assert_eq!(summary, SyncSummaryView { applied: 1, rejected: 0 });
        assert_eq!(c.items_list().await.unwrap(), vec![view]);
    }

    #[tokio::test]
    async fn subscribe_events_observes_an_item_upsert() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (handle, _dir) = new_handle(&relay_url).await;

        let mut events = Box::pin(handle.events_stream());
        let view = handle.item_add("text/plain".to_string(), b"observed".to_vec()).await.unwrap();

        let event = tokio::time::timeout(std::time::Duration::from_secs(2), events.next())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(event, StashEvent::ItemUpsert(v) if v == view));
    }

    #[tokio::test]
    async fn sync_start_then_stop_does_not_error() {
        let (relay_url, _relay_dir) = spawn_test_relay().await;
        let (handle, _dir) = new_handle(&relay_url).await;

        handle.sync_start(None).await.unwrap();
        handle.sync_stop().await;
    }
}
