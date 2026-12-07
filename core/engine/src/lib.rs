//! The per-device state machine: identity, membership, current epoch, item
//! log and HLC clock, optionally persisted under a data directory.
//! The device's private keys are not persisted here; the caller reloads them.

use std::collections::{HashMap, HashSet};

use stash_crdt::{EpochState, HlcClock, ItemLog, MembershipSet, RotationOutcome, self_signed_join};
use stash_crypto::DeviceIdentity;
use stash_schema::{
    BlobId, DeviceId, DevicePublicIdentity, Digest, EpochRotate, IdList, ItemId, ItemOp, LogEntry, MailboxToken,
    MembershipOp, StashItem, Transports, WireEnvelope,
};
use stash_search::SearchIndex;
use stash_storage::{BlobStore, EpochStore, ItemOpStore, MembershipOpStore, TransportsStore};

pub mod attachments;
pub mod background;
pub mod direct;
pub mod sync;

mod error;
mod items;
mod membership;
mod open;
mod pairing;
mod reconciliation;
mod transports;
mod wire;

pub use error::{AttachmentError, EditError, EngineError, OpenError};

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
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
