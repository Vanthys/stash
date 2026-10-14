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

    /// Returns whether the upload succeeded. Failures are logged, not propagated.
    pub(super) async fn upload_attachment_blob(
        &self,
        engine: &Engine,
        item_id: ItemId,
        attachment: &AttachmentRef,
    ) -> bool {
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
            if let Some(attachment) = &attachment
                && !self.upload_attachment_blob(&engine, item_id, attachment).await
            {
                synced = false;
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
        if let Some(attachment) = &attachment
            && !self.upload_attachment_blob(&engine, item_id, attachment).await
        {
            synced = false;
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
}
