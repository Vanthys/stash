use stash_schema::{DeviceId, LogEntry};

use super::{Session, SessionError, SessionEvent};
use stash_engine::sync;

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

        if let Err(e) = sync::broadcast(&engine, &self.mailbox_client, &LogEntry::Membership(leave.clone())).await {
            eprintln!("stash-engine: failed to broadcast member removal: {e}");
        }
        if let Err(e) = sync::broadcast_epoch_rotate(&engine, &self.mailbox_client, &rotate).await {
            eprintln!("stash-engine: failed to broadcast epoch rotation: {e}");
        }
        if let Err(e) = sync::notify_removed(&engine, &self.mailbox_client, device_id, &leave, &rotate).await {
            eprintln!("stash-engine: failed to tell the removed device: {e}");
        }
        drop(engine);
        self.emit(SessionEvent::MemberLeft(device_id));
        self.emit(SessionEvent::EpochChanged(rotate.epoch));
        Ok(())
    }
}
