//! Exposed Rust functions & Dart Stream sinks. Keep this a thin adapter over
//! `stash-engine` — no domain logic lives here, only: (1) translating
//! between FRB-friendly types (`Vec<u8>`, plain structs) and the real
//! internal ones, (2) orchestrating "mutate, then broadcast" so Dart never
//! has to know that a `member_remove` needs `broadcast_epoch_rotate`
//! specifically while `item_add` needs plain `broadcast`, and (3) turning
//! `BackgroundSync`'s ticks into a single `StashEvent` stream a Dart UI can
//! fold into its own state.
//!
//! Tested as ordinary Rust too (see the `tests` module — real relay, real
//! `Engine`s, nothing mocked) — `flutter_rust_bridge_codegen generate` (see
//! `justfile`'s `codegen`) regenerates `frb_generated.rs`/the Dart bindings
//! from this file's public API whenever it changes.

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

fn build_storage_key(storage_key: Vec<u8>) -> Result<stash_storage::StorageKey, ApiError> {
    storage_key.try_into().map_err(|_| ApiError {
        message: "storage key must be 32 bytes".to_string(),
    })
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
    /// What the item is, for rendering and filtering — computed Rust-side
    /// (`stash_search::classify`) so the app and search agree on it.
    pub kind: ItemKind,
}

/// Mirrors `stash_search::ItemKind` (kept FRB-free on purpose).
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

/// Mirrors `stash_search::SortOrder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    CreatedDesc,
    CreatedAsc,
    ModifiedDesc,
    /// Best text match first; same as `CreatedDesc` with no search text.
    Relevance,
}

/// Mirrors `stash_search::GroupBy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    None,
    Kind,
    Date,
}

/// A dashboard search/filter — see `stash_search::Query` for semantics.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemQuery {
    /// Free text; every term must prefix-match. Empty = no text filter.
    pub text: String,
    /// Empty = every kind.
    pub kinds: Vec<ItemKind>,
    /// Inclusive, wall-clock ms.
    pub created_after_ms: Option<u64>,
    /// Exclusive, wall-clock ms.
    pub created_before_ms: Option<u64>,
    /// Only items whose last local change hasn't gone out (`ItemView::synced`).
    pub unsynced_only: bool,
    pub sort: SortOrder,
    pub group_by: GroupBy,
}

/// One section of `items_query` results, in display order. Never empty.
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
    /// A background poll failed (relay unreachable, wrong passphrase, bad
    /// URL, ...) — see `SyncTick::PollFailed`. Without this, background
    /// failures only ever reached stderr and sync just silently stopped.
    SyncError { message: String },
}

/// What `pairing_accept` hands back: the response bytes (for the manual
/// QR/paste fallback) plus whether the automatic relay delivery to the new
/// device actually went out, so the UI can say which path to use instead
/// of always claiming "sent automatically".
#[derive(Debug, Clone)]
pub struct PairAcceptResult {
    /// The device that was just added — so the UI can name it and track
    /// whether it ever actually completes joining.
    pub device_id: Vec<u8>,
    pub response_bytes: Vec<u8>,
    pub relay_delivered: bool,
    /// `None` when `relay_delivered` is true.
    pub relay_error: Option<String>,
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
    /// `relay_url: None` means this device has no relay at all — purely
    /// local use, or a group that hasn't chosen one yet (see
    /// docs/roadmap.md's "Relay choice" item). `mailbox_client` still
    /// always exists (see `MailboxClient::disabled`); every sync path
    /// already treats a sync failure as best-effort, so nothing here needs
    /// to special-case "no relay" beyond picking which constructor to call.
    async fn from_engine(engine: Engine, relay_url: Option<String>, relay_passphrase: Option<String>) -> Self {
        let (events, _) = broadcast::channel(256);
        // Empty string counts the same as `None` — a passphrase field left
        // blank in the app's relay-setup UI shouldn't derive a (weak, empty)
        // token and silently start sending real auth headers to a relay
        // that was never meant to require any.
        //
        // The KDF is deliberately slow (600k PBKDF2 rounds), so it runs on
        // tokio's blocking pool rather than stalling an async worker.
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

    /// Starts a brand-new, single-device stash. `storage_key` encrypts the
    /// local item log and epoch store at rest — 32 bytes, caller-generated
    /// and persisted wherever it already keeps other local secrets (the
    /// platform keychain, same as `ed25519_seed`/`x25519_secret`); see
    /// `stash_storage`'s crate doc and docs/roadmap.md's "desktop-only local
    /// encryption at rest". `relay_url: None` means this device has no
    /// relay at all — fine for purely local, single-device use; pairing a
    /// second device without ever configuring one on either side means
    /// there's currently no way for them to sync (see docs/roadmap.md's
    /// "Relay choice" and "Direct sync" items — LAN-direct isn't wired into
    /// the app yet). `relay_passphrase` is optional and only for a
    /// *private* relay (see `docs/roadmap.md`'s "Relay choice" item) —
    /// `None`/empty means today's public/open-relay behavior, unchanged.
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

    /// Starts a fresh device that hasn't joined any group yet — pair it
    /// into an existing one with `pairing_request_bytes`/`pairing_apply_response`.
    /// See `create_new` for what `storage_key`/`relay_passphrase` are.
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

    /// Resumes a previously-created stash from `data_dir`. `storage_key`
    /// must be the same key that `data_dir` was originally created with —
    /// see `create_new`; a wrong key surfaces as an `ApiError`, not silently
    /// wrong data. `relay_passphrase` must match whatever the relay this
    /// stash uses was (or wasn't) configured with — a wrong/missing
    /// passphrase against a private relay surfaces as ordinary sync
    /// failures (401s), not a dedicated error, since this constructor
    /// doesn't contact the relay itself.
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

    /// The new-device side: verifies `response_bytes` (scanned from the
    /// existing device's QR code) and adopts its membership + epoch.
    pub async fn pairing_apply_response(&self, response_bytes: Vec<u8>) -> Result<(), ApiError> {
        let response: PairResponse = wire::decode(&response_bytes).map_err(err)?;
        let mut engine = self.engine.lock().await;
        engine.apply_pair_response(&response).map_err(err)
    }

    /// Tells the group this device is in, so the accepting device (which
    /// lists us as pending until it hears from us) can tell the join really
    /// completed. Call once pairing is applied *and* the relay settings are
    /// final — the response may have switched this device to another relay.
    /// Best effort: with no relay, or an unreachable one, the accepting
    /// device keeps showing us as pending until our first real message.
    pub async fn pairing_announce(&self) -> Result<(), ApiError> {
        let engine = self.engine.lock().await;
        sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Membership(engine.own_join_op()))
            .await
            .map_err(err)
    }

    /// Whether `device_id` has sent this device anything valid since the
    /// process started — see `Engine::heard_from`.
    pub async fn member_heard_from(&self, device_id: Vec<u8>) -> bool {
        let Ok(id) = <DeviceId>::try_from(device_id.as_slice()) else {
            return false;
        };
        self.engine.lock().await.heard_from(&id)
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
        // Newest-added first — `items_query`'s defaults, flattened.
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

    /// Searches, filters, sorts and groups the active items (see
    /// `stash-search`). `utc_offset_minutes` is the viewer's current offset
    /// from UTC, so `GroupBy::Date` buckets follow their local calendar days.
    pub async fn items_query(&self, query: ItemQuery, utc_offset_minutes: i32) -> Result<Vec<ItemGroup>, ApiError> {
        let only = query
            .unsynced_only
            .then(|| self.pending_sync.lock().unwrap().clone());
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
#[path = "api_tests.rs"]
mod tests;
