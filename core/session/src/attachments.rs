use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use stash_schema::{Attachment, BlobId, ItemId, LogEntry};
use stash_transport::RelayLimits;

use super::{Session, SessionError, SessionEvent, TransferDirection, now_ms};

use stash_engine::AttachmentError;

/// Larger blobs stay off the relay until a device asks for them, unless the
/// app sets another limit.
pub const DEFAULT_UPLOAD_LIMIT: u64 = 20 * 1024 * 1024;

/// A wanted blob that hasn't shown up is asked for again after this long: the
/// request may have been lost, or no device that has the blob was online.
const ASK_AGAIN_AFTER_MS: u64 = 5 * 60 * 1000;

/// How long what the relay reported is used before asking again.
const LIMITS_MAX_AGE: Duration = Duration::from_secs(10 * 60);

/// Where an attachment can be fetched from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlobLocation {
    ThisDevice,
    Relay,
    /// Not here and not on the relay: a device that has it must be nearby,
    /// or online to upload it.
    OtherDevice,
    /// Not here, and the relay didn't answer.
    Unknown,
}

/// A blob this device asked the members for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Wanted {
    item_id: ItemId,
    asked_ms: u64,
}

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

    /// The largest blob that goes to the relay before a device asks for it.
    /// `None` leaves it to the relay's own limit.
    pub fn set_upload_limit(&self, bytes: Option<u64>) {
        self.upload_limit.store(bytes.unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    /// The lower of this device's limit and the largest blob the relay takes.
    pub(crate) async fn upload_limit(&self) -> u64 {
        let own = self.upload_limit.load(Ordering::Relaxed);
        match self.relay_limits().await {
            Some(limits) => own.min(limits.max_blob_bytes),
            None => own,
        }
    }

    /// What the relay reports, asked at most every `LIMITS_MAX_AGE`. `None`
    /// if it doesn't say or didn't answer.
    pub(crate) async fn relay_limits(&self) -> Option<RelayLimits> {
        if let Some((at, limits)) = self.relay_limits.lock().unwrap().clone()
            && at.elapsed() < LIMITS_MAX_AGE
        {
            return limits;
        }
        let limits = self.relay().limits().await.ok()?;
        *self.relay_limits.lock().unwrap() = Some((Instant::now(), limits.clone()));
        limits
    }

    /// Where each of the item's attachments is. Asks the relay about those
    /// this device doesn't have.
    pub async fn attachment_locations(&self, item_id: ItemId) -> Vec<(BlobId, BlobLocation)> {
        let blobs: Vec<(BlobId, bool)> = {
            let engine = self.engine.lock().await;
            let Some(item) = engine.item(&item_id) else {
                return Vec::new();
            };
            item.attachments
                .iter()
                .map(|a| (a.blob_id, engine.has_blob(&a.blob_id)))
                .collect()
        };
        let relay = self.has_relay().then(|| self.relay());
        let mut locations = Vec::with_capacity(blobs.len());
        for (blob_id, here) in blobs {
            let location = match (&relay, here) {
                (_, true) => BlobLocation::ThisDevice,
                (None, false) => BlobLocation::OtherDevice,
                (Some(relay), false) => match relay.has_blob(&blob_id).await {
                    Ok(true) => BlobLocation::Relay,
                    Ok(false) => BlobLocation::OtherDevice,
                    Err(_) => BlobLocation::Unknown,
                },
            };
            locations.push((blob_id, location));
        }
        locations
    }

    /// The plaintext, fetched from a nearby device or the relay if this
    /// device doesn't have it yet. If neither has it, the members are asked
    /// to upload it and this fails with `BlobRequested`: it arrives with a
    /// later sync. `Ok(None)` if the item or attachment is gone. The engine
    /// stays free during the download.
    pub async fn attachment(&self, item_id: ItemId, blob_id: BlobId) -> Result<Option<Vec<u8>>, SessionError> {
        self.fetch_attachment(item_id, blob_id, true).await
    }

    /// `attachment`, but if no nearby device and not the relay has it, this
    /// fails with `BlobElsewhere` and nobody is asked to upload. For
    /// thumbnails and the like, which shouldn't pull a large file to the relay.
    pub async fn attachment_if_available(
        &self,
        item_id: ItemId,
        blob_id: BlobId,
    ) -> Result<Option<Vec<u8>>, SessionError> {
        self.fetch_attachment(item_id, blob_id, false).await
    }

    async fn fetch_attachment(
        &self,
        item_id: ItemId,
        blob_id: BlobId,
        ask: bool,
    ) -> Result<Option<Vec<u8>>, SessionError> {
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
            .await?;
        let Some(ciphertext) = ciphertext else {
            if !ask {
                return Err(SessionError::BlobElsewhere);
            }
            self.want_blob(item_id, blob_id).await;
            return Err(SessionError::BlobRequested);
        };
        self.wanted.lock().unwrap().remove(&blob_id);
        let engine = self.engine.lock().await;
        engine.store_attachment_ciphertext(&ciphertext)?;
        Ok(Some(engine.attachment_plaintext(&attachment)?))
    }

    /// Asks every member to upload the blob, and remembers to fetch it.
    async fn want_blob(&self, item_id: ItemId, blob_id: BlobId) {
        self.wanted.lock().unwrap().insert(
            blob_id,
            Wanted {
                item_id,
                asked_ms: now_ms(),
            },
        );
        let sealed = self
            .engine
            .lock()
            .await
            .seal_for_all_members(&LogEntry::BlobWanted(blob_id));
        self.push(sealed, "attachment request", None).await;
    }

    /// Uploads the blobs members asked for, then downloads the ones this
    /// device asked for that have arrived.
    pub(crate) async fn run_transfers(&self) {
        let _one_at_a_time = self.transfers.lock().await;
        self.serve_blob_requests().await;
        self.fetch_wanted().await;
    }

    /// `run_transfers` in the background, unless a run is going or there is
    /// nothing to do.
    pub(crate) fn run_transfers_soon(self: &Arc<Self>) {
        if self.blob_requests.lock().unwrap().is_empty() && self.wanted.lock().unwrap().is_empty() {
            return;
        }
        let session = Arc::clone(self);
        tokio::spawn(async move {
            let Ok(_one_at_a_time) = session.transfers.try_lock() else {
                return;
            };
            session.serve_blob_requests().await;
            session.fetch_wanted().await;
        });
    }

    /// Uploads what members asked for, whatever its size: this is how a
    /// blob over the upload limit, or one the relay dropped, gets there.
    async fn serve_blob_requests(&self) {
        let requests = std::mem::take(&mut *self.blob_requests.lock().unwrap());
        let relay = self.relay();
        for blob_id in requests {
            // Another member may have been faster.
            if matches!(relay.has_blob(&blob_id).await, Ok(true)) {
                continue;
            }
            let ciphertext = match self.engine.lock().await.attachment_ciphertext(&blob_id) {
                Ok(Some(ciphertext)) => ciphertext,
                Ok(None) => continue,
                Err(e) => {
                    log::warn!("failed to read a requested attachment: {e}");
                    continue;
                }
            };
            match relay.put_blob(ciphertext).await {
                Ok(_) => {
                    self.uploaded.lock().unwrap().insert(blob_id);
                }
                Err(e) => log::warn!("failed to upload a requested attachment: {e}"),
            }
        }
    }

    /// Downloads the wanted blobs that are on the relay now, and asks again
    /// for those that have been missing for a while.
    async fn fetch_wanted(&self) {
        let wanted: Vec<(BlobId, Wanted)> = self
            .wanted
            .lock()
            .unwrap()
            .iter()
            .map(|(blob_id, want)| (*blob_id, *want))
            .collect();
        for (blob_id, want) in wanted {
            let item_id = want.item_id;
            {
                let engine = self.engine.lock().await;
                // Removed meanwhile, or fetched from a nearby device.
                if engine.attachment(&item_id, &blob_id).is_none() || engine.has_blob(&blob_id) {
                    self.wanted.lock().unwrap().remove(&blob_id);
                    continue;
                }
            }
            let events = self.events.clone();
            let fetched = self
                .relay()
                .get_blob_with_progress(&blob_id, move |sent_bytes, total_bytes| {
                    events.send(SessionEvent::TransferProgress {
                        item_id,
                        direction: TransferDirection::Download,
                        sent_bytes,
                        total_bytes,
                    });
                })
                .await;
            match fetched {
                Ok(Some(ciphertext)) => {
                    let engine = self.engine.lock().await;
                    if let Err(e) = engine.store_attachment_ciphertext(&ciphertext) {
                        log::warn!("failed to store a requested attachment: {e}");
                        continue;
                    }
                    self.wanted.lock().unwrap().remove(&blob_id);
                    // Tells the app it's here, and ends the TransferProgress.
                    if let Some(item) = engine.item(&item_id) {
                        self.emit(SessionEvent::ItemUpsert(self.snapshot(&engine, item)));
                    }
                }
                Ok(None) if now_ms().saturating_sub(want.asked_ms) >= ASK_AGAIN_AFTER_MS => {
                    self.want_blob(item_id, blob_id).await;
                }
                Ok(None) => {}
                Err(e) => {
                    log::debug!("failed to fetch a requested attachment: {e}");
                    return;
                }
            }
        }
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
