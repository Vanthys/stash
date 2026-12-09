//! A running stash: the engine plus its relay client, background sync,
//! thumbnail cache and the bookkeeping between them. Each method is a whole
//! user action (store, broadcast, upload), and every change is reported on
//! one `SessionEvent` stream, whether it was made here or by a peer.

mod actions;
mod attachments;
mod code_pairing;
mod items;
mod lan;
mod members;
mod nearby;
mod pair_link;
mod pairing;
mod reconcile;
mod syncing;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex as StdMutex, RwLock};
use std::time::Instant;

use stash_schema::version::VersionError;
use stash_storage::{PairRequestStore, StorageError, ThumbnailStore};
use stash_transport::{DirectError, MailboxClient, RelayLimits, TransportError};
use tokio::sync::{Mutex as AsyncMutex, Notify, mpsc};

use stash_engine::background::BackgroundSync;
use stash_engine::sync::{self, SyncError};
use stash_engine::{AttachmentError, EditError, Engine, EngineError, MembershipChange, OpenError};

pub use attachments::{BlobLocation, DEFAULT_UPLOAD_LIMIT};
pub use lan::LanStatus;
pub use nearby::{NearbyEvent, PairFailure, Pairable};
pub use pairing::{PAIR_REQUEST_TTL_MS, PairAccepted};

// The types this API is written in, so callers need no other stash crate.
pub use stash_crdt::{hlc, new_item_id};
pub use stash_crypto::DeviceIdentity;
pub use stash_engine::sync::SyncSummary;
pub use stash_schema::{
    Attachment, BlobId, DeviceId, GroupId, ItemId, PROTOCOL_VERSION, RelayUse, StashItem, Transports,
};
pub use stash_search::{
    GroupBy, GroupKey, ItemKind, Query, SortOrder, classify_attachment, classify_file, shared_kind,
};
pub use stash_storage::StorageKey;

/// One envelope per member, sealed under the engine lock for `Session::push`.
type Sealed = Vec<stash_engine::SealedFor>;

/// Sealed messages for `Session::deliver`.
#[derive(Clone)]
enum Outbound {
    Mailbox(Sealed),
    Control(Vec<stash_engine::ControlFor>),
}

impl Outbound {
    async fn send(self, client: &MailboxClient) -> Result<(), SyncError> {
        match self {
            Outbound::Mailbox(sealed) => sync::push_sealed(client, sealed).await,
            Outbound::Control(sealed) => sync::push_control(client, sealed).await,
        }
    }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock is before the Unix epoch")
        .as_millis() as u64
}

/// How a session gets its engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// A new single-device stash.
    Genesis,
    /// A device that will join a group.
    Unpaired,
    /// Reopens the stash in `data_dir`.
    Existing,
}

pub struct SessionConfig {
    pub identity: DeviceIdentity,
    pub data_dir: PathBuf,
    /// Encrypts local data at rest. A wrong key fails `Start::Existing`.
    pub storage_key: StorageKey,
    /// `None` means no relay.
    pub relay: Option<Relay>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relay {
    pub url: String,
    /// Only for a private relay. Empty means none. A wrong one shows up as sync errors.
    pub passphrase: Option<String>,
}

impl Relay {
    /// The KDF behind a passphrase is slow, so this runs it on the blocking pool.
    async fn connect(relay: Option<&Relay>) -> MailboxClient {
        let Some(relay) = relay else {
            return MailboxClient::disabled();
        };
        // An empty passphrase means no auth, not a token derived from "".
        let auth_token = match relay.passphrase.clone().filter(|p| !p.is_empty()) {
            Some(p) => Some(
                tokio::task::spawn_blocking(move || stash_crypto::derive_relay_token(p.as_bytes()))
                    .await
                    .expect("relay token derivation never panics"),
            ),
            None => None,
        };
        MailboxClient::with_auth(relay.url.clone(), auth_token)
    }
}

struct Connection {
    relay: Option<Relay>,
    client: MailboxClient,
}

/// What `deliver` couldn't send to one member, because it isn't nearby and
/// doesn't read the relay. Sent once it can get it. Session-local.
#[derive(Default)]
struct Held {
    /// Oldest first. Stay here while they're retried, so a confirmation
    /// meanwhile still finds them.
    sends: VecDeque<HeldSend>,
    /// Items whose send was dropped for room, which only a catch-up brings.
    dropped: HashSet<ItemId>,
    /// A `flush_held` is under way, so another doesn't send the same again.
    flushing: bool,
}

impl Held {
    /// The items it holds, which don't count as synced meanwhile.
    fn items(&self) -> impl Iterator<Item = ItemId> + '_ {
        self.sends
            .iter()
            .filter_map(|send| send.item)
            .chain(self.dropped.iter().copied())
    }
}

