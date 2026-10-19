use super::*;

impl StashHandle {
    pub async fn members_list(&self) -> Result<Vec<DeviceView>, ApiError> {
        let engine = self.engine.lock().await;
        let me = engine.device_id();
        Ok(engine
            .active_members()
            .map(|d| DeviceView::from_identity(d, me))
            .collect())
    }

    /// Another member removed this device. Only a reset gets it back into a group.
    pub async fn is_removed(&self) -> bool {
        self.engine.lock().await.is_removed()
    }

    /// Removes `device_id` and rotates the epoch.
    pub async fn member_remove(&self, device_id: Vec<u8>) -> Result<(), ApiError> {
        let target = to_device_id(device_id.clone())?;
        let mut engine = self.engine.lock().await;
        let next_epoch = engine.current_epoch().map(|e| e.epoch + 1).unwrap_or(1);
        let (leave, rotate) = engine.remove_device(target, next_epoch).map_err(err)?;

        if let Err(e) = sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Membership(leave.clone())).await {
            eprintln!("stash-bridge: failed to broadcast member removal: {e}");
        }
        if let Err(e) = sync::broadcast_epoch_rotate(&engine, &self.mailbox_client, &rotate).await {
            eprintln!("stash-bridge: failed to broadcast epoch rotation: {e}");
        }
        if let Err(e) = sync::notify_removed(&engine, &self.mailbox_client, target, &leave, &rotate).await {
            eprintln!("stash-bridge: failed to tell the removed device: {e}");
        }
        drop(engine);
        self.emit(StashEvent::MemberLeft { device_id });
        self.emit(StashEvent::EpochChanged { epoch: rotate.epoch });
        Ok(())
    }
}
