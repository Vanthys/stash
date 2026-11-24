//! The per-device state machine: identity, membership, current epoch, item
//! log and HLC clock, optionally persisted under a data directory.
//! The device's private keys are not persisted here; the caller reloads them.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use stash_crdt::{
    ControlError, EnvelopeError, EpochState, HlcClock, ItemLog, MembershipSet, PairingError, RotationError,
    RotationOutcome, accept_pair_request as crdt_accept_pair_request,
    apply_catchup_response as crdt_apply_catchup_response, apply_pair_response as crdt_apply_pair_response,
    apply_rotation, initiate_rotation, new_item_id, open_log_entry, reconcile, seal_log_entry, self_signed_join,
    signed_leave, verify_rotation, wrap_current_epoch,
};
use stash_crypto::{CryptoError, DeviceIdentity};
use stash_schema::{
    Attachment, BlobId, DeviceId, DevicePublicIdentity, Digest, EpochCatchupResponse, EpochRotate, GroupId, IdEntry,
    IdList, ItemId, ItemOp, LogEntry, MAX_INLINE_TEXT, MailboxToken, MembershipOp, PairRequest, PairResponse, RelayUse,
    SealedBytes, StashItem, Transports, WireEnvelope,
};
use stash_search::{GroupKey, Query, SearchIndex};
use stash_storage::{BlobStore, EpochStore, ItemOpStore, MembershipOpStore, StorageError, StorageKey, TransportsStore};

pub mod attachments;
pub mod background;
pub mod direct;
pub mod sync;

/// Name of the attachment that holds text over `MAX_INLINE_TEXT`.
const LONG_TEXT_NAME: &str = "note.txt";

pub struct Engine {
    identity: DeviceIdentity,
    membership: MembershipSet,
    /// `None` until paired or created via `new_genesis`.
    epoch: Option<EpochState>,
    /// The epoch before `epoch`, to recognise members that missed the rotation.
    previous_epoch: Option<EpochState>,
    /// The newest each member announced.
    transports: HashMap<DeviceId, Transports>,
    items: ItemLog,
    /// Never persisted; kept in step by `apply_item_op`.
    search: SearchIndex,
    clock: HlcClock,
    item_store: Option<ItemOpStore>,
    blob_store: Option<BlobStore>,
    membership_store: Option<MembershipOpStore>,
    epoch_store: Option<EpochStore>,
    transports_store: Option<TransportsStore>,
    /// Devices we've received a valid message from since process start.
    heard_from: HashSet<DeviceId>,
    /// Items changed by remote ops since the last `take_remote_changes`.
    remote_changes: Vec<ItemId>,
    /// Since the last `take_membership_changes`.
    membership_changes: Vec<MembershipChange>,
    /// Rotations this device started on its own, see `rotate_if_lowest`, to
    /// broadcast. See `take_rotations`.
    rotations: Vec<EpochRotate>,
    /// Members whose transports changed since the last `take_transports_changes`.
    transports_changes: Vec<DeviceId>,
    /// Blobs this device has that members asked for, see `take_blob_requests`.
    blob_requests: Vec<BlobId>,
    /// Reconciliation messages from members, see `take_reconcile`.
    reconcile_inbox: Vec<(DeviceId, Reconcile)>,
    /// See `take_retimes`.
    retimes: Vec<ItemOp>,
    /// Every version applied, without an item store, for `stored_versions`.
    unstored_versions: Vec<StashItem>,
}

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

/// A mailbox envelope and the member it's for.
pub type SealedFor = (DeviceId, MailboxToken, WireEnvelope);

/// A control envelope and the member it's for.
pub type ControlFor = (DeviceId, stash_schema::ControlEnvelope);

/// A change to the group that a remote op made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MembershipChange {
    Joined(DeviceId),
    Left(DeviceId),
    Epoch(u64),
}

#[derive(Debug)]
pub enum InboundEvent {
    ItemApplied,
    MembershipApplied,
    EpochRotationApplied(RotationOutcome),
    CatchupResponseApplied,
    TransportsApplied,
    BlobWanted,
    /// Kept for `take_reconcile`.
    Reconcile,
}

/// A member's part in finding out what this device and it hold differently.
/// Answered by the caller, see `Engine::answer_digest`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reconcile {
    Digest(Digest),
    IdList(IdList),
    Wanted(Vec<ItemId>),
}

/// What to send a member whose digest differs from this device's.
#[derive(Debug, Default)]
pub struct DigestAnswer {
    /// For the control channel, which it can open on any epoch: the
    /// membership history and the current epoch if it's behind, then the id
    /// lists of the buckets that differ.
    pub control: Vec<LogEntry>,
    /// Every group name, if those differ.
    pub names: Vec<ItemOp>,
}

impl Engine {
    fn new_bare(identity: DeviceIdentity) -> Self {
        let mut membership = MembershipSet::new();
        membership
            .apply(&self_signed_join(&identity))
            .expect("a device's own self-signed join always verifies");
        let clock = HlcClock::new(&identity.device_id());

        Self {
            epoch: None,
            previous_epoch: None,
            transports: HashMap::new(),
            identity,
            membership,
            items: ItemLog::new(),
            search: SearchIndex::new(),
            clock,
            heard_from: HashSet::new(),
            remote_changes: Vec::new(),
            membership_changes: Vec::new(),
            rotations: Vec::new(),
            transports_changes: Vec::new(),
            blob_requests: Vec::new(),
            reconcile_inbox: Vec::new(),
            retimes: Vec::new(),
            unstored_versions: Vec::new(),
            item_store: None,
            blob_store: None,
            membership_store: None,
            epoch_store: None,
            transports_store: None,
        }
    }

    /// Starts a new single-device stash at epoch 1.
    pub fn new_genesis(identity: DeviceIdentity) -> Self {
        let mut engine = Self::new_bare(identity);
        engine.epoch = Some(EpochState {
            epoch: 1,
            secret: stash_crypto::random_secret(),
        });
        engine
    }

    /// A device with no epoch yet, waiting to pair.
    pub fn new_unpaired(identity: DeviceIdentity) -> Self {
        Self::new_bare(identity)
    }

    /// Opens the stores and persists the in-memory self-join and epoch.
    /// `storage_key` encrypts the item log and epoch store at rest.
    fn attach_storage(&mut self, data_dir: &Path, storage_key: StorageKey) -> Result<(), OpenError> {
        let item_store = ItemOpStore::open(data_dir.join("items.sqlite3"), storage_key)?;
        let membership_store = MembershipOpStore::open(data_dir.join("membership.sqlite3"))?;
        let epoch_store = EpochStore::open(data_dir.join("epoch.sqlite3"), storage_key)?;
        let transports_store = TransportsStore::open(data_dir.join("transports.sqlite3"))?;
        let blob_store = BlobStore::open(data_dir.join("blobs"))?;

        membership_store.append(&self_signed_join(&self.identity))?;
        if let Some(epoch) = &self.epoch {
            epoch_store.save(epoch.epoch, &epoch.secret)?;
        }

        self.item_store = Some(item_store);
        self.membership_store = Some(membership_store);
        self.epoch_store = Some(epoch_store);
        self.transports_store = Some(transports_store);
        self.blob_store = Some(blob_store);
        Ok(())
    }

