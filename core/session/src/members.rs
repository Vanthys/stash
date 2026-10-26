use stash_schema::{ControlEnvelope, DeviceId, LogEntry};

use super::{Session, SessionError, SessionEvent};
use stash_engine::{EngineError, sync};

/// `sync::push_control` for envelopes that may have failed to seal.
async fn push_control(
    client: &stash_transport::MailboxClient,
    sealed: Result<Vec<ControlEnvelope>, EngineError>,
) -> Result<(), sync::SyncError> {
    sync::push_control(client, sealed?).await
}

impl Session {
    /// Including this device.
    pub async fn members(&self) -> Vec<DeviceId> {
        self.engine.lock().await.active_members().map(|d| d.device_id).collect()
    }

    /// Another member removed this device. Only a reset gets it back into a group.
    pub async fn is_removed(&self) -> bool {
        self.engine.lock().await.is_removed()
    }

    /// Removes `device_id`, rotates the epoch, and tells the group and the
    /// removed device. Delivery failures are logged, not returned.
    pub async fn remove_member(&self, device_id: DeviceId) -> Result<(), SessionError> {
        let mut engine = self.engine.lock().await;
        let (leave, rotate) = engine.remove_device(device_id)?;
        let rotate_entry = LogEntry::EpochRotate(rotate.clone());
        let sealed_leave = engine.seal_for_all_members(&LogEntry::Membership(leave.clone()));
        let sealed_rotate = engine.seal_for_all_members(&rotate_entry);
        // A copy on each control token, for members offline for the rotation.
        let control_rotate = engine.seal_for_control_all_members(&rotate_entry);
        let notice = sync::seal_removal_notice(&engine, device_id, &leave, &rotate);
        drop(engine);

        self.emit(SessionEvent::MemberLeft(device_id));
        self.emit(SessionEvent::EpochChanged(rotate.epoch));
        self.push(sealed_leave, "member removal").await;
        if self.push(sealed_rotate, "epoch rotation").await
            && let Err(e) = push_control(&self.relay(), control_rotate).await
        {
            log::warn!("failed to leave the epoch rotation on the control channel: {e}");
        }
        if let Err(e) = push_control(&self.relay(), notice).await {
            log::warn!("failed to tell the removed device: {e}");
        }
        Ok(())
    }
}
