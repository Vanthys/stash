//! Whole user actions for the app, some of which leave work running in the
//! background. The steps they combine stay public, so tests can drive each.

use std::sync::Arc;

use stash_schema::{BlobId, GroupId};

use super::{ItemSnapshot, PairAccepted, Relay, Session, SessionError};

impl Session {
    /// `add_item`, then uploads and broadcasts an item with attachments in the
    /// background. Returns once the item is stored; how the upload went
    /// arrives as its next `ItemUpsert`.
    pub async fn add_item_and_sync(
        self: &Arc<Self>,
        text: String,
        attachments: &[BlobId],
        group_id: Option<GroupId>,
        ttl_ms: Option<u64>,
    ) -> Result<ItemSnapshot, SessionError> {
        let snapshot = self.add_item(text, attachments, group_id, ttl_ms).await?;
        // Long text becomes an attachment too, so check the stored item.
        if !snapshot.item.attachments.is_empty() {
            let session = Arc::clone(self);
            let item_id = snapshot.item.item_id;
            tokio::spawn(async move { session.sync_item(item_id).await });
        }
        Ok(snapshot)
    }

    /// `edit_item`, then kicks off `sync_item` in the background if the item's
    /// attachments haven't been uploaded yet.
    pub async fn edit_item_and_sync(
        self: &Arc<Self>,
        item_id: stash_schema::ItemId,
        text: String,
    ) -> Result<Option<ItemSnapshot>, SessionError> {
        let snapshot = self.edit_item(item_id, text).await?;
        if snapshot
            .as_ref()
            .is_some_and(|s| !s.synced && !s.item.attachments.is_empty())
        {
            let session = Arc::clone(self);
            tokio::spawn(async move { session.sync_item(item_id).await });
        }
        Ok(snapshot)
    }

    /// `accept_pairing`, then re-sends every item in the background: the
    /// relay keeps only a short buffer, so the new device would miss older ones.
    pub async fn accept_pairing_and_resync(
        self: &Arc<Self>,
        request_bytes: &[u8],
    ) -> Result<PairAccepted, SessionError> {
        let accepted = self.accept_pairing(request_bytes).await?;
        self.resync_for_new_member();
        Ok(accepted)
    }

    pub(crate) fn resync_for_new_member(self: &Arc<Self>) {
        if self.has_relay() {
            let session = Arc::clone(self);
            tokio::spawn(async move {
                if let Err(e) = session.resync_all().await {
                    log::warn!("resync for a new device failed: {e}");
                }
            });
        }
    }

    /// The new device's side of a response code, start to finish: joins the
    /// group, moves to the inviter's relay if it has one, since devices on
    /// different relays can't sync, and then tells the group. Returns that relay.
    pub async fn join(self: &Arc<Self>, response_bytes: &[u8]) -> Result<Option<Relay>, SessionError> {
        let relay = self.apply_pair_response(response_bytes).await?;
        self.finish_join(relay.clone()).await?;
        Ok(relay)
    }

    /// `join` after the response applied.
    pub(crate) async fn finish_join(self: &Arc<Self>, relay: Option<Relay>) -> Result<(), SessionError> {
        self.membership_changed();
        if relay.is_some() {
            self.set_relay(relay).await?;
        }
        // The join still completes if this fails: the inviter already counts
        // this device, and the announcement goes out again with the next sync.
        self.announce_join_or_retry().await;
        // Each member answers with its own.
        self.announce_transports_soon();
        Ok(())
    }
}