    pub fn new_genesis_with_storage(
        identity: DeviceIdentity,
        data_dir: impl AsRef<Path>,
        storage_key: StorageKey,
    ) -> Result<Self, OpenError> {
        let mut engine = Self::new_genesis(identity);
        engine.attach_storage(data_dir.as_ref(), storage_key)?;
        Ok(engine)
    }

    pub fn new_unpaired_with_storage(
        identity: DeviceIdentity,
        data_dir: impl AsRef<Path>,
        storage_key: StorageKey,
    ) -> Result<Self, OpenError> {
        let mut engine = Self::new_unpaired(identity);
        engine.attach_storage(data_dir.as_ref(), storage_key)?;
        Ok(engine)
    }

    /// Resumes a persisted device. A wrong `storage_key` fails with
    /// `OpenError::Storage` rather than returning bad data.
    pub fn open(
        identity: DeviceIdentity,
        data_dir: impl AsRef<Path>,
        storage_key: StorageKey,
    ) -> Result<Self, OpenError> {
        let data_dir = data_dir.as_ref();

        let item_store = ItemOpStore::open(data_dir.join("items.sqlite3"), storage_key)?;
        let mut items = ItemLog::new();
        // Retimes first, so no version wins on its own time before them.
        let (retimes, ops): (Vec<_>, Vec<_>) = item_store
            .all_ops()?
            .into_iter()
            .partition(|op| matches!(op, ItemOp::Retime { .. }));
        for op in retimes.into_iter().chain(ops) {
            items.apply(op);
        }
        let mut search = SearchIndex::new();
        search.rebuild(
            items
                .active_items()
                .map(|item| (item, item.group_id.and_then(|group| items.group_name(&group)))),
        );

        let membership_store = MembershipOpStore::open(data_dir.join("membership.sqlite3"))?;
        let mut membership = MembershipSet::new();
        for op in membership_store.all_ops()? {
            // Each was accepted once, some inside a rotation.
            if let Err(e) = membership.apply_vouched(&op) {
                log::warn!("failed to replay membership op: {e}");
            }
        }
        // Older stores may lack this device's own join.
        let _ = membership.apply(&self_signed_join(&identity));

        let epoch_store = EpochStore::open(data_dir.join("epoch.sqlite3"), storage_key)?;
        let epoch = epoch_store.load()?.map(|(epoch, secret)| EpochState { epoch, secret });
        let previous_epoch = epoch_store
            .load_previous()?
            .map(|(epoch, secret)| EpochState { epoch, secret });

        let transports_store = TransportsStore::open(data_dir.join("transports.sqlite3"))?;
        let transports = transports_store.all()?.into_iter().collect();

        let blob_store = BlobStore::open(data_dir.join("blobs"))?;
        let clock = HlcClock::new(&identity.device_id());

        Ok(Self {
            identity,
            membership,
            epoch,
            previous_epoch,
            transports,
            items,
            search,
            clock,
            heard_from: HashSet::new(),
            remote_changes: Vec::new(),
            membership_changes: Vec::new(),
            rotations: Vec::new(),
            transports_changes: Vec::new(),
            blob_requests: Vec::new(),
            reconcile_inbox: Vec::new(),
            retimes: Vec::new(),
            unstored_versions: Vec::new(),
            item_store: Some(item_store),
            blob_store: Some(blob_store),
            membership_store: Some(membership_store),
            epoch_store: Some(epoch_store),
            transports_store: Some(transports_store),
        })
    }

    /// Every item mutation goes through here. The index is refreshed from the
    /// log, not from `op`, so an op that loses the LWW merge changes nothing.
    fn apply_item_op(&mut self, op: &ItemOp) {
        if let stash_crdt::items::Applied::Reconsider(item_id) = self.items.apply(op.clone()) {
            self.items.reconsider(&item_id, self.stored_versions(&item_id));
        }
        match op {
            ItemOp::Add(StashItem { item_id, .. })
            | ItemOp::Remove { item_id, .. }
            | ItemOp::Retime { item_id, .. } => self.reindex(item_id),
            // Every member matches the group's name in search.
            ItemOp::NameGroup { group_id, .. } => {
                let members: Vec<ItemId> = self
                    .items
                    .active_items()
                    .filter(|item| item.group_id == Some(*group_id))
                    .map(|item| item.item_id)
                    .collect();
                for item_id in &members {
                    self.reindex(item_id);
                }
            }
        }
        self.persist(op);
    }

    fn reindex(&mut self, item_id: &ItemId) {
        match self.items.get(item_id) {
            Some(item) => {
                let group_name = item.group_id.and_then(|group| self.items.group_name(&group));
                self.search.upsert(item, group_name);
            }
            None => self.search.remove(item_id),
        }
    }

    /// Every version of `item_id` this device got, including the ones that
    /// lost: from the item store, or kept in memory without one.
    fn stored_versions(&self, item_id: &ItemId) -> Vec<StashItem> {
        let Some(store) = &self.item_store else {
            return self
                .unstored_versions
                .iter()
                .filter(|item| item.item_id == *item_id)
                .cloned()
                .collect();
        };
        match store.all_ops() {
            Ok(ops) => ops
                .into_iter()
                .filter_map(|op| match op {
                    ItemOp::Add(item) if item.item_id == *item_id => Some(item),
                    _ => None,
                })
                .collect(),
            Err(e) => {
                log::error!("failed to read item versions: {e}");
                Vec::new()
            }
        }
    }

    fn persist(&mut self, op: &ItemOp) {
        let Some(store) = &self.item_store else {
            if let ItemOp::Add(item) = op {
                self.unstored_versions.push(item.clone());
            }
            return;
        };
        // Best-effort: in-memory state is already correct.
        if let Err(e) = store.append(op) {
            log::error!("failed to persist item op: {e}");
        }
    }

    fn persist_membership_op(&self, op: &MembershipOp) {
        let Some(store) = &self.membership_store else {
            return;
        };
        if let Err(e) = store.append(op) {
            log::error!("failed to persist membership op: {e}");
        }
    }

