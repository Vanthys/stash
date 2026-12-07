use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use std::io::Write;
use std::path::PathBuf;

use stash_engine::attachments;
use stash_schema::{Attachment, BlobId, ItemId, LogEntry};
use stash_storage::BlobStore;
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
    /// Encrypts `plaintext` into the local blob store, for `add_item`.
    /// `preview` is a ThumbHash. Staged files that never get added stay in
    /// the blob store until local data is reset. For one in memory; see
    /// `stage_attachment_file`.
    pub async fn stage_attachment(
        &self,
        name: String,
        mime_type: String,
        plaintext: &[u8],
        preview: Option<Vec<u8>>,
    ) -> Result<Attachment, SessionError> {
        let store = self.engine.lock().await.blob_store()?;
        let attachment = attachments::seal(&store, name, mime_type, plaintext, preview)?;
        Ok(self.staged(attachment))
    }

    /// `stage_attachment` for the file at `path`, read a chunk at a time as
    /// it's encrypted, so a large one isn't held in memory, and without
    /// holding the engine meanwhile.
    pub async fn stage_attachment_file(
        &self,
        name: String,
        mime_type: String,
        path: PathBuf,
        preview: Option<Vec<u8>>,
    ) -> Result<Attachment, SessionError> {
        let store = self.engine.lock().await.blob_store()?;
        let attachment = blocking(move || {
            let file = std::fs::File::open(&path)?;
            attachments::seal(&store, name, mime_type, file, preview)
        })
        .await?;
        Ok(self.staged(attachment))
    }

    fn staged(&self, attachment: Attachment) -> Attachment {
        self.staged
            .lock()
            .unwrap()
            .insert(attachment.blob_id, attachment.clone());
        attachment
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
    /// stays free during the download. The whole plaintext in memory; see
    /// `attachment_to_file`.
    pub async fn attachment(&self, item_id: ItemId, blob_id: BlobId) -> Result<Option<Vec<u8>>, SessionError> {
        self.attachment_in_memory(item_id, blob_id, true).await
    }

    /// `attachment`, but if no nearby device and not the relay has it, this
    /// fails with `BlobElsewhere` and nobody is asked to upload. For
    /// thumbnails and the like, which shouldn't pull a large file to the relay.
    pub async fn attachment_if_available(
        &self,
        item_id: ItemId,
        blob_id: BlobId,
    ) -> Result<Option<Vec<u8>>, SessionError> {
        self.attachment_in_memory(item_id, blob_id, false).await
    }

    async fn attachment_in_memory(
        &self,
        item_id: ItemId,
        blob_id: BlobId,
        ask: bool,
    ) -> Result<Option<Vec<u8>>, SessionError> {
        let Some((store, attachment)) = self.ensure_blob(item_id, blob_id, ask).await? else {
            return Ok(None);
        };
        let mut plaintext = Vec::new();
        attachments::open(&store, &attachment, &mut plaintext)?;
        Ok(Some(plaintext))
    }

    /// Decrypts the attachment into a file at `path`, a chunk at a time, so a
    /// large one isn't held in memory. Fetched first as for `attachment`, and
    /// `ask` as there. Written beside `path` and moved there once whole, so a
    /// partial file never shows. `Ok(false)` if the item or attachment is gone.
    pub async fn attachment_to_file(
        &self,
        item_id: ItemId,
        blob_id: BlobId,
        path: PathBuf,
        ask: bool,
    ) -> Result<bool, SessionError> {
        let Some((store, attachment)) = self.ensure_blob(item_id, blob_id, ask).await? else {
            return Ok(false);
        };
        blocking(move || {
            // Its own per attempt, so two opens of one attachment don't write
            // into each other.
            let mut partial = path.clone().into_os_string();
            partial.push(format!(
                ".{}.part",
                stash_schema::hex::encode(&stash_crypto::random_nonce())
            ));
            let partial = PathBuf::from(partial);
            let written = std::fs::File::create_new(&partial)
                .map_err(AttachmentError::from)
                .and_then(|file| {
                    let mut out = std::io::BufWriter::new(file);
                    attachments::open(&store, &attachment, &mut out)?;
                    out.flush()?;
                    Ok(())
                });
            match written.and_then(|()| Ok(std::fs::rename(&partial, &path)?)) {
                Ok(()) => Ok(true),
                Err(e) => {
                    let _ = std::fs::remove_file(&partial);
                    Err(e)
                }
            }
        })
        .await
    }

    /// The blob store and the attachment, once its blob is on this device:
    /// from a nearby device if one has it, else the relay. If neither has
    /// it, the members are asked to upload it if `ask`. `None` if the item
    /// or attachment is gone.
    async fn ensure_blob(
        &self,
        item_id: ItemId,
        blob_id: BlobId,
        ask: bool,
    ) -> Result<Option<(BlobStore, Attachment)>, SessionError> {
        let (store, attachment) = {
            let engine = self.engine.lock().await;
            let Some(attachment) = engine.attachment(&item_id, &blob_id).cloned() else {
                return Ok(None);
            };
            let store = engine.blob_store()?;
            if engine.has_blob(&blob_id) {
                return Ok(Some((store, attachment)));
            }
            (store, attachment)
        };
        // Metadata synced but the blob didn't. Fetch it on demand.
        if self.fetch_blob_nearby(&blob_id).await {
            return Ok(Some((store, attachment)));
        }
        if !self.download_blob(&store, item_id, blob_id).await? {
            if !ask {
                return Err(SessionError::BlobElsewhere);
            }
            self.want_blob(item_id, blob_id).await;
            return Err(SessionError::BlobRequested);
        }
        self.wanted.lock().unwrap().remove(&blob_id);
        Ok(Some((store, attachment)))
    }

    /// Downloads the blob from the relay into the blob store as it arrives.
    /// `Ok(false)` if the relay doesn't have it. Bytes that aren't the blob
    /// are dropped, so they never stand in for it.
    async fn download_blob(&self, store: &BlobStore, item_id: ItemId, blob_id: BlobId) -> Result<bool, SessionError> {
        let mut writer = store.writer()?;
        let events = self.events.clone();
        let found = self
            .relay()
            .get_blob_into(
                &blob_id,
                |chunk| writer.write_all(chunk),
                move |sent_bytes, total_bytes| {
                    events.send(SessionEvent::TransferProgress {
                        item_id,
                        direction: TransferDirection::Download,
                        sent_bytes,
                        total_bytes,
                    });
                },
            )
            .await?;
        if !found {
            return Ok(false);
        }
        // Checked before it's stored, so other bytes never replace or remove
        // a blob already here.
        if !writer.finish_as(&blob_id)? {
            return Err(AttachmentError::Corrupt.into());
        }
        Ok(true)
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
            let blob = self
                .engine
                .lock()
                .await
                .blob_store()
                .and_then(|store| Ok(store.reader(&blob_id)?));
            let (file, len) = match blob {
                Ok(Some(blob)) => blob,
                Ok(None) => continue,
                Err(e) => {
                    log::warn!("failed to read a requested attachment: {e}");
                    continue;
                }
            };
            match relay.put_blob_file(file, len, |_, _| {}).await {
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
            let Ok(store) = self.engine.lock().await.blob_store() else {
                return;
            };
            match self.download_blob(&store, item_id, blob_id).await {
                Ok(true) => {
                    self.wanted.lock().unwrap().remove(&blob_id);
                    // Tells the app it's here, and ends the TransferProgress.
                    let engine = self.engine.lock().await;
                    if let Some(item) = engine.item(&item_id) {
                        self.emit(SessionEvent::ItemUpsert(self.snapshot(&engine, item)));
                    }
                }
                Ok(false) if now_ms().saturating_sub(want.asked_ms) >= ASK_AGAIN_AFTER_MS => {
                    self.want_blob(item_id, blob_id).await;
                }
                Ok(false) => {}
                Err(SessionError::Attachment(e)) => log::warn!("failed to store a requested attachment: {e}"),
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

/// Runs file work off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AttachmentError> + Send + 'static,
) -> Result<T, SessionError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| SessionError::Io(std::io::Error::other(e)))?
        .map_err(SessionError::from)
}
