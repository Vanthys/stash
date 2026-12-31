use stash_crypto::chunked;
use stash_schema::{Attachment, BlobId, GroupId, HlcTimestamp, ItemId, ItemOp, LogEntry};
use stash_search::{GroupBy, GroupKey, Query, SortOrder};
use tokio::sync::MutexGuard;

use super::{ItemSnapshot, Outbound, Session, SessionError, SessionEvent, SyncClaim, TransferDirection, now_ms};

use stash_engine::{EditError, Engine};

impl Session {
    /// Newest first.
    pub async fn items(&self) -> Vec<ItemSnapshot> {
        let query = Query {
            text: String::new(),
            kinds: Vec::new(),
            created_after_ms: None,
            created_before_ms: None,
            group_id: None,
            only: None,
            sort: SortOrder::CreatedDesc,
            group_by: GroupBy::None,
            now_ms: now_ms(),
            utc_offset_ms: 0,
        };
        self.query_items(query, false)
            .await
            .into_iter()
            .flat_map(|(_, items)| items)
            .collect()
    }

    /// `unsynced_only` replaces `query.only` with the items that failed to broadcast.
    pub async fn query_items(&self, mut query: Query, unsynced_only: bool) -> Vec<(GroupKey, Vec<ItemSnapshot>)> {
        if unsynced_only {
            query.only = Some(self.pending_sync.lock().unwrap().clone());
        }
        let engine = self.engine.lock().await;
        engine
            .query_items(&query)
            .into_iter()
            .map(|(key, items)| {
                (
                    key,
                    items.into_iter().map(|item| self.snapshot(&engine, item)).collect(),
                )
            })
            .collect()
    }

    /// `attachments` come from `stage_attachment`. `ttl_ms` makes the item
    /// expire that long from now, on every device. An item without
    /// attachments is broadcast right away. One with attachments (long text
    /// becomes one) is only stored, unsynced: call `sync_item` to upload and
    /// broadcast it.
    pub async fn add_item(
        &self,
        text: String,
        attachments: &[BlobId],
        group_id: Option<GroupId>,
        ttl_ms: Option<u64>,
    ) -> Result<ItemSnapshot, SessionError> {
        let staged = {
            let staged = self.staged.lock().unwrap();
            attachments
                .iter()
                .map(|id| staged.get(id).cloned().ok_or(SessionError::NotStaged))
                .collect::<Result<Vec<_>, _>>()?
        };

        let mut engine = self.engine.lock().await;
        let now = now_ms();
        let expires_at = ttl_ms.map(|ttl| now.saturating_add(ttl));
        let op = engine.add_item_expiring(now, text, staged, group_id, expires_at)?;
        {
            let mut staged = self.staged.lock().unwrap();
            for id in attachments {
                staged.remove(id);
            }
        }
        let ItemOp::Add(item) = &op else {
            unreachable!("add_item always produces ItemOp::Add")
        };
        let mut snapshot = ItemSnapshot::new(&engine, item, false);
        let sealed = item
            .attachments
            .is_empty()
            .then(|| engine.seal_for_all_members(&LogEntry::Item(op)));
        drop(engine);

        let item_id = snapshot.item.item_id;
        let sent = match sealed {
            Some(sealed) => self.push(sealed, "new item", Some(item_id)).await,
            None => false,
        };
        self.set_synced(item_id, sent);
        snapshot.synced = self.is_synced(&item_id);
        self.emit(SessionEvent::ItemUpsert(snapshot.clone()));
        Ok(snapshot)
    }