    /// Moves to `state`, keeping the epoch it replaces as the previous one.
    fn set_epoch(&mut self, state: EpochState) {
        if let Some(replaced) = self.epoch.take().filter(|e| e.epoch != state.epoch) {
            self.previous_epoch = Some(replaced);
        }
        self.epoch = Some(state);
        let Some(store) = &self.epoch_store else {
            return;
        };
        let current = self.epoch.as_ref().map(|e| store.save(e.epoch, &e.secret));
        let previous = self
            .previous_epoch
            .as_ref()
            .map(|e| store.save_previous(e.epoch, &e.secret));
        for result in [current, previous].into_iter().flatten() {
            if let Err(e) = result {
                log::error!("failed to persist epoch state: {e}");
            }
        }
    }

    pub fn device_id(&self) -> DeviceId {
        self.identity.device_id()
    }

    pub fn public_identity(&self) -> DevicePublicIdentity {
        DevicePublicIdentity {
            device_id: self.identity.device_id(),
            ed25519_public: self.identity.ed25519_public_bytes(),
            x25519_public: self.identity.x25519_public_bytes(),
        }
    }

    pub fn own_join_op(&self) -> MembershipOp {
        self_signed_join(&self.identity)
    }

    /// The epoch before the current one, if this device rotated or caught up.
    pub fn previous_epoch(&self) -> Option<&EpochState> {
        self.previous_epoch.as_ref()
    }

    pub fn current_epoch(&self) -> Option<&EpochState> {
        self.epoch.as_ref()
    }

    // --- Pairing ------------------------------------------------------------

    /// What this device shows to join, with a new secret each time. The
    /// caller keeps the secret for as long as it accepts answers to it.
    pub fn pair_request(&self, now_ms: u64) -> PairRequest {
        PairRequest {
            join: self.own_join_op(),
            secret: stash_crypto::random_secret(),
            created_at: now_ms,
        }
    }

    /// Existing device's half. The join still has to be broadcast to the
    /// rest of the group through normal sync.
    pub fn accept_pair_request(&mut self, request: &MembershipOp) -> Result<PairResponse, EngineError> {
        self.apply_membership_op(request)?;
        let epoch = self.epoch.as_ref().ok_or(EngineError::NoEpoch)?;
        Ok(crdt_accept_pair_request(
            &self.identity,
            epoch,
            &self.membership,
            request,
        )?)
    }

    /// Encrypts `plaintext` for `recipient` alone, e.g. the relay settings for
    /// a device joining nearby.
    pub fn seal_for_device(
        &self,
        recipient: &DevicePublicIdentity,
        plaintext: &[u8],
    ) -> Result<SealedBytes, EngineError> {
        let (nonce, ciphertext) = self
            .identity
            .wrap_bytes(&recipient.x25519_public, plaintext)
            .map_err(PairingError::Crypto)?;
        Ok(SealedBytes { nonce, ciphertext })
    }

    /// Opens what `sender` sealed with `seal_for_device`. Success also shows
    /// it came from `sender`.
    pub fn open_from_device(
        &self,
        sender: &DevicePublicIdentity,
        sealed: &SealedBytes,
    ) -> Result<Vec<u8>, EngineError> {
        Ok(self
            .identity
            .unwrap_bytes(&sender.x25519_public, &sealed.nonce, &sealed.ciphertext)
            .map_err(PairingError::Crypto)?)
    }

    /// The key that MACs LAN acks between this device and `member`, see
    /// `direct::serve` and `direct::deliver`; `acking` on the receiver's side.
    /// `None` if it isn't a member.
    pub fn direct_ack_key(&self, member: &DeviceId, acking: bool) -> Option<[u8; 32]> {
        let member = self.membership.get(member)?;
        Some(self.identity.direct_ack_key(&member.x25519_public, acking))
    }

    /// An active member's signing key, to check what it signs.
    pub fn member_key(&self, device_id: &DeviceId) -> Option<[u8; 32]> {
        self.membership.get(device_id).map(|d| d.ed25519_public)
    }

    /// Whether `apply_pair_response` would accept `response`, without applying it.
    pub fn check_pair_response(&self, response: &PairResponse) -> Result<(), EngineError> {
        crdt_apply_pair_response(&self.identity, response)?;
        Ok(())
    }

    /// New device's half: adopts the responder's members and its epoch.
    pub fn apply_pair_response(&mut self, response: &PairResponse) -> Result<(), EngineError> {
        let (sender_join, epoch_state) = crdt_apply_pair_response(&self.identity, response)?;
        self.apply_membership_op(&sender_join)?;
        for op in &response.members {
            // Includes our own join. One bad op shouldn't cost the others.
            if let Err(e) = self.apply_membership_op(op) {
                log::warn!("skipped a membership op from the pair response: {e}");
            }
        }
        self.set_epoch(epoch_state);
        Ok(())
    }

    // --- Membership -----------------------------------------------------

    /// An op this device already has changes nothing and isn't stored again.
    pub fn apply_membership_op(&mut self, op: &MembershipOp) -> Result<(), RotationError> {
        self.apply_membership(op, false)
    }

    /// `vouched` is for a leave inside an active member's rotation, see
    /// `MembershipSet::apply_vouched`.
    fn apply_membership(&mut self, op: &MembershipOp, vouched: bool) -> Result<(), RotationError> {
        let known = match op {
            MembershipOp::Join { device, .. } => self.is_active_member(&device.device_id),
            // Its remover may have been removed since, which would fail the check.
            MembershipOp::Leave { device_id, .. } if self.membership.is_removed(device_id) => return Ok(()),
            MembershipOp::Leave { .. } => false,
        };
        if vouched {
            self.membership.apply_vouched(op)?;
        } else {
            self.membership.apply(op)?;
        }
        if !known {
            self.persist_membership_op(op);
        }
        Ok(())
    }

