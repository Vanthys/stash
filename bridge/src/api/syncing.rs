use super::*;

impl StashHandle {
    /// Starts background sync, replacing any running loop. `direct_listen_addr` also accepts LAN peers.
    pub async fn sync_start(&self, direct_listen_addr: Option<String>) -> Result<(), ApiError> {
        Ok(self.session.start_sync(direct_listen_addr).await?)
    }

    pub async fn sync_stop(&self) {
        self.session.stop_sync().await;
    }

    pub async fn sync_now(&self) -> Result<SyncSummaryView, ApiError> {
        Ok(self.session.sync_now().await?.into())
    }
}
