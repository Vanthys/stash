use super::*;

impl StashHandle {
    /// Encrypts bytes into the local blob store, for `item_add`. `preview`
    /// is a ThumbHash from `thumbhash_encode`. Staged files that never get
    /// added stay in the blob store until local data is reset. For data
    /// that's only in memory; a file goes through `attachment_stage_file`.
    pub async fn attachment_stage(
        &self,
        name: String,
        mime_type: String,
        plaintext: Vec<u8>,
        preview: Option<Vec<u8>>,
    ) -> Result<AttachmentView, ApiError> {
        let attachment = self
            .session
            .stage_attachment(name, mime_type, &plaintext, preview)
            .await?;
        Ok(AttachmentView::from(&attachment))
    }

    /// `attachment_stage` for the file at `path`, read a chunk at a time as
    /// it's encrypted, so a large file isn't held in memory.
    pub async fn attachment_stage_file(
        &self,
        name: String,
        mime_type: String,
        path: String,
        preview: Option<Vec<u8>>,
    ) -> Result<AttachmentView, ApiError> {
        let attachment = self
            .session
            .stage_attachment_file(name, mime_type, path.into(), preview)
            .await?;
        Ok(AttachmentView::from(&attachment))
    }

    /// Decrypts the attachment into a file at `path`, a chunk at a time, so
    /// a large one isn't held in memory. Fetched first, and
    /// `request_if_missing` as for `item_get_attachment`. A partial file
    /// never shows at `path`. False if the item or attachment is gone.
    pub async fn item_attachment_to_file(
        &self,
        id: String,
        blob_id: String,
        path: String,
        request_if_missing: bool,
    ) -> Result<bool, ApiError> {
        let (item_id, blob_id) = (to_item_id(id)?, to_blob_id(blob_id)?);
        Ok(self
            .session
            .attachment_to_file(item_id, blob_id, path.into(), request_if_missing)
            .await?)
    }

    /// Fetches the blob from a nearby device or the relay if this device
    /// doesn't have it yet. If neither has it, this errors. With
    /// `request_if_missing`, the other devices are first asked to upload it:
    /// it then arrives with a later sync, announced by the item's
    /// `ItemUpsert`. Pass false for thumbnails, so they don't pull a large
    /// file to the relay. `Ok(None)` if the item or attachment is gone. The
    /// whole plaintext in memory; `item_attachment_to_file` streams.
    pub async fn item_get_attachment(
        &self,
        id: String,
        blob_id: String,
        request_if_missing: bool,
    ) -> Result<Option<Vec<u8>>, ApiError> {
        let (item_id, blob_id) = (to_item_id(id)?, to_blob_id(blob_id)?);
        Ok(if request_if_missing {
            self.session.attachment(item_id, blob_id).await?
        } else {
            self.session.attachment_if_available(item_id, blob_id).await?
        })
    }

    /// Where each of the item's attachments can be fetched from. Asks the
    /// relay about those this device doesn't have. Empty if the item is gone.
    pub async fn item_attachment_locations(&self, id: String) -> Result<Vec<AttachmentLocationView>, ApiError> {
        Ok(self
            .session
            .attachment_locations(to_item_id(id)?)
            .await
            .into_iter()
            .map(|(blob_id, location)| AttachmentLocationView {
                blob_id: id_string(&blob_id),
                location: location.into(),
            })
            .collect())
    }

    /// The largest attachment, in bytes, that is uploaded to the relay before
    /// another device asks for it. Larger ones are uploaded on request.
    /// `None` uploads everything the relay accepts. Not persisted: set it
    /// after every start.
    pub fn set_upload_limit(&self, bytes: Option<i64>) {
        self.session.set_upload_limit(bytes.map(|b| b.max(0) as u64));
    }
}
