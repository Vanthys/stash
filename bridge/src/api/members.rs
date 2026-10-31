use super::*;

impl StashHandle {
    pub async fn members_list(&self) -> Result<Vec<DeviceView>, ApiError> {
        let me = self.session.device_id().await;
        Ok(self
            .session
            .members()
            .await
            .into_iter()
            .map(|id| DeviceView::with_lan(id, me, self.session.lan_status(&id)))
            .collect())
    }

    /// Another member removed this device. Only a reset gets it back into a group.
    pub async fn is_removed(&self) -> bool {
        self.session.is_removed().await
    }

    /// Removes `device_id` and rotates the epoch. False if the other devices
    /// couldn't be told yet; that's retried with the next sync.
    pub async fn member_remove(&self, device_id: String) -> Result<bool, ApiError> {
        Ok(self.session.remove_member(to_device_id(device_id)?).await?)
    }

    /// Tells the other devices this one is leaving. Call before resetting.
    /// An error means they may not know, and this device is still a member.
    pub async fn leave_stash(&self) -> Result<(), ApiError> {
        Ok(self.session.leave().await?)
    }
}
