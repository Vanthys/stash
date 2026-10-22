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
                    .map(|item| ItemView::from_item(&engine, item, self.is_synced(&item.item_id)))
                    .collect(),
            })
            .collect())
    }

    /// Uploads the item's blobs this device has, then broadcasts the item, so
    /// peers never see an attachment they can't fetch yet. The engine lock is
    /// only held to read and seal, never across a network call. `None` if the
    /// item is gone, possibly removed during the upload.
    pub(super) async fn sync_item(&self, item_id: ItemId) -> Option<ItemView> {
        let Some(_claim) = SyncClaim::new(&self.syncing, item_id) else {
            // Already uploading. That run reports the outcome.
            let engine = self.engine.lock().await;
            return engine
                .item(&item_id)
                .map(|item| ItemView::from_item(&engine, item, self.is_synced(&item_id)));
        };

        let attachments = self.engine.lock().await.item(&item_id)?.attachments.clone();
        let uploaded = self.upload_blobs(item_id, &attachments).await;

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
        let view = ItemView::from_item(&engine, engine.item(&item_id)?, synced);
        self.set_synced(item_id, synced);
        drop(engine);
        // Also clears the UI's TransferProgress entry for this item.
        self.emit(StashEvent::ItemUpsert(view.clone()));
        Some(view)
    }

    /// Uploads every blob of `attachments` that this device has and hasn't
    /// uploaded yet, one at a time. Progress is summed over the item. Returns
    /// whether all of them made it. Failures are logged, not propagated.
    async fn upload_blobs(&self, item_id: ItemId, attachments: &[Attachment]) -> bool {
        let pending: Vec<&Attachment> = {
            let uploaded = self.uploaded.lock().unwrap();
            attachments.iter().filter(|a| !uploaded.contains(&a.blob_id)).collect()
        };
        // The AEAD tag makes each ciphertext 16 bytes larger than the plaintext.
        let total: u64 = pending.iter().map(|a| a.size_bytes + 16).sum();
        let mut done = 0u64;
        for attachment in pending {
            let ciphertext = match self.engine.lock().await.attachment_ciphertext(&attachment.blob_id) {
                Ok(Some(bytes)) => bytes,
                // Received from a peer and never fetched. Its sender uploads it.
                Ok(None) => continue,
                Err(e) => {
                    eprintln!("stash-bridge: failed to read attachment ciphertext for upload: {e}");
                    return false;
                }
            };
            let size = ciphertext.len() as u64;
            let events = self.events.clone();
            let id_for_events = item_id.to_vec();
            let offset = done;
            let result = self
                .mailbox_client
                .put_blob_with_progress(ciphertext, move |sent_bytes, _| {
                    let _ = events.send(StashEvent::TransferProgress {
                        item_id: id_for_events.clone(),
                        direction: TransferDirection::Upload,
                        sent_bytes: offset + sent_bytes,
                        total_bytes: total,
                    });
                })
                .await;
            if let Err(e) = result {
                eprintln!("stash-bridge: failed to upload attachment blob: {e}");
                return false;
            }
            self.uploaded.lock().unwrap().insert(attachment.blob_id);
            done += size;
        }
        true
    }

    /// Re-broadcasts every active item and re-uploads every blob. Needed because the
    /// relay mailbox is a bounded ring buffer, so late joiners miss old broadcasts and
    /// failed uploads never retry. Returns the item count.
    pub async fn resync_all(&self) -> Result<usize, ApiError> {
        self.uploaded.lock().unwrap().clear();
        let (item_ids, sealed_names) = {
            let engine = self.engine.lock().await;
            let item_ids: Vec<ItemId> = engine.active_items().map(|item| item.item_id).collect();
            let mut sealed_names = Vec::new();
            for op in engine.group_name_ops() {
                sealed_names.extend(engine.seal_for_all_members(&LogEntry::Item(op)).map_err(err)?);
            }
            (item_ids, sealed_names)
        };
        if let Err(e) = sync::push_sealed(&self.mailbox_client, sealed_names).await {
            eprintln!("stash-bridge: failed to resend group names: {e}");
        }
        let count = item_ids.len();
        for item_id in item_ids {
            self.sync_item(item_id).await;
        }
        Ok(count)
    }

    /// Uploads and broadcasts one item, see `sync_item`. Also the first sync
    /// of an item with attachments. `Ok(None)` if the item no longer exists.
    pub async fn item_retry_sync(&self, id: Vec<u8>) -> Result<Option<ItemView>, ApiError> {
        Ok(self.sync_item(to_item_id(id)?).await)
    }

    /// `attachments` are blob ids from `attachment_stage`. `ttl_ms` makes the
    /// item expire that long from now, on every device. An item without
    /// attachments is broadcast right away. One with attachments (long text
    /// becomes one) is only stored, unsynced: call `item_retry_sync` to upload
    /// and broadcast it.
    pub async fn item_add(
        &self,
        text: String,
        attachments: Vec<Vec<u8>>,
        group_id: Option<Vec<u8>>,
        ttl_ms: Option<u64>,
    ) -> Result<ItemView, ApiError> {
        let blob_ids = attachments.into_iter().map(to_blob_id).collect::<Result<Vec<_>, _>>()?;
        let group_id = group_id.map(to_group_id).transpose()?;
        let attachments = {
            let staged = self.staged.lock().unwrap();
            blob_ids
                .iter()
                .map(|id| staged.get(id).cloned().ok_or_else(|| err("attachment was not staged")))
                .collect::<Result<Vec<_>, _>>()?
        };

        let mut engine = self.engine.lock().await;
        let now = now_ms();
        let expires_at = ttl_ms.map(|ttl| now.saturating_add(ttl));
        let op = engine
            .add_item_expiring(now, text, attachments, group_id, expires_at)
            .map_err(err)?;
        {
            let mut staged = self.staged.lock().unwrap();
            for id in &blob_ids {
                staged.remove(id);
            }
        }
        let item = match &op {
            ItemOp::Add(item) => item.clone(),
            _ => unreachable!("add_item always produces ItemOp::Add"),
        };
        let synced = if item.attachments.is_empty() {
            match sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Item(op)).await {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("stash-bridge: failed to broadcast new item: {e}");
                    false
                }
            }
        } else {
            false
        };
        self.set_synced(item.item_id, synced);
        let view = ItemView::from_item(&engine, &item, synced);
        drop(engine);
        self.emit(StashEvent::ItemUpsert(view.clone()));
        Ok(view)
    }

    /// Replaces the text. Attachments are fixed. `Ok(None)` if the item is gone.
    pub async fn item_edit(&self, id: Vec<u8>, text: String) -> Result<Option<ItemView>, ApiError> {
        let item_id = to_item_id(id)?;
        let mut engine = self.engine.lock().await;
        let op = match engine.edit_item(now_ms(), item_id, text) {
            Ok(op) => op,
            Err(EditError::NotFound) => return Ok(None),
            Err(e) => return Err(err(e)),
        };
        let item = match &op {
            ItemOp::Add(item) => item.clone(),
            _ => unreachable!("edit_item always produces ItemOp::Add"),
        };
        let synced = match sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Item(op)).await {
            Ok(()) => true,
            Err(e) => {
                eprintln!("stash-bridge: failed to broadcast item edit: {e}");
                false
            }
        };
        self.set_synced(item.item_id, synced);
        let view = ItemView::from_item(&engine, &item, synced);
        drop(engine);
        self.emit(StashEvent::ItemUpsert(view.clone()));
        Ok(Some(view))
    }

    /// Moves items into a group, or out of theirs with `None`, last write
    /// wins. A group left with a single item dissolves. Gone items are skipped.
    pub async fn items_set_group(&self, ids: Vec<Vec<u8>>, group_id: Option<Vec<u8>>) -> Result<(), ApiError> {
        let item_ids = ids.into_iter().map(to_item_id).collect::<Result<Vec<_>, _>>()?;
        let group_id = group_id.map(to_group_id).transpose()?;
        let mut engine = self.engine.lock().await;
        let ops = engine.set_items_group(now_ms(), &item_ids, group_id);
        self.publish_item_ops(engine, ops).await;
        Ok(())
    }

    /// Names a group on every device, last write wins. An empty name clears it.
    pub async fn group_rename(&self, group_id: Vec<u8>, name: String) -> Result<(), ApiError> {
        let group_id = to_group_id(group_id)?;
        let mut engine = self.engine.lock().await;
        let op = engine.name_group(now_ms(), group_id, name.trim());
        if let Err(e) = sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Item(op)).await {
            eprintln!("stash-bridge: failed to broadcast group name: {e}");
        }
        // Members show the name, so each changed.
        let views: Vec<ItemView> = engine
            .active_items()
            .filter(|item| item.group_id == Some(group_id))
            .map(|item| ItemView::from_item(&engine, item, self.is_synced(&item.item_id)))
            .collect();
        drop(engine);
        for view in views {
            self.emit(StashEvent::ItemUpsert(view));
        }
        Ok(())
    }

    pub async fn item_remove(&self, id: Vec<u8>) -> Result<(), ApiError> {
        self.items_remove(vec![id]).await
    }

    /// A group left with a single item dissolves.
    pub async fn items_remove(&self, ids: Vec<Vec<u8>>) -> Result<(), ApiError> {
        let item_ids = ids.into_iter().map(to_item_id).collect::<Result<Vec<_>, _>>()?;
        let mut engine = self.engine.lock().await;
        let ops = engine.remove_items(now_ms(), &item_ids);
        self.publish_item_ops(engine, ops).await;
        Ok(())
    }

    /// Removes the items whose expiry has passed, here only: every device does
    /// the same on its own. Call on start, on resume and now and then while the
    /// app is open. Returns how many went.
    pub async fn items_purge_expired(&self) -> usize {
        let purged = self.engine.lock().await.purge_expired(now_ms());
        for item in &purged {
            for attachment in &item.attachments {
                if let Err(e) = self.thumbnails.delete(&attachment.blob_id) {
                    eprintln!("stash-bridge: failed to delete expired thumbnail: {e}");
                }
            }
            self.pending_sync.lock().unwrap().remove(&item.item_id);
            self.emit(StashEvent::ItemRemoved {
                id: item.item_id.to_vec(),
            });
        }
        purged.len()
    }

    /// Broadcasts local item ops in order, then tells the app about each.
    async fn publish_item_ops(&self, engine: tokio::sync::MutexGuard<'_, Engine>, ops: Vec<ItemOp>) {
        let mut events = Vec::new();
        for op in ops {
            let synced = match sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Item(op.clone())).await {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("stash-bridge: failed to broadcast item change: {e}");
                    false
                }
            };
            match op {
                ItemOp::Add(item) => {
                    self.set_synced(item.item_id, synced);
                    events.push(StashEvent::ItemUpsert(ItemView::from_item(&engine, &item, synced)));
                }
                ItemOp::Remove { item_id, .. } => {
                    self.pending_sync.lock().unwrap().remove(&item_id);
                    events.push(StashEvent::ItemRemoved { id: item_id.to_vec() });
                }
                ItemOp::NameGroup { .. } => {}
            }
        }
        drop(engine);
        for event in events {
            self.emit(event);
        }
    }
}
