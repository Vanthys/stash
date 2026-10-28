use stash_schema::{Attachment, BlobId, ItemId};

use super::{Session, SessionError, SessionEvent, TransferDirection};
use stash_engine::AttachmentError;

impl Session {
    /// Encrypts a file into the local blob store, for `add_item`. `preview`
    /// is a ThumbHash. Staged files that never get added stay in the blob
    /// store until local data is reset.
    pub async fn stage_attachment(
        &self,
        name: String,
        mime_type: String,
        plaintext: &[u8],
        preview: Option<Vec<u8>>,
    ) -> Result<Attachment, SessionError> {
        let attachment = self
            .engine
            .lock()
            .await
            .store_attachment(name, mime_type, plaintext, preview)?;
        self.staged
            .lock()
            .unwrap()
            .insert(attachment.blob_id, attachment.clone());
        Ok(attachment)
    }

    /// The plaintext, fetched from the relay if this device doesn't have it
    /// yet. `Ok(None)` if the item or attachment is gone. The engine stays
    /// free during the download.
    pub async fn attachment(&self, item_id: ItemId, blob_id: BlobId) -> Result<Option<Vec<u8>>, SessionError> {
        let attachment = {
            let engine = self.engine.lock().await;
            let Some(attachment) = engine.attachment(&item_id, &blob_id).cloned() else {
                return Ok(None);
            };
            match engine.attachment_plaintext(&attachment) {
                Ok(plaintext) => return Ok(Some(plaintext)),
                // Metadata synced but the blob didn't. Fetch it on demand,
                // from a device on the LAN if one has it, else the relay.
                Err(AttachmentError::BlobMissing) => attachment,
                Err(e) => return Err(e.into()),
            }
        };
        if self.fetch_blob_nearby(&blob_id).await {
            return Ok(Some(self.engine.lock().await.attachment_plaintext(&attachment)?));
        }
        let events = self.events.clone();
        let ciphertext = self
            .relay()
            .get_blob_with_progress(&blob_id, move |sent_bytes, total_bytes| {
                events.send(SessionEvent::TransferProgress {
                    item_id,
                    direction: TransferDirection::Download,
                    sent_bytes,
                    total_bytes,
                });
            })
            .await?
            .ok_or(SessionError::BlobUnavailable)?;
        let engine = self.engine.lock().await;
        engine.store_attachment_ciphertext(&ciphertext)?;
        Ok(Some(engine.attachment_plaintext(&attachment)?))
    }

    /// The encrypted local thumbnail cache, keyed by attachment blob id.
    pub fn thumbnail(&self, blob_id: &BlobId) -> Result<Option<Vec<u8>>, SessionError> {
        Ok(self.thumbnails.get(blob_id)?)
    }

    pub fn put_thumbnail(&self, blob_id: &BlobId, thumbnail: &[u8]) -> Result<(), SessionError> {
        Ok(self.thumbnails.put(blob_id, thumbnail)?)
    }

    pub fn delete_thumbnail(&self, blob_id: &BlobId) -> Result<(), SessionError> {
        Ok(self.thumbnails.delete(blob_id)?)
    }
}
