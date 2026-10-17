use super::*;

impl StashHandle {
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

    /// Uploads the item's blob if this device has it, then broadcasts the item,
    /// so peers never see an attachment they can't fetch yet. The engine lock is
    /// only held to read and seal, never across a network call. `None` if the
    /// item is gone, possibly removed during the upload.
    pub(super) async fn sync_item(&self, item_id: ItemId) -> Option<ItemView> {
        let Some(_claim) = SyncClaim::new(&self.syncing, item_id) else {
            // Already uploading. That run reports the outcome.
            let engine = self.engine.lock().await;
            return engine
                .item(&item_id)
                .map(|item| ItemView::from_item(item, self.is_synced(&item_id)));
        };

        let engine = self.engine.lock().await;
        let ciphertext = match &engine.item(&item_id)?.attachment {
            Some(attachment) => engine.attachment_ciphertext(&attachment.blob_id),
            None => Ok(None),
        };
        drop(engine);
        let uploaded = match ciphertext {
            Ok(Some(bytes)) => self.upload_blob(item_id, bytes).await,
            // No attachment, or one received from a peer and never fetched.
            Ok(None) => true,
            Err(e) => {
                eprintln!("stash-bridge: failed to read attachment ciphertext for upload: {e}");
                false
            }
        };

        // Re-read: the item may have been edited or removed during the upload.
        let engine = self.engine.lock().await;
        let item = engine.item(&item_id)?.clone();
        let sealed = if uploaded {
            engine
                .seal_for_all_members(&LogEntry::Item(ItemOp::Add(item.clone())))
                .map_err(|e| eprintln!("stash-bridge: failed to seal item: {e}"))
                .ok()
        } else {
            None
        };
        drop(engine);

        let synced = match sealed {
            Some(sealed) => match sync::push_sealed(&self.mailbox_client, sealed).await {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("stash-bridge: failed to broadcast item: {e}");
                    false
                }
            },
            None => false,
        };
        let engine = self.engine.lock().await;
        // A remove during the push already cleared the item and told the UI.
        let view = ItemView::from_item(engine.item(&item_id)?, synced);
        self.set_synced(item_id, synced);
        drop(engine);
        // Also clears the UI's TransferProgress entry for this item.
        self.emit(StashEvent::ItemUpsert(view.clone()));
        Some(view)
    }

    /// Returns whether the upload succeeded. Failures are logged, not propagated.
    async fn upload_blob(&self, item_id: ItemId, ciphertext: Vec<u8>) -> bool {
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
        let item_ids: Vec<ItemId> = {
            let engine = self.engine.lock().await;
            engine.active_items().map(|item| item.item_id).collect()
        };
        let count = item_ids.len();
        for item_id in item_ids {
            self.sync_item(item_id).await;
        }
        Ok(count)
    }

    /// Uploads and broadcasts one item, see `sync_item`. Also the first sync
    /// after `item_add_attachment`. `Ok(None)` if the item no longer exists.
    pub async fn item_retry_sync(&self, id: Vec<u8>) -> Result<Option<ItemView>, ApiError> {
        Ok(self.sync_item(to_item_id(id)?).await)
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
}
