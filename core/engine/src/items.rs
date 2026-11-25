//! The item log: adding, editing, grouping and removing items, their
//! attachments, and applying other devices' item ops.

use std::collections::HashSet;

use stash_crdt::new_item_id;
use stash_schema::{Attachment, BlobId, GroupId, ItemId, ItemOp, MAX_INLINE_TEXT, StashItem};
use stash_search::{GroupKey, Query};
use stash_storage::BlobStore;

use crate::{AttachmentError, EditError, Engine, attachments};

/// Name of the attachment that holds text over `MAX_INLINE_TEXT`.
const LONG_TEXT_NAME: &str = "note.txt";

impl Engine {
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
}
