use super::*;

impl StashHandle {
    /// Encrypts a file into the local blob store, for `item_add`. `preview`
    /// is a ThumbHash from `thumbhash_encode`. Staged files that never get
    /// added stay in the blob store until local data is reset.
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

    /// Fetches the blob from the relay if this device doesn't have it yet.
    /// `Ok(None)` if the item or attachment is gone.
    pub async fn item_get_attachment(&self, id: Vec<u8>, blob_id: Vec<u8>) -> Result<Option<Vec<u8>>, ApiError> {
        Ok(self.session.attachment(to_item_id(id)?, to_blob_id(blob_id)?).await?)
    }
}