/// One held `deliver` to a member.
struct HeldSend {
    /// Tells it apart while it's retried.
    seq: u64,
    /// Its LAN frames and the same envelopes for the relay.
    frames: Vec<Vec<u8>>,
    relay: Outbound,
    /// Already left on the relay for a member that has one but doesn't
    /// poll, so it isn't sent there again until the member polls.
    on_relay: bool,
    /// The item it carries, if any.
    item: Option<ItemId>,
}

/// What `pause` stopped.
#[derive(Debug, Clone, Copy)]
struct Paused {
    lan: bool,
    polling: bool,
}

/// An item as the app shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemSnapshot {
    pub item: StashItem,
    pub group_name: Option<String>,
    /// Whether this device's last add or edit reached every member, or the
    /// relay for those that read it. Session-local: every item reads as
    /// synced after a restart.
    pub synced: bool,
    pub kind: ItemKind,
}

impl ItemSnapshot {
    fn new(engine: &Engine, item: &StashItem, synced: bool) -> Self {
        Self {
            item: item.clone(),
            group_name: item.group_id.and_then(|id| engine.group_name(&id)).map(str::to_string),
            synced,
            kind: stash_search::classify(item),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPath {
    Direct,
    Relay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Debug, Clone)]
pub enum SessionEvent {
    /// Added or changed, here or by a peer.
    ItemUpsert(ItemSnapshot),
    ItemRemoved(ItemId),
    MemberJoined(DeviceId),
    MemberLeft(DeviceId),
    EpochChanged(u64),
    SyncCompleted {
        path: SyncPath,
        summary: SyncSummary,
    },
    /// `total_bytes` is 0 when unknown. The item's next `ItemUpsert` ends it.
    TransferProgress {
        item_id: ItemId,
        direction: TransferDirection,
        sent_bytes: u64,
        total_bytes: u64,
    },
    /// A background poll failed.
    SyncError(String),
    /// The relay refused this device's passphrase, or wants one it didn't get.
    RelayPassphraseRejected,
    /// A member became reachable on the LAN, or stopped being.
    NearbyChanged,
    /// Another member removed this device. Sent once.
    RemovedFromGroup,
    /// How a nearby pairing goes.
    Nearby(NearbyEvent),
}

#[derive(Debug)]
pub enum SessionError {
    Open(OpenError),
    Storage(StorageError),
    Io(std::io::Error),
    Engine(EngineError),
    Edit(EditError),
    Attachment(AttachmentError),
    Rotation(stash_crdt::RotationError),
    Sync(SyncError),
    Transport(TransportError),
    Direct(DirectError),
    /// `add_item` got a blob id that `stage_attachment` didn't return.
    NotStaged,
    /// Neither this device, a nearby one nor the relay has the blob. The
    /// members were asked to upload it.
    BlobRequested,
    /// As `BlobRequested`, but nobody was asked.
    BlobElsewhere,
    /// Pairing bytes from another protocol version.
    Incompatible(VersionError),
    /// Pairing bytes that don't decode.
    NotAPairingCode,
    /// A request code older than `PAIR_REQUEST_TTL_MS`.
    PairingCodeExpired,
    /// A response code made for another request code, one that expired, or
    /// one shown before this app restarted.
    WrongPairingCode,
    /// Nearby pairing can't start.
    Nearby(String),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::Open(e) => write!(f, "{e}"),
            SessionError::Storage(e) => write!(f, "{e}"),
            SessionError::Io(e) => write!(f, "{e}"),
            SessionError::Engine(e) => write!(f, "{e}"),
            SessionError::Edit(e) => write!(f, "{e}"),
            SessionError::Attachment(e) => write!(f, "{e}"),
            SessionError::Rotation(e) => write!(f, "{e}"),
            SessionError::Sync(e) => write!(f, "{e}"),
            SessionError::Transport(e) => write!(f, "{e}"),
            SessionError::Direct(e) => write!(f, "{e}"),
            SessionError::NotStaged => write!(f, "attachment was not staged"),
            SessionError::BlobRequested => write!(
                f,
                "This attachment is only on another device, which was asked to upload it. It downloads here once that device is online."
            ),
            SessionError::BlobElsewhere => write!(f, "This attachment is only on another device."),
            SessionError::Incompatible(e) => write!(f, "{e}"),
            SessionError::NotAPairingCode => write!(f, "not a stash pairing code"),
            SessionError::PairingCodeExpired => write!(
                f,
                "This pairing code has expired. Show a new one on the device that joins."
            ),
            SessionError::WrongPairingCode => write!(
                f,
                "This code answers another pairing code, or one that expired. Scan the new device's current code again."
            ),
            SessionError::Nearby(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SessionError {}

macro_rules! from_error {
    ($($source:ty => $variant:ident),* $(,)?) => {
        $(impl From<$source> for SessionError {
            fn from(e: $source) -> Self {
                SessionError::$variant(e)
            }
        })*
    };
}

from_error! {
    OpenError => Open,
    StorageError => Storage,
    std::io::Error => Io,
    EngineError => Engine,
    EditError => Edit,
    AttachmentError => Attachment,
    stash_crdt::RotationError => Rotation,
    SyncError => Sync,
    TransportError => Transport,
    DirectError => Direct,
}

/// Every subscriber gets every event, in order, through a queue of its own,
/// so a burst of `TransferProgress` can't push out the changes the app must see.
#[derive(Clone, Default)]
struct Events(Arc<StdMutex<Vec<mpsc::UnboundedSender<SessionEvent>>>>);

impl Events {
    fn subscribe(&self) -> mpsc::UnboundedReceiver<SessionEvent> {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.0.lock().unwrap().push(sender);
        receiver
    }

    /// Forgets subscribers that dropped their receiver.
    fn send(&self, event: SessionEvent) {
        self.0
            .lock()
            .unwrap()
            .retain(|sender| sender.send(event.clone()).is_ok());
    }
}

pub struct Session {
    engine: Arc<AsyncMutex<Engine>>,
    /// Swapped by `set_relay`.
    connection: RwLock<Connection>,
    events: Events,
    /// Relay polling, while on.
    background: AsyncMutex<Option<BackgroundSync>>,
    /// The LAN listener and mDNS, while on.
    lan: AsyncMutex<Option<lan::Lan>>,
    /// Members reachable on the LAN right now.
    peers: StdMutex<HashMap<DeviceId, lan::Peer>>,
    /// When each member was last reached or heard from on the LAN.
    lan_seen: StdMutex<HashMap<DeviceId, u64>>,
    /// Items whose last local add or edit failed to broadcast.
    pending_sync: StdMutex<HashSet<ItemId>>,
    /// Items with a `sync_item` run in progress.
    syncing: StdMutex<HashSet<ItemId>>,
    /// Encrypted by `stage_attachment`, waiting for `add_item`.
    staged: StdMutex<HashMap<BlobId, Attachment>>,
    /// Blobs uploaded this session, so a retry skips them. `resync_all` clears it.
    uploaded: StdMutex<HashSet<BlobId>>,
    /// The largest blob that goes to the relay before a device asks for it.
    upload_limit: AtomicU64,
    /// What the relay last reported, and when. `set_relay` clears it.
    relay_limits: StdMutex<Option<(Instant, Option<RelayLimits>)>>,
    /// Attachments this device asked the members for, until they arrive.
    wanted: StdMutex<HashMap<BlobId, attachments::Wanted>>,
    /// Blobs this device has that members asked for, to upload.
    blob_requests: StdMutex<Vec<BlobId>>,
    /// Held while those uploads and downloads run, so only one run does.
    transfers: AsyncMutex<()>,
    /// What this device lacks from each member, see `reconcile`.
    reconciling: StdMutex<reconcile::Reconciling>,
    /// Held by the background reconciliation, so only one runs.
    reconcile_run: AsyncMutex<()>,
    /// Membership messages the relay didn't take, oldest first. Session-local.
    unsent: StdMutex<Vec<(Outbound, String)>>,
    /// Per member, see `Held`.
    held: StdMutex<HashMap<DeviceId, Held>>,
    /// Set while the app is in the background.
    paused: AsyncMutex<Option<Paused>>,
    /// Held while transports are announced, so announcements go out in order.
    announcing: AsyncMutex<()>,
    /// Set once `SessionEvent::RemovedFromGroup` was sent.
    removal_reported: StdMutex<bool>,
    /// Nearby pairing, while a pairing screen is open.
    nearby: StdMutex<nearby::Nearby>,
    /// The secret and creation time of each request code shown, newest last.
    /// Dropped after `PAIR_REQUEST_TTL_MS`, whatever a code claims, or once
    /// this device joined. Kept in `pair_request_store` across restarts.
    pair_requests: StdMutex<Vec<([u8; 32], u64)>>,
    pair_request_store: PairRequestStore,
    /// Wakes the LAN presence loop when membership or the epoch changes.
    presence_recheck: Arc<Notify>,
    thumbnails: ThumbnailStore,
}

impl Session {
    pub async fn open(config: SessionConfig, start: Start) -> Result<Self, SessionError> {
        let SessionConfig {
            identity,
            data_dir,
            storage_key,
            relay,
        } = config;
        let engine = match start {
            Start::Genesis => Engine::new_genesis_with_storage(identity, &data_dir, storage_key)?,
            Start::Unpaired => Engine::new_unpaired_with_storage(identity, &data_dir, storage_key)?,
            Start::Existing => Engine::open(identity, &data_dir, storage_key)?,
        };
        let thumbnails = ThumbnailStore::open(data_dir.join("thumbnails"), storage_key)?;
        let pair_request_store = PairRequestStore::open(data_dir.join("pair_requests.sqlite3"), storage_key)?;
        let pair_requests = if engine.current_epoch().is_some() {
            pair_request_store.clear()?;
            Vec::new()
        } else {
            pair_request_store.remove_before(now_ms().saturating_sub(pairing::PAIR_REQUEST_TTL_MS))?;
            // Losing them only means showing a new code, so they never block opening.
            pair_request_store.all().unwrap_or_else(|e| {
                log::warn!("dropping unreadable pairing codes: {e}");
                let _ = pair_request_store.clear();
                Vec::new()
            })
        };
        let client = Relay::connect(relay.as_ref()).await;
        Ok(Self {
            engine: Arc::new(AsyncMutex::new(engine)),
            connection: RwLock::new(Connection { relay, client }),
            events: Events::default(),
            background: AsyncMutex::new(None),
            lan: AsyncMutex::new(None),
            peers: StdMutex::default(),
            lan_seen: StdMutex::default(),
            pending_sync: StdMutex::default(),
            syncing: StdMutex::default(),
            staged: StdMutex::default(),
            uploaded: StdMutex::default(),
            upload_limit: AtomicU64::new(DEFAULT_UPLOAD_LIMIT),
            relay_limits: StdMutex::default(),
            wanted: StdMutex::default(),
            blob_requests: StdMutex::default(),
            transfers: AsyncMutex::new(()),
            reconciling: StdMutex::default(),
            reconcile_run: AsyncMutex::new(()),
            unsent: StdMutex::default(),
            held: StdMutex::default(),
            paused: AsyncMutex::new(None),
            announcing: AsyncMutex::new(()),
            removal_reported: StdMutex::default(),
            nearby: StdMutex::default(),
            pair_requests: StdMutex::new(pair_requests),
            pair_request_store,
            presence_recheck: Arc::default(),
            thumbnails,
        })
    }

    /// For one call or task. `set_relay` may replace it at any time.
    fn relay(&self) -> MailboxClient {
        self.connection.read().unwrap().client.clone()
    }

    pub fn has_relay(&self) -> bool {
        self.connection.read().unwrap().relay.is_some()
    }

    /// Switches relays without reopening. A running background sync restarts on the new one.
    pub async fn set_relay(self: &Arc<Self>, relay: Option<Relay>) -> Result<(), SessionError> {
        if self.connection.read().unwrap().relay == relay {
            return Ok(());
        }
        let client = Relay::connect(relay.as_ref()).await;
        *self.connection.write().unwrap() = Connection { relay, client };
        // Blobs went to the old relay.
        self.uploaded.lock().unwrap().clear();
        *self.relay_limits.lock().unwrap() = None;
        if self.background.lock().await.is_some() {
            self.run_sync().await;
        }
        self.announce_transports_soon();
        // Not waited for either: a relay that doesn't answer would hang this.
        let session = Arc::clone(self);
        tokio::spawn(async move { session.flush_all_held().await });
        Ok(())
    }

    /// Events sent before subscribing are missed. Nothing is dropped, so an
    /// unread receiver keeps every event: drop it to unsubscribe.
    pub fn subscribe(&self) -> mpsc::UnboundedReceiver<SessionEvent> {
        self.events.subscribe()
    }

    pub async fn device_id(&self) -> DeviceId {
        self.engine.lock().await.device_id()
    }

    fn emit(&self, event: SessionEvent) {
        self.events.send(event);
    }

    /// Whether `sealed` went out without errors: to every member, or held
    /// for those that can't get it now. Failures are logged, not returned.
    /// `item` is what it carries, which isn't synced while held.
    /// Takes no engine, so callers release the lock before the network calls.
    async fn push(&self, sealed: Result<Sealed, EngineError>, what: &str, item: Option<ItemId>) -> bool {
        let pushed = match sealed {
            Ok(sealed) => self.deliver_item(Outbound::Mailbox(sealed), item).await,
            Err(e) => Err(e.into()),
        };
        match pushed {
            Ok(_) => true,
            Err(e) => {
                log::warn!("failed to broadcast {what}: {e}");
                false
            }
        }
    }

    /// Like `push`, but a message the relay didn't take is kept and sent again
    /// with the unsynced items: unlike an item, nothing else would resend it.
    /// Returns whether it went out now.
    async fn send_membership(&self, sealed: Result<Outbound, EngineError>, what: &str) -> bool {
        let outbound = match sealed {
            Ok(outbound) => outbound,
            Err(e) => {
                log::warn!("failed to seal {what}: {e}");
                return false;
            }
        };
        if let Err(e) = self.deliver(outbound.clone()).await {
            log::warn!("failed to send {what}, will retry: {e}");
            self.unsent.lock().unwrap().push((outbound, what.to_string()));
            return false;
        }
        true
    }

    /// Sends the kept membership messages again, in order, until one fails.
    async fn resend_membership(&self) {
        let unsent = std::mem::take(&mut *self.unsent.lock().unwrap());
        let mut pending = unsent.into_iter();
        while let Some((outbound, what)) = pending.next() {
            if let Err(e) = self.deliver(outbound.clone()).await {
                log::warn!("failed to resend {what}: {e}");
                let mut unsent = self.unsent.lock().unwrap();
                // Ahead of any that failed meanwhile, to keep the order.
                let newer = std::mem::take(&mut *unsent);
                unsent.extend(std::iter::once((outbound, what)).chain(pending).chain(newer));
                return;
            }
        }
    }

    /// Whether the item's last broadcast went out without errors, so it
    /// isn't retried. Held sends are tracked apart, see `push`.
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
            && !self
                .held
                .lock()
                .unwrap()
                .values()
                .any(|held| held.items().any(|id| id == *item_id))
    }

    fn snapshot(&self, engine: &Engine, item: &StashItem) -> ItemSnapshot {
        ItemSnapshot::new(engine, item, self.is_synced(&item.item_id))
    }

    /// Reports what peers changed since the last call, and a removal of this
    /// device. Sends the rotations owed for members that left on their own.
    async fn report_inbound(&self) {
        let mut engine = self.engine.lock().await;
        let mut out = Vec::new();
        let changes = engine.take_membership_changes();
        if !changes.is_empty() {
            self.membership_changed();
        }
        let new_epoch = changes.iter().any(|c| matches!(c, MembershipChange::Epoch(_)));
        for change in changes {
            out.push(match change {
                MembershipChange::Joined(device_id) => SessionEvent::MemberJoined(device_id),
                MembershipChange::Left(device_id) => {
                    self.forget_member(device_id);
                    SessionEvent::MemberLeft(device_id)
                }
                MembershipChange::Epoch(epoch) => SessionEvent::EpochChanged(epoch),
            });
        }
        for item_id in engine.take_remote_changes() {
            match engine.item(&item_id) {
                Some(item) => out.push(SessionEvent::ItemUpsert(self.snapshot(&engine, item))),
                None => {
                    self.pending_sync.lock().unwrap().remove(&item_id);
                    out.push(SessionEvent::ItemRemoved(item_id));
                }
            }
        }
        if engine.is_removed() {
            let mut reported = self.removal_reported.lock().unwrap();
            if !*reported {
                *reported = true;
                out.push(SessionEvent::RemovedFromGroup);
            }
        }
        let rotations = engine.take_rotations();
        let transports_changed = engine.take_transports_changes();
        let blob_requests = engine.take_blob_requests();
        let reconcile = engine.take_reconcile();
        let retimes: Vec<_> = engine
            .take_retimes()
            .into_iter()
            .map(|op| engine.seal_for_all_members(&stash_schema::LogEntry::Item(op)))
            .collect();
        drop(engine);
        // Uploaded by `run_transfers`.
        self.blob_requests.lock().unwrap().extend(blob_requests);
        for event in out {
            self.emit(event);
        }
        // Digests repair what doesn't get through.
        for sealed in retimes {
            self.push(sealed, "retime", None).await;
        }
        self.send_rotations(rotations).await;
        if new_epoch {
            self.retry_passed_over_peers().await;
        }
        for device_id in transports_changed {
            // Each hears back, so a new member learns this device's too. It
            // doesn't answer unless that changed something for it.
            self.announce_transports(Some(device_id)).await;
            self.flush_held(device_id).await;
        }
        self.reconcile_inbound(reconcile).await;
    }
}

/// Marks an item as syncing until dropped. `None` if it already is.
struct SyncClaim<'a> {
    syncing: &'a StdMutex<HashSet<ItemId>>,
    item_id: ItemId,
}

impl<'a> SyncClaim<'a> {
    fn new(syncing: &'a StdMutex<HashSet<ItemId>>, item_id: ItemId) -> Option<Self> {
        // Lazily, after the lock is released: a claim built and dropped here
        // would lock it again, and free the other run's claim.
        let claimed = syncing.lock().unwrap().insert(item_id);
        claimed.then(|| Self { syncing, item_id })
    }
}

impl Drop for SyncClaim<'_> {
    fn drop(&mut self) {
        self.syncing.lock().unwrap().remove(&self.item_id);
    }
}

#[cfg(test)]
mod tests;
