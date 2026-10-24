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
            .engine
            .lock()
            .await
            .store_attachment(name, mime_type, &plaintext, preview)
            .map_err(err)?;
        let view = AttachmentView::from_attachment(&attachment);
        self.staged.lock().unwrap().insert(attachment.blob_id, attachment);
        Ok(view)
    }

    /// Fetches the blob from the relay if this device doesn't have it yet.
    /// `Ok(None)` if the item or attachment is gone.
    pub async fn item_get_attachment(&self, id: Vec<u8>, blob_id: Vec<u8>) -> Result<Option<Vec<u8>>, ApiError> {
        let item_id = to_item_id(id)?;
        let blob_id = to_blob_id(blob_id)?;
        let engine = self.engine.lock().await;
        let Some(attachment) = engine.attachment(&item_id, &blob_id).cloned() else {
            return Ok(None);
        };
        match engine.attachment_plaintext(&attachment) {
            Ok(plaintext) => Ok(Some(plaintext)),
            Err(AttachmentError::BlobMissing) => {
                // Metadata synced but the blob didn't. Fetch it from the relay on demand.
                let events = self.events.clone();
                let id_for_events = item_id.to_vec();
                let ciphertext = self
                    .mailbox_client
                    .get_blob_with_progress(&blob_id, move |sent_bytes, total_bytes| {
                        let _ = events.send(StashEvent::TransferProgress {
                            item_id: id_for_events.clone(),
                            direction: TransferDirection::Download,
                            sent_bytes,
                            total_bytes,
                        });
                    })
                    .await
                    .map_err(err)?
                    .ok_or_else(|| {
                        err("attachment not found on the relay either, it may have expired or never finished uploading")
                    })?;
                engine.store_attachment_ciphertext(&ciphertext).map_err(err)?;
                engine.attachment_plaintext(&attachment).map(Some).map_err(err)
            }
            Err(e) => Err(err(e)),
        }
    }
}
