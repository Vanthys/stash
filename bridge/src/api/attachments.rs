use super::*;

impl StashHandle {
    pub async fn item_add_attachment(
        &self,
        content_type: String,
        mime_type: String,
        plaintext: Vec<u8>,
    ) -> Result<ItemView, ApiError> {
        let mut engine = self.engine.lock().await;
        let op = engine
            .add_attachment(now_ms(), content_type, mime_type, &plaintext)
            .map_err(err)?;
        let item = match &op {
            ItemOp::Add(item) => item.clone(),
            ItemOp::Remove { .. } => unreachable!("add_attachment always produces ItemOp::Add"),
        };
        let mut synced = match sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Item(op)).await {
            Ok(()) => true,
            Err(e) => {
                eprintln!("stash-bridge: failed to broadcast new attachment: {e}");
                false
            }
        };
        // The log entry only carries metadata. The blob is uploaded separately.
        if let Some(attachment) = &item.attachment
            && !self.upload_attachment_blob(&engine, item.item_id, attachment).await
        {
            synced = false;
        }
        self.set_synced(item.item_id, synced);
        let view = ItemView::from_item(&item, synced);
        drop(engine);
        self.emit(StashEvent::ItemUpsert(view.clone()));
        Ok(view)
    }

    pub async fn item_get_attachment(&self, id: Vec<u8>) -> Result<Option<Vec<u8>>, ApiError> {
        let item_id = to_item_id(id)?;
        let engine = self.engine.lock().await;
        match engine.get_attachment_plaintext(&item_id) {
            Ok(plaintext) => Ok(plaintext),
            Err(AttachmentError::BlobMissing) => {
                // Metadata synced but the blob didn't. Fetch it from the relay on demand.
                let Some(item) = engine.item(&item_id) else {
                    return Ok(None);
                };
                let Some(attachment) = &item.attachment else {
                    return Ok(None);
                };
                let blob_id = attachment.blob_id;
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
                engine.get_attachment_plaintext(&item_id).map_err(err)
            }
            Err(e) => Err(err(e)),
        }
    }
}