    /// Replaces the text. Attachments are fixed. `Ok(None)` if the item is gone.
    pub async fn edit_item(&self, item_id: ItemId, text: String) -> Result<Option<ItemSnapshot>, SessionError> {
        let mut engine = self.engine.lock().await;
        let op = match engine.edit_item(now_ms(), item_id, text) {
            Ok(op) => op,
            Err(EditError::NotFound) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let ItemOp::Add(item) = &op else {
            unreachable!("edit_item always produces ItemOp::Add")
        };
        let mut snapshot = ItemSnapshot::new(&engine, item, false);
        // Its blobs may not be on the relay yet. The upload in progress, or
        // the retry of the failed one, broadcasts the edit with them.
        let awaits_upload = !item.attachments.is_empty()
            && (!self.is_synced(&item_id) || self.syncing.lock().unwrap().contains(&item_id));
        let sealed = (!awaits_upload).then(|| engine.seal_for_all_members(&LogEntry::Item(op)));
        drop(engine);

        let sent = match sealed {
            Some(sealed) => self.push(sealed, "item edit", Some(item_id)).await,
            None => false,
        };
        self.set_synced(item_id, sent);
        snapshot.synced = self.is_synced(&item_id);
        self.emit(SessionEvent::ItemUpsert(snapshot.clone()));
        Ok(Some(snapshot))
    }

    /// Moves items into a group, or out of theirs with `None`, last write
    /// wins. A group left with a single item dissolves. Gone items are skipped.
    pub async fn set_items_group(&self, item_ids: &[ItemId], group_id: Option<GroupId>) {
        let mut engine = self.engine.lock().await;
        let ops = engine.set_items_group(now_ms(), item_ids, group_id);
        self.publish_item_ops(engine, ops).await;
    }

    /// Names a group on every device, last write wins. An empty name clears it.
    pub async fn rename_group(&self, group_id: GroupId, name: &str) {
        let mut engine = self.engine.lock().await;
        let op = engine.name_group(now_ms(), group_id, name.trim());
        let sealed = engine.seal_for_all_members(&LogEntry::Item(op));
        // Members show the name, so each changed.
        let snapshots: Vec<ItemSnapshot> = engine
            .active_items()
            .filter(|item| item.group_id == Some(group_id))
            .map(|item| self.snapshot(&engine, item))
            .collect();
        drop(engine);
        // The name is already stored here, so the app needn't wait for the broadcast.
        for snapshot in snapshots {
            self.emit(SessionEvent::ItemUpsert(snapshot));
        }
        self.push(sealed, "group name", None).await;
    }

    /// A group left with a single item dissolves.
    pub async fn remove_items(&self, item_ids: &[ItemId]) {
        let mut engine = self.engine.lock().await;
        let ops = engine.remove_items(now_ms(), item_ids);
        self.publish_item_ops(engine, ops).await;
    }

    /// Removes the items whose expiry has passed, here only: every device does
    /// the same on its own. Returns how many went.
    pub async fn purge_expired(&self) -> usize {
        let purged = self.engine.lock().await.purge_expired(now_ms());
        for item in &purged {
            for attachment in &item.attachments {
                if let Err(e) = self.thumbnails.delete(&attachment.blob_id) {
                    log::warn!("failed to delete expired thumbnail: {e}");
                }
            }
            self.pending_sync.lock().unwrap().remove(&item.item_id);
            self.emit(SessionEvent::ItemRemoved(item.item_id));
        }
        purged.len()
    }

    /// Uploads the item's blobs this device has, up to the upload limit, then
    /// broadcasts the item, so peers don't see a small attachment before they
    /// can fetch it. Larger ones go up when a peer asks. The engine lock is
    /// only held to read and seal, never across a network call. Also the first
    /// sync of an item with attachments. `None` if the item is gone, possibly
    /// removed during the upload.
    pub async fn sync_item(&self, item_id: ItemId) -> Option<ItemSnapshot> {
        let Some(_claim) = SyncClaim::new(&self.syncing, item_id) else {
            // Already uploading. That run reports the outcome.
            let engine = self.engine.lock().await;
            return engine.item(&item_id).map(|item| self.snapshot(&engine, item));
        };

        let attachments = self.engine.lock().await.item(&item_id)?.attachments.clone();
        let uploaded = self.upload_blobs(item_id, &attachments).await;

        // Re-read: the item may have been edited or removed during the upload.
        let engine = self.engine.lock().await;
        let item = engine.item(&item_id)?.clone();
        let sent_version = item.modified_at;
        let sealed = uploaded.then(|| engine.seal_for_all_members(&LogEntry::Item(ItemOp::Add(item))));
        drop(engine);

        let pushed = match sealed {
            Some(sealed) => self.push(sealed, "item", Some(item_id)).await,
            None => false,
        };
        let engine = self.engine.lock().await;
        // A remove during the push already cleared the item and told the UI.
        let item = engine.item(&item_id)?;
        // An edit during the push wasn't sent, so the retry sends it.
        self.set_synced(item_id, pushed && item.modified_at == sent_version);
        let snapshot = self.snapshot(&engine, item);
        drop(engine);
        // Also ends the item's TransferProgress.
        self.emit(SessionEvent::ItemUpsert(snapshot.clone()));
        Some(snapshot)
    }

    /// Re-broadcasts every active item and re-uploads every blob within the
    /// upload limit. By hand: digests bring a member what the relay lost
    /// without it, see `reconcile`. Returns the item count.
    pub async fn resync_all(&self) -> Result<usize, SessionError> {
        self.uploaded.lock().unwrap().clear();
        let (item_ids, sealed_names) = {
            let engine = self.engine.lock().await;
            let item_ids: Vec<ItemId> = engine.active_items().map(|item| item.item_id).collect();
            let mut sealed_names = Vec::new();
            for op in engine.group_name_ops() {
                sealed_names.extend(engine.seal_for_all_members(&LogEntry::Item(op))?);
            }
            (item_ids, sealed_names)
        };
        if let Err(e) = self.deliver(Outbound::Mailbox(sealed_names)).await {
            log::warn!("failed to resend group names: {e}");
        }
        let count = item_ids.len();
        for item_id in item_ids {
            self.sync_item(item_id).await;
        }
        Ok(count)
    }

    /// Uploads every blob of `attachments` that this device has, hasn't
    /// uploaded yet and is within the upload limit, one at a time. Progress
    /// is summed over the item. Returns whether all of them made it.
    /// Failures are logged, not propagated.
    async fn upload_blobs(&self, item_id: ItemId, attachments: &[Attachment]) -> bool {
        // Without a relay, peers fetch blobs over the LAN when they need them.
        if !self.has_relay() {
            return true;
        }
        let mut pending: Vec<&Attachment> = {
            let uploaded = self.uploaded.lock().unwrap();
            attachments.iter().filter(|a| !uploaded.contains(&a.blob_id)).collect()
        };
        if pending.is_empty() {
            return true;
        }
        // Larger ones wait for a device to ask, see `serve_blob_requests`.
        let limit = self.upload_limit().await;
        pending.retain(|a| chunked::sealed_len(a.size_bytes) <= limit);
        let total: u64 = pending.iter().map(|a| chunked::sealed_len(a.size_bytes)).sum();
        let mut done = 0u64;
        for attachment in pending {
            let blob = self
                .engine
                .lock()
                .await
                .blob_store()
                .and_then(|store| Ok(store.reader(&attachment.blob_id)?));
            let (file, size) = match blob {
                Ok(Some(blob)) => blob,
                // Received from a peer and never fetched. Its sender uploads it.
                Ok(None) => continue,
                Err(e) => {
                    log::warn!("failed to read attachment ciphertext for upload: {e}");
                    return false;
                }
            };
            let events = self.events.clone();
            let offset = done;
            let result = self
                .relay()
                .put_blob_file(file, size, move |sent_bytes, _| {
                    events.send(SessionEvent::TransferProgress {
                        item_id,
                        direction: TransferDirection::Upload,
                        sent_bytes: offset + sent_bytes,
                        total_bytes: total,
                    });
                })
                .await;
            match result {
                Ok(_) => {}
                // Retrying can't help, and the item shouldn't wait for it:
                // other devices fetch the blob over the LAN.
                Err(e) if e.is_too_large() => {
                    log::warn!("attachment not uploaded to the relay: {e}");
                    self.emit(SessionEvent::SyncError(format!(
                        "An attachment was not uploaded to the relay ({e}). Other devices can fetch it when they are nearby."
                    )));
                }
                Err(e) => {
                    log::warn!("failed to upload attachment blob: {e}");
                    return false;
                }
            }
            self.uploaded.lock().unwrap().insert(attachment.blob_id);
            done += size;
        }
        true
    }

    /// Seals local item ops, then broadcasts them in order with the engine
    /// released, telling the app about each. Items whose attachments haven't
    /// been uploaded yet are stored locally but not broadcast until the
    /// background loop picks them up
    async fn publish_item_ops(&self, engine: MutexGuard<'_, Engine>, ops: Vec<ItemOp>) {
        let mut sealed_ops: Vec<(_, Change)> = Vec::new();
        let mut deferred = Vec::new();
        for op in ops {
            match op {
                ItemOp::Add(ref item) => {
                    let item_id = item.item_id;
                    let awaits_upload = !item.attachments.is_empty()
                        && (!self.is_synced(&item_id) || self.syncing.lock().unwrap().contains(&item_id));
                    if awaits_upload {
                        // Show the change locally but don't broadcast yet.
                        self.set_synced(item_id, false);
                        deferred.push(ItemSnapshot::new(&engine, item, false));
                    } else {
                        let version = item.modified_at;
                        let sealed = engine.seal_for_all_members(&LogEntry::Item(op));
                        sealed_ops.push((sealed, Change::Upsert(item_id, version)));
                    }
                }
                ItemOp::Remove { item_id, .. } => {
                    self.pending_sync.lock().unwrap().remove(&item_id);
                    let sealed = engine.seal_for_all_members(&LogEntry::Item(op));
                    sealed_ops.push((sealed, Change::Removed(item_id)));
                }
                ItemOp::NameGroup { .. } | ItemOp::Retime { .. } => {
                    let sealed = engine.seal_for_all_members(&LogEntry::Item(op));
                    sealed_ops.push((sealed, Change::None));
                }
            }
        }
        drop(engine);

        for snapshot in deferred {
            self.emit(SessionEvent::ItemUpsert(snapshot));
        }

        for (sealed, change) in sealed_ops {
            let item_id = match &change {
                Change::Upsert(item_id, _) => Some(*item_id),
                _ => None,
            };
            let sent = self.push(sealed, "item change", item_id).await;
            match change {
                Change::Upsert(item_id, version) => {
                    let engine = self.engine.lock().await;
                    // Removed or changed again during the broadcast: that
                    // change reports itself.
                    let Some(item) = engine.item(&item_id).filter(|item| item.modified_at == version) else {
                        continue;
                    };
                    self.set_synced(item_id, sent);
                    let snapshot = self.snapshot(&engine, item);
                    drop(engine);
                    self.emit(SessionEvent::ItemUpsert(snapshot));
                }
                Change::Removed(item_id) => self.emit(SessionEvent::ItemRemoved(item_id)),
                Change::None => {}
            }
        }
    }
}

/// What a published item op changed, for the event sent after its broadcast.
enum Change {
    Upsert(ItemId, HlcTimestamp),
    Removed(ItemId),
    None,
}