    /// Applies an op from another device and records what it changed.
    /// Returns whether it made an active member leave.
    fn apply_remote_membership(&mut self, op: &MembershipOp, vouched: bool) -> Result<bool, RotationError> {
        let device_id = match op {
            MembershipOp::Join { device, .. } => device.device_id,
            MembershipOp::Leave { device_id, .. } => *device_id,
        };
        // Replayed by a catch-up, say. The removal stands.
        if matches!(op, MembershipOp::Join { .. }) && self.membership.is_removed(&device_id) {
            return Ok(false);
        }
        // Ops arrive more than once, so only a change in standing counts.
        let was_active = self.is_active_member(&device_id);
        self.apply_membership(op, vouched)?;
        match (was_active, self.is_active_member(&device_id)) {
            (false, true) => {
                self.membership_changes.push(MembershipChange::Joined(device_id));
                Ok(false)
            }
            (true, false) => {
                // This device's own removal shows as `is_removed`.
                if device_id != self.device_id() {
                    self.membership_changes.push(MembershipChange::Left(device_id));
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Every op that built this device's view of the group, in an order that
    /// applies, to catch up a member that may have missed some.
    pub fn membership_history(&self) -> Vec<MembershipOp> {
        self.membership.history()
    }

    /// Since process start. Used to notice a freshly paired device announcing itself.
    pub fn heard_from(&self, device_id: &DeviceId) -> bool {
        self.heard_from.contains(device_id)
    }

    pub fn is_active_member(&self, device_id: &DeviceId) -> bool {
        self.membership.is_active(device_id)
    }

    pub fn active_members(&self) -> impl Iterator<Item = &DevicePublicIdentity> {
        self.membership.active_members()
    }

    /// Another member removed this device. It can't rejoin with this identity.
    pub fn is_removed(&self) -> bool {
        self.membership.is_removed(&self.identity.device_id())
    }

    /// Returns the `Leave` and `EpochRotate` to broadcast (technical.md §9.2).
    pub fn remove_device(&mut self, target: DeviceId) -> Result<(MembershipOp, EpochRotate), RotationError> {
        let next_epoch = self.epoch.as_ref().map_or(1, |e| e.epoch + 1);
        let leave = signed_leave(&self.identity, target);
        self.membership.apply(&leave)?;
        self.persist_membership_op(&leave);
        let (rotate, new_epoch) = initiate_rotation(&self.identity, &self.membership, next_epoch)?;
        self.set_epoch(new_epoch);
        Ok((leave, rotate))
    }

    /// This device's own `Leave`, to send before wiping. Not applied here:
    /// the device is about to be reset, and a leave that couldn't be sent
    /// must leave it a member.
    pub fn leave_op(&self) -> MembershipOp {
        signed_leave(&self.identity, self.identity.device_id())
    }

    /// Moves the group to a fresh epoch when the current one can't stay:
    /// - A device left on its own. It can't rotate the epoch it leaves, since
    ///   the others would drop the rotation along with its sender.
    /// - Two members rotated at once, so the group is on two secrets, or on
    ///   one that was wrapped for a device the other rotation removed.
    ///
    /// The remaining member with the lowest id does it, so only one rotates.
    /// Members that disagree on who that is for a moment rotate at once, and
    /// that is settled the same way.
    fn rotate_if_lowest(&mut self) -> Result<(), RotationError> {
        let me = self.identity.device_id();
        let lowest = self.membership.active_members().map(|d| d.device_id).min();
        let Some(current) = self.epoch.as_ref().map(|e| e.epoch) else {
            return Ok(());
        };
        if lowest != Some(me) {
            return Ok(());
        }
        let (rotate, new_epoch) = initiate_rotation(&self.identity, &self.membership, current + 1)?;
        self.membership_changes.push(MembershipChange::Epoch(new_epoch.epoch));
        self.set_epoch(new_epoch);
        self.rotations.push(rotate);
        Ok(())
    }

    /// Rotations from `rotate_if_lowest` since the last call. Broadcast
    /// them like `remove_device`'s.
    pub fn take_rotations(&mut self) -> Vec<EpochRotate> {
        std::mem::take(&mut self.rotations)
    }

    /// Rotations arrive twice (mailbox and control channel) and in any order
    /// (technical.md §9.3). The removals a rotation carries are applied
    /// first, whatever becomes of the rotation itself.
    ///
    /// - Newer than the current epoch: this device moves to it.
    /// - Older: ignored.
    /// - The same epoch with the same secret: the second copy, ignored.
    /// - The same epoch with another secret: two members rotated at once. The
    ///   lower secret wins, so everyone in both lands on the same one.
    ///
    /// Afterwards the lowest member rotates again if the epoch this device
    /// ends up on can't stay, see `rotate_if_lowest`.
    pub fn apply_epoch_rotation(&mut self, rotate: &EpochRotate) -> Result<RotationOutcome, RotationError> {
        let current = self.epoch.as_ref().map(|e| e.epoch);
        let older = current.is_some_and(|current| rotate.epoch < current);
        match verify_rotation(&self.membership, rotate) {
            Ok(()) => {}
            // Say from a device removed since.
            Err(_) if older => return Ok(RotationOutcome::Stale),
            Err(e) => return Err(e),
        }
        let mut someone_left = false;
        for leave in rotate
            .leaves
            .iter()
            .filter(|op| matches!(op, MembershipOp::Leave { .. }))
        {
            match self.apply_remote_membership(leave, true) {
                Ok(left) => someone_left |= left,
                Err(_) if older => {}
                Err(e) => return Err(e),
            }
        }
        if self.is_removed() {
            return Ok(RotationOutcome::Excluded);
        }

        let outcome = if older {
            RotationOutcome::Stale
        } else {
            apply_rotation(&self.identity, &self.membership, rotate)?
        };
        let same_epoch = current == Some(rotate.epoch);
        let (outcome, split) = match outcome {
            RotationOutcome::Included(state) if same_epoch => {
                let held = self.epoch.as_ref().map(|e| e.secret);
                if held == Some(state.secret) {
                    (RotationOutcome::Stale, false)
                } else if held.is_some_and(|held| state.secret < held) {
                    self.set_epoch(state.clone());
                    (RotationOutcome::Included(state), true)
                } else {
                    (RotationOutcome::Stale, true)
                }
            }
            RotationOutcome::Included(state) => {
                self.set_epoch(state.clone());
                (RotationOutcome::Included(state), false)
            }
            // No wrap at the epoch this device is on: it joined after, and
            // has that epoch from whoever invited it.
            RotationOutcome::Excluded if same_epoch => (RotationOutcome::Stale, false),
            other => (other, false),
        };

        let adopted = matches!(outcome, RotationOutcome::Included(_));
        // The epoch this device is on was wrapped for a removed device: by
        // this rotation if it moved to it, by an earlier one if it didn't.
        let leaked = if adopted {
            rotate
                .wraps
                .iter()
                .any(|wrap| self.membership.is_removed(&wrap.recipient))
        } else {
            someone_left
        };
        if split || leaked {
            self.rotate_if_lowest()?;
        }
        Ok(outcome)
    }

    fn is_newer_epoch(&self, epoch: u64) -> bool {
        self.epoch.as_ref().is_none_or(|current| epoch > current.epoch)
    }

    /// The current epoch wrapped for `device_id`, unasked, for a member that
    /// may have missed a rotation (technical.md §9.4). It ignores one that
    /// isn't newer. Errors for a device that isn't an active member.
    pub fn catchup_response_for(&self, device_id: DeviceId) -> Result<EpochCatchupResponse, RotationError> {
        let current = self.epoch.as_ref().ok_or(RotationError::NotActiveMember)?;
        wrap_current_epoch(&self.identity, &self.membership, current, device_id)
    }

    // --- Reconciliation ---------------------------------------------------

    /// What this device holds, as hashes, to send every member now and then.
    pub fn digest(&self, now_ms: u64) -> Digest {
        Digest {
            epoch: self.epoch.as_ref().map_or(0, |e| e.epoch),
            membership: reconcile::membership_hash(&self.membership.history()),
            group_names: self.items.group_names_hash(),
            buckets: self.items.bucket_hashes(now_ms),
        }
    }

    /// The buckets where `theirs` holds exactly what this device does, so
    /// every item in them has reached its sender. None across epochs.
    pub fn matching_buckets(&self, now_ms: u64, theirs: &Digest) -> HashSet<u32> {
        let ours = self.digest(now_ms);
        if theirs.epoch != ours.epoch {
            return HashSet::new();
        }
        let ours: HashMap<u32, [u8; 32]> = ours.buckets.into_iter().collect();
        theirs
            .buckets
            .iter()
            .filter(|(bucket, hash)| ours.get(bucket) == Some(hash))
            .map(|(bucket, _)| *bucket)
            .collect()
    }

    /// Reconciliation messages from active members since the last call, in order.
    pub fn take_reconcile(&mut self) -> Vec<(DeviceId, Reconcile)> {
        std::mem::take(&mut self.reconcile_inbox)
    }

    /// What `sender` needs, going by its digest. A member behind on the
    /// epoch or the membership gets those, over the control channel. Items
    /// are only compared on the same epoch: it couldn't open them otherwise.
    /// At most `max_lists` buckets are listed, newest first, in lists of
    /// `max_entries`. The rest follow its next digest.
    pub fn answer_digest(
        &self,
        now_ms: u64,
        sender: DeviceId,
        theirs: &Digest,
        max_lists: usize,
        max_entries: usize,
    ) -> DigestAnswer {
        let mut answer = DigestAnswer::default();
        if !self.is_active_member(&sender) || self.is_removed() {
            return answer;
        }
        let ours = self.digest(now_ms);
        let behind = theirs.epoch < ours.epoch;
        if behind || theirs.membership != ours.membership {
            answer
                .control
                .extend(self.membership_history().into_iter().map(LogEntry::Membership));
        }
        if behind && let Ok(response) = self.catchup_response_for(sender) {
            answer.control.push(LogEntry::EpochCatchupResponse(response));
        }
        if theirs.epoch != ours.epoch {
            return answer;
        }
        let ours_by_bucket: HashMap<u32, [u8; 32]> = ours.buckets.iter().copied().collect();
        let theirs_by_bucket: HashMap<u32, [u8; 32]> = theirs.buckets.iter().copied().collect();
        let mut differing: Vec<u32> = ours_by_bucket
            .keys()
            .chain(theirs_by_bucket.keys())
            .filter(|bucket| ours_by_bucket.get(bucket) != theirs_by_bucket.get(bucket))
            .copied()
            .collect();
        differing.sort_unstable_by(|a, b| b.cmp(a));
        differing.dedup();
        for bucket in differing.into_iter().take(max_lists) {
            answer.control.extend(
                self.items
                    .id_lists(now_ms, bucket, None, None, true, max_entries)
                    .into_iter()
                    .map(LogEntry::IdList),
            );
        }
        if theirs.group_names != ours.group_names {
            answer.names = self.group_name_ops().collect();
        }
        answer
    }

    /// What a member's id list has that this device lacks, and whether this
    /// device holds more in the list's range.
    pub fn compare_id_list(&self, now_ms: u64, list: &IdList) -> reconcile::Comparison {
        self.items.compare(now_ms, list)
    }

    /// This device's own lists over the range of `list`, to send back.
    pub fn id_lists_over(&self, now_ms: u64, list: &IdList, max_entries: usize) -> Vec<IdList> {
        self.items
            .id_lists(now_ms, list.bucket, list.after, list.to, false, max_entries)
    }

    /// Whether this device still lacks what `entry` names.
    pub fn lacks(&self, entry: &IdEntry) -> bool {
        self.items.lacks(entry)
    }

    /// The op that brings a member up to date on each id it asked for.
    pub fn ops_for_items(&self, now_ms: u64, item_ids: &[ItemId]) -> Vec<ItemOp> {
        self.items.ops_for(now_ms, item_ids)
    }

    fn receive_reconcile(&mut self, sender_id: DeviceId, message: Reconcile) -> InboundEvent {
        // Nothing to work out with a device removed since.
        if self.is_active_member(&sender_id) && sender_id != self.device_id() {
            self.reconcile_inbox.push((sender_id, message));
        }
        InboundEvent::Reconcile
    }

    pub fn apply_catchup_response(
        &mut self,
        responder_x25519_public: &[u8; 32],
        response: &EpochCatchupResponse,
    ) -> Result<(), RotationError> {
        // Several peers may answer, and a late answer can trail a rotation.
        if !self.is_newer_epoch(response.epoch) {
            return Ok(());
        }
        let state = crdt_apply_catchup_response(&self.identity, responder_x25519_public, response)?;
        self.set_epoch(state);
        Ok(())
    }

    // --- Item log ---------------------------------------------------------

    /// Applies and returns the op, to broadcast. `attachments` come from
    /// `store_attachment`. Text over `MAX_INLINE_TEXT` becomes an attachment
    /// itself, which needs a blob store.
    pub fn add_item(
        &mut self,
        now_ms: u64,
        text: impl Into<String>,
        attachments: Vec<Attachment>,
        group_id: Option<GroupId>,
    ) -> Result<ItemOp, AttachmentError> {
        self.add_item_expiring(now_ms, text, attachments, group_id, None)
    }

    /// Like `add_item`. With `expires_at`, every device drops the item once
    /// that wall-clock time has passed, see `purge_expired`.
    pub fn add_item_expiring(
        &mut self,
        now_ms: u64,
        text: impl Into<String>,
        mut attachments: Vec<Attachment>,
        group_id: Option<GroupId>,
        expires_at: Option<u64>,
    ) -> Result<ItemOp, AttachmentError> {
        let mut text = text.into();
        if text.len() > MAX_INLINE_TEXT {
            let long_text = self.store_attachment(LONG_TEXT_NAME, "text/plain", text.as_bytes(), None)?;
            attachments.insert(0, long_text);
            text = String::new();
        }
        let ts = self.clock.next(now_ms);
        let op = ItemOp::Add(StashItem {
            item_id: new_item_id(),
            created_at: ts,
            modified_at: ts,
            text,
            attachments,
            group_id,
            expires_at,
        });
        self.apply_item_op(&op);
        Ok(op)
    }

    /// Removes every item whose `expires_at` has passed, on this device only:
    /// each device does the same on its own, so nothing is broadcast. Besides
    /// the usual removal, their blobs and stored ops are deleted. Returns the
    /// removed items, so the caller can clear what it cached.
    pub fn purge_expired(&mut self, now_ms: u64) -> Vec<StashItem> {
        let expired: Vec<StashItem> = self
            .items
            .active_items()
            .filter(|item| item.is_expired(now_ms))
            .cloned()
            .collect();
        if expired.is_empty() {
            return expired;
        }
        for item in &expired {
            let tombstone_at = self.clock.next(now_ms);
            self.apply_item_op(&ItemOp::Remove {
                item_id: item.item_id,
                tombstone_at,
            });
        }
        if let Some(store) = &self.item_store {
            let ids: HashSet<ItemId> = expired.iter().map(|item| item.item_id).collect();
            if let Err(e) = store.forget_items(&ids) {
                log::warn!("failed to forget expired items: {e}");
            }
        }
        if let Some(blobs) = &self.blob_store {
            for attachment in expired.iter().flat_map(|item| &item.attachments) {
                if let Err(e) = blobs.delete(&attachment.blob_id) {
                    log::warn!("failed to delete expired blob: {e}");
                }
            }
        }
        expired
    }

    /// Replaces the text; attachments are fixed. An edit is a re-`Add` with a newer timestamp.
    pub fn edit_item(&mut self, now_ms: u64, item_id: ItemId, text: impl Into<String>) -> Result<ItemOp, EditError> {
        let text = text.into();
        if text.len() > MAX_INLINE_TEXT {
            return Err(EditError::TextTooLong);
        }
        let current = self.items.get(&item_id).ok_or(EditError::NotFound)?.clone();
        let ts = self.clock.next(now_ms);
        let op = ItemOp::Add(StashItem {
            modified_at: ts,
            text,
            ..current
        });
        self.apply_item_op(&op);
        Ok(op)
    }

    /// Moves an item into a group, or out of any with `None`. Like an edit, a re-`Add` with a newer timestamp.
    pub fn set_item_group(
        &mut self,
        now_ms: u64,
        item_id: ItemId,
        group_id: Option<GroupId>,
    ) -> Result<ItemOp, EditError> {
        let current = self.items.get(&item_id).ok_or(EditError::NotFound)?.clone();
        let ts = self.clock.next(now_ms);
        let op = ItemOp::Add(StashItem {
            modified_at: ts,
            group_id,
            ..current
        });
        self.apply_item_op(&op);
        Ok(op)
    }

    /// Moves items into a group, or out of theirs with `None`. Items already
    /// there and unknown items are skipped. A group this leaves with a single
    /// item dissolves, so that item is moved out too. Returns every op made.
    pub fn set_items_group(&mut self, now_ms: u64, item_ids: &[ItemId], group_id: Option<GroupId>) -> Vec<ItemOp> {
        let mut ops = Vec::new();
        let mut left = HashSet::new();
        for item_id in item_ids {
            let Some(old) = self.items.get(item_id).map(|item| item.group_id) else {
                continue;
            };
            if old == group_id {
                continue;
            }
            left.extend(old);
            ops.extend(self.set_item_group(now_ms, *item_id, group_id).ok());
        }
        for group in left {
            ops.extend(self.dissolve_if_lone(now_ms, group));
        }
        ops
    }

    /// Removes items, dissolving any group this leaves with a single item.
    /// Returns every op made.
    pub fn remove_items(&mut self, now_ms: u64, item_ids: &[ItemId]) -> Vec<ItemOp> {
        let left: HashSet<GroupId> = item_ids
            .iter()
            .filter_map(|id| self.items.get(id).and_then(|item| item.group_id))
            .collect();
        let mut ops: Vec<ItemOp> = item_ids.iter().map(|id| self.remove_item(now_ms, *id)).collect();
        for group in left {
            ops.extend(self.dissolve_if_lone(now_ms, group));
        }
        ops
    }

    /// A group of one is no group: moves its last item out.
    fn dissolve_if_lone(&mut self, now_ms: u64, group_id: GroupId) -> Option<ItemOp> {
        let members: Vec<ItemId> = self
            .items
            .active_items()
            .filter(|item| item.group_id == Some(group_id))
            .map(|item| item.item_id)
            .take(2)
            .collect();
        match members[..] {
            [last] => self.set_item_group(now_ms, last, None).ok(),
            _ => None,
        }
    }

    pub fn remove_item(&mut self, now_ms: u64, item_id: ItemId) -> ItemOp {
        let tombstone_at = self.clock.next(now_ms);
        let op = ItemOp::Remove { item_id, tombstone_at };
        self.apply_item_op(&op);
        op
    }

    /// Last write wins. An empty name clears it.
    pub fn name_group(&mut self, now_ms: u64, group_id: GroupId, name: impl Into<String>) -> ItemOp {
        let op = ItemOp::NameGroup {
            group_id,
            name: name.into(),
            named_at: self.clock.next(now_ms),
        };
        self.apply_item_op(&op);
        op
    }

    /// `None` if the group has no name.
    pub fn group_name(&self, group_id: &GroupId) -> Option<&str> {
        self.items.group_name(group_id)
    }

    /// Every group name as its op, for resending to other devices.
    pub fn group_name_ops(&self) -> impl Iterator<Item = ItemOp> + '_ {
        self.items.group_name_ops()
    }

    pub fn remove_ops(&self) -> impl Iterator<Item = ItemOp> + '_ {
        self.items.remove_ops()
    }

    pub fn retime_ops(&self) -> impl Iterator<Item = ItemOp> + '_ {
        self.items.retime_ops()
    }

    /// Retimes this device made of versions that arrived too far ahead of
    /// its clock, since the last call, to send to every member.
    pub fn take_retimes(&mut self) -> Vec<ItemOp> {
        std::mem::take(&mut self.retimes)
    }

    /// A handle to the blob store, to read or write a large blob without
    /// holding the engine. See `attachments`.
    pub fn blob_store(&self) -> Result<BlobStore, AttachmentError> {
        self.blob_store.clone().ok_or(AttachmentError::NoBlobStore)
    }

    /// Encrypts `plaintext` under a fresh key into the blob store, for
    /// `add_item`. For one in memory; `attachments::seal` streams.
    pub fn store_attachment(
        &self,
        name: impl Into<String>,
        mime_type: impl Into<String>,
        plaintext: &[u8],
        preview: Option<Vec<u8>>,
    ) -> Result<Attachment, AttachmentError> {
        attachments::seal(&self.blob_store()?, name, mime_type, plaintext, preview)
    }

    /// `None` if the item is gone or has no such attachment.
    pub fn attachment(&self, item_id: &ItemId, blob_id: &BlobId) -> Option<&Attachment> {
        self.items
            .get(item_id)?
            .attachments
            .iter()
            .find(|attachment| attachment.blob_id == *blob_id)
    }

    /// `BlobMissing` until the ciphertext is fetched. The whole plaintext in
    /// memory; `attachments::open` streams.
    pub fn attachment_plaintext(&self, attachment: &Attachment) -> Result<Vec<u8>, AttachmentError> {
        let mut plaintext = Vec::new();
        attachments::open(&self.blob_store()?, attachment, &mut plaintext)?;
        Ok(plaintext)
    }

    pub fn item(&self, item_id: &ItemId) -> Option<&StashItem> {
        self.items.get(item_id)
    }

    /// Whether this device has the attachment's ciphertext.
    pub fn has_blob(&self, blob_id: &BlobId) -> bool {
        self.blob_store.as_ref().is_some_and(|store| store.contains(blob_id))
    }

    /// Blobs this device has that members asked for since the last call,
    /// each once. Callers upload them to the relay.
    pub fn take_blob_requests(&mut self) -> Vec<BlobId> {
        let mut seen = HashSet::new();
        let mut requests = std::mem::take(&mut self.blob_requests);
        requests.retain(|id| seen.insert(*id));
        requests
    }

    /// Observes the op's timestamp first so later local events sort after it.
    /// An `Add` that has already expired is dropped, so a stale peer can't bring it back.
    pub fn apply_remote_item_op(&mut self, now_ms: u64, op: ItemOp) {
        let remote_ts = match &op {
            ItemOp::Add(item) => item.modified_at,
            ItemOp::Remove { tombstone_at, .. } => *tombstone_at,
            ItemOp::NameGroup { named_at, .. } => *named_at,
            ItemOp::Retime { at, .. } => *at,
        };
        // Taken before `observe`, which moves the clock up to the drift bound.
        let retime = match &op {
            ItemOp::Add(item) => self.retime_if_ahead(now_ms, item),
            _ => None,
        };
        self.clock.observe(now_ms, remote_ts);
        if let Some(retime) = retime {
            self.apply_item_op(&retime);
            self.retimes.push(retime);
        }
        if matches!(&op, ItemOp::Add(item) if item.is_expired(now_ms)) {
            return;
        }
        match &op {
            ItemOp::Add(StashItem { item_id, .. })
            | ItemOp::Remove { item_id, .. }
            | ItemOp::Retime { item_id, .. } => self.remote_changes.push(*item_id),
            // Every member shows the group's name.
            ItemOp::NameGroup { group_id, .. } => self.remote_changes.extend(
                self.items
                    .active_items()
                    .filter(|item| item.group_id == Some(*group_id))
                    .map(|item| item.item_id),
            ),
        }
        self.apply_item_op(&op);
    }

    /// A retime of `item` to now, if it's further ahead of `now_ms` than
    /// `MAX_DRIFT_MS` and no member retimed it that far already.
    fn retime_if_ahead(&self, now_ms: u64, item: &StashItem) -> Option<ItemOp> {
        use stash_crdt::hlc;
        let (physical_ms, _, _) = hlc::unpack(item.modified_at);
        if physical_ms <= now_ms.saturating_add(hlc::MAX_DRIFT_MS) {
            return None;
        }
        // The wall clock, not `self.clock`: an earlier edit from ahead may
        // have moved that up to the drift bound, past edits made after this.
        let at = hlc::pack(now_ms, 0, hlc::device_tiebreak(&self.identity.device_id()));
        if self.items.effective_time(&item.item_id, item.modified_at) <= at {
            return None;
        }
        Some(ItemOp::Retime {
            item_id: item.item_id,
            of: item.modified_at,
            at,
        })
    }

    /// Whether `take_remote_changes` has anything.
    pub fn has_remote_changes(&self) -> bool {
        !self.remote_changes.is_empty()
    }

    /// Items that remote ops added, changed or removed since the last call,
    /// each once. Callers tell the UI about them.
    pub fn take_remote_changes(&mut self) -> Vec<ItemId> {
        let mut seen = HashSet::new();
        let mut changes = std::mem::take(&mut self.remote_changes);
        changes.retain(|id| seen.insert(*id));
        changes
    }

    /// What `device_id` last announced. `None` if it never did, say on an older version.
    pub fn member_transports(&self, device_id: &DeviceId) -> Option<Transports> {
        self.transports.get(device_id).copied()
    }

    pub fn take_transports_changes(&mut self) -> Vec<DeviceId> {
        std::mem::take(&mut self.transports_changes)
    }

    /// This device's transports to announce. A change is stamped after any
    /// announced before, even if the clock went back since: members keep the
    /// newest. Unchanged, it keeps its stamp.
    pub fn stamp_own_transports(&mut self, lan: bool, relay: RelayUse, now_ms: u64) -> Transports {
        let own = self.device_id();
        let last = self.transports.get(&own).copied();
        if let Some(last) = last.filter(|last| (last.lan, last.relay) == (lan, relay)) {
            return last;
        }
        let last = last.map_or(0, |t| t.updated_ms);
        let transports = Transports {
            lan,
            relay,
            updated_ms: now_ms.max(last + 1),
        };
        self.transports.insert(own, transports);
        if let Some(store) = &self.transports_store
            && let Err(e) = store.save(&own, &transports)
        {
            log::error!("failed to persist this device's transports: {e}");
        }
        transports
    }

    fn apply_transports(&mut self, sender_id: DeviceId, transports: Transports) {
        // Late, from a device removed since: nothing to answer or hold for it.
        if !self.is_active_member(&sender_id) {
            return;
        }
        let newer = self
            .transports
            .get(&sender_id)
            .is_none_or(|known| transports.updated_ms > known.updated_ms);
        if !newer {
            return;
        }
        let changed = self
            .transports
            .insert(sender_id, transports)
            .is_none_or(|known| (known.lan, known.relay) != (transports.lan, transports.relay));
        if changed {
            self.transports_changes.push(sender_id);
        }
        if let Some(store) = &self.transports_store
            && let Err(e) = store.save(&sender_id, &transports)
        {
            log::error!("failed to persist a member's transports: {e}");
        }
    }

    /// Members that remote ops added or removed, and epochs they moved to,
    /// since the last call, in order. Callers tell the UI about them.
    pub fn take_membership_changes(&mut self) -> Vec<MembershipChange> {
        std::mem::take(&mut self.membership_changes)
    }

    pub fn active_items(&self) -> impl Iterator<Item = &StashItem> {
        self.items.active_items()
    }

    pub fn get_item(&self, item_id: &ItemId) -> Option<&StashItem> {
        self.items.get(item_id)
    }

    /// Groups come back in display order.
    pub fn query_items(&self, query: &Query) -> Vec<(GroupKey, Vec<&StashItem>)> {
        self.search
            .query(query)
            .into_iter()
            .map(|group| {
                (
                    group.key,
                    group.items.iter().filter_map(|id| self.items.get(id)).collect(),
                )
            })
            .collect()
    }

    pub fn compact_tombstones(&mut self, now_ms: u64, window_ms: u64) {
        self.items.compact_tombstones(now_ms, window_ms);
    }

    // --- Wire (seal/open) --------------------------------------------------

    /// Changes with every epoch (technical.md §9.2).
    pub fn own_mailbox_token(&self) -> Result<MailboxToken, EngineError> {
        let epoch = self.epoch.as_ref().ok_or(EngineError::NoEpoch)?;
        Ok(epoch.mailbox_token(&self.identity.device_id()))
    }

    pub fn seal_for(&self, recipient: DeviceId, entry: &LogEntry) -> Result<(MailboxToken, WireEnvelope), EngineError> {
        let epoch = self.epoch.as_ref().ok_or(EngineError::NoEpoch)?;
        let token = epoch.mailbox_token(&recipient);
        let envelope = seal_log_entry(&self.identity, epoch, token, entry)?;
        Ok((token, envelope))
    }

    /// Mailboxes are per-device, so a broadcast is one envelope per member.
    /// Each comes with its recipient, so it can go over the LAN instead.
    pub fn seal_for_all_members(&self, entry: &LogEntry) -> Result<Vec<SealedFor>, EngineError> {
        let me = self.identity.device_id();
        self.membership
            .active_members()
            .filter(|member| member.device_id != me)
            .map(|member| {
                let (token, envelope) = self.seal_for(member.device_id, entry)?;
                Ok((member.device_id, token, envelope))
            })
            .collect()
    }

    /// Returns the sender too. Requires a current epoch. Stale devices recover
    /// via `open_from_control`.
    pub fn open_from_mailbox(
        &mut self,
        now_ms: u64,
        envelope: &WireEnvelope,
    ) -> Result<(DeviceId, InboundEvent), EngineError> {
        let epoch = self.epoch.clone().ok_or(EngineError::NoEpoch)?;
        let (sender_id, entry) = open_log_entry(&epoch, &self.membership, envelope)?;
        self.heard_from.insert(sender_id);
        Ok((sender_id, self.dispatch_log_entry(now_ms, sender_id, entry)?))
    }

    /// Two per other member, this period's and the last, see
    /// `stash_crdt::control`. Independent of epochs; works without one.
    pub fn own_control_tokens(&self, now_ms: u64) -> Vec<stash_schema::ControlToken> {
        stash_crdt::control_tokens_to_pull(&self.identity, &self.membership, now_ms)
    }

    /// Doesn't depend on any epoch secret, so works when ours is missing or stale.
    pub fn seal_for_control(
        &self,
        now_ms: u64,
        recipient: DeviceId,
        entry: &LogEntry,
    ) -> Result<stash_schema::ControlEnvelope, EngineError> {
        Ok(stash_crdt::seal_control_entry(
            &self.identity,
            &self.membership,
            recipient,
            entry,
            now_ms,
        )?)
    }

    /// Used to double-deliver `EpochRotate` as a durable breadcrumb.
    pub fn seal_for_control_all_members(&self, now_ms: u64, entry: &LogEntry) -> Result<Vec<ControlFor>, EngineError> {
        let me = self.identity.device_id();
        self.membership
            .active_members()
            .filter(|member| member.device_id != me)
            .map(|member| {
                Ok((
                    member.device_id,
                    self.seal_for_control(now_ms, member.device_id, entry)?,
                ))
            })
            .collect()
    }

    /// Works with no current epoch; this is how a stale device recovers one.
    pub fn open_from_control(
        &mut self,
        now_ms: u64,
        envelope: &stash_schema::ControlEnvelope,
    ) -> Result<(DeviceId, InboundEvent), EngineError> {
        let (sender_id, entry) = stash_crdt::open_control_entry(&self.identity, &self.membership, envelope, now_ms)?;
        self.heard_from.insert(sender_id);
        Ok((sender_id, self.dispatch_log_entry(now_ms, sender_id, entry)?))
    }

    fn dispatch_log_entry(
        &mut self,
        now_ms: u64,
        sender_id: DeviceId,
        entry: LogEntry,
    ) -> Result<InboundEvent, EngineError> {
        match entry {
            LogEntry::Item(op) => {
                self.apply_remote_item_op(now_ms, op);
                Ok(InboundEvent::ItemApplied)
            }
            LogEntry::Membership(op) => {
                let left_on_its_own = matches!(
                    &op,
                    MembershipOp::Leave { device_id, removed_by, .. } if device_id == removed_by
                );
                // A member that removes another rotates itself.
                if self.apply_remote_membership(&op, false)? && left_on_its_own && !self.is_removed() {
                    self.rotate_if_lowest()?;
                }
                Ok(InboundEvent::MembershipApplied)
            }
            LogEntry::EpochRotate(rotate) => {
                let outcome = self.apply_epoch_rotation(&rotate)?;
                if let RotationOutcome::Included(state) = &outcome {
                    self.membership_changes.push(MembershipChange::Epoch(state.epoch));
                }
                Ok(InboundEvent::EpochRotationApplied(outcome))
            }
            LogEntry::EpochCatchupResponse(response) => {
                let sender_x25519 = self
                    .membership
                    .get(&sender_id)
                    .map(|d| d.x25519_public)
                    .ok_or(RotationError::NotActiveMember)?;
                let before = self.current_epoch().map(|e| e.epoch);
                self.apply_catchup_response(&sender_x25519, &response)?;
                let after = self.current_epoch().map(|e| e.epoch);
                if after != before
                    && let Some(epoch) = after
                {
                    self.membership_changes.push(MembershipChange::Epoch(epoch));
                }
                Ok(InboundEvent::CatchupResponseApplied)
            }
            LogEntry::Transports(transports) => {
                self.apply_transports(sender_id, transports);
                Ok(InboundEvent::TransportsApplied)
            }
            LogEntry::BlobWanted(blob_id) => {
                // Only for a blob of an item, so a member can't have this
                // device upload whatever it once staged.
                let attached = self
                    .items
                    .active_items()
                    .any(|item| item.attachments.iter().any(|a| a.blob_id == blob_id));
                if attached && self.has_blob(&blob_id) {
                    self.blob_requests.push(blob_id);
                }
                Ok(InboundEvent::BlobWanted)
            }
            LogEntry::Digest(digest) => Ok(self.receive_reconcile(sender_id, Reconcile::Digest(digest))),
            LogEntry::IdList(list) => Ok(self.receive_reconcile(sender_id, Reconcile::IdList(list))),
            LogEntry::ItemsWanted(item_ids) => Ok(self.receive_reconcile(sender_id, Reconcile::Wanted(item_ids))),
        }
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
