use super::*;

impl StashHandle {
    /// Starts background sync, replacing any running loop. `direct_listen_addr` also accepts LAN peers.
    pub async fn sync_start(&self, direct_listen_addr: Option<String>) -> Result<(), ApiError> {
        Ok(self.session.start_sync(direct_listen_addr).await?)
    }

    pub async fn sync_stop(&self) {
        self.session.stop_sync().await;
    }

    /// Switches relays without reopening. `None` means no relay. A running
    /// background sync restarts on the new one.
    pub async fn set_relay(&self, relay_url: Option<String>, relay_passphrase: Option<String>) -> Result<(), ApiError> {
        Ok(self.session.set_relay(to_relay(relay_url, relay_passphrase)).await?)
    }

    pub async fn sync_now(&self) -> Result<SyncSummaryView, ApiError> {
        Ok(self.session.sync_now().await?.into())
    }
}
