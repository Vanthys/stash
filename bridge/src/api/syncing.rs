use super::*;

impl StashHandle {
    /// Starts polling the relay, replacing any running loop.
    pub async fn sync_start(&self) -> Result<(), ApiError> {
        Ok(self.session.start_sync().await?)
    }

    pub async fn sync_stop(&self) {
        self.session.stop_sync().await;
    }

    /// Starts syncing with devices on the same network, found over mDNS.
    pub async fn lan_start(&self) -> Result<(), ApiError> {
        Ok(self.session.start_lan().await?)
    }

    pub async fn lan_stop(&self) {
        self.session.stop_lan().await;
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
