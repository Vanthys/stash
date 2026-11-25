//! Creating an engine, in memory or over a data directory, and resuming one.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use stash_crdt::{EpochState, HlcClock, ItemLog, MembershipSet, self_signed_join};
use stash_crypto::DeviceIdentity;
use stash_schema::ItemOp;
use stash_search::SearchIndex;
use stash_storage::{BlobStore, EpochStore, ItemOpStore, MembershipOpStore, StorageKey, TransportsStore};

use crate::{Engine, OpenError};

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
}
