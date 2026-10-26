use stash_session::Query;

use super::*;

impl StashHandle {
    /// Newest first.
    pub async fn items_list(&self) -> Result<Vec<ItemView>, ApiError> {
        Ok(self.session.items().await.into_iter().map(ItemView::from).collect())
    }

    /// `utc_offset_minutes` makes `GroupBy::Date` follow the viewer's local days.
    pub async fn items_query(&self, query: ItemQuery, utc_offset_minutes: i32) -> Result<Vec<ItemGroup>, ApiError> {
        let search_query = Query {
            text: query.text,
            kinds: query.kinds,
            created_after_ms: query.created_after_ms,
            created_before_ms: query.created_before_ms,
            only: None,
            sort: query.sort,
            group_by: query.group_by,
            now_ms: now_ms(),
            utc_offset_ms: i64::from(utc_offset_minutes) * 60_000,
        };
        Ok(self
            .session
            .query_items(search_query, query.unsynced_only)
            .await
            .into_iter()
            .map(|(key, items)| ItemGroup {
                key: key.id().to_string(),
                label: key.label().to_string(),
                items: items.into_iter().map(ItemView::from).collect(),
            })
            .collect())
    }

    /// Re-broadcasts every active item and re-uploads every blob, for late
    /// joiners and failed uploads. Returns the item count.
    pub async fn resync_all(&self) -> Result<usize, ApiError> {
        Ok(self.session.resync_all().await?)
    }

    /// Uploads the item's blobs, then broadcasts it. Also the first sync of
    /// an item with attachments. `Ok(None)` if the item no longer exists.
    pub async fn item_retry_sync(&self, id: Vec<u8>) -> Result<Option<ItemView>, ApiError> {
        Ok(self.session.sync_item(to_item_id(id)?).await.map(ItemView::from))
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
        Ok(self.session.add_item(text, &blob_ids, group_id, ttl_ms).await?.into())
    }

    /// Replaces the text. Attachments are fixed. `Ok(None)` if the item is gone.
    pub async fn item_edit(&self, id: Vec<u8>, text: String) -> Result<Option<ItemView>, ApiError> {
        Ok(self.session.edit_item(to_item_id(id)?, text).await?.map(ItemView::from))
    }

    /// Moves items into a group, or out of theirs with `None`, last write
    /// wins. A group left with a single item dissolves. Gone items are skipped.
    pub async fn items_set_group(&self, ids: Vec<Vec<u8>>, group_id: Option<Vec<u8>>) -> Result<(), ApiError> {
        let item_ids = ids.into_iter().map(to_item_id).collect::<Result<Vec<_>, _>>()?;
        let group_id = group_id.map(to_group_id).transpose()?;
        self.session.set_items_group(&item_ids, group_id).await;
        Ok(())
    }

    /// Names a group on every device, last write wins. An empty name clears it.
    pub async fn group_rename(&self, group_id: Vec<u8>, name: String) -> Result<(), ApiError> {
        self.session.rename_group(to_group_id(group_id)?, &name).await;
        Ok(())
    }

    pub async fn item_remove(&self, id: Vec<u8>) -> Result<(), ApiError> {
        self.items_remove(vec![id]).await
    }

    /// A group left with a single item dissolves.
    pub async fn items_remove(&self, ids: Vec<Vec<u8>>) -> Result<(), ApiError> {
        let item_ids = ids.into_iter().map(to_item_id).collect::<Result<Vec<_>, _>>()?;
        self.session.remove_items(&item_ids).await;
        Ok(())
    }

    /// Removes the items whose expiry has passed, here only: every device does
    /// the same on its own. Call on start, on resume and now and then while the
    /// app is open. Returns how many went.
    pub async fn items_purge_expired(&self) -> usize {
        self.session.purge_expired().await
    }
}
