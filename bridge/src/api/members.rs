use super::*;

impl StashHandle {
    pub async fn members_list(&self) -> Result<Vec<DeviceView>, ApiError> {
        let me = self.session.device_id().await;
        Ok(self
            .session
            .members()
            .await
            .into_iter()
            .map(|id| DeviceView::new(id, me))
            .collect())
    }

    /// Another member removed this device. Only a reset gets it back into a group.
    pub async fn is_removed(&self) -> bool {
        self.session.is_removed().await
    }

    /// Removes `device_id` and rotates the epoch.
    pub async fn member_remove(&self, device_id: Vec<u8>) -> Result<(), ApiError> {
        Ok(self.session.remove_member(to_device_id(device_id)?).await?)
    }
}
