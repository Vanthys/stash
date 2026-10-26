use stash_schema::{DeviceId, LogEntry};

use super::{Outbound, Session, SessionError, SessionEvent};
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
        let rotate_entry = LogEntry::EpochRotate(rotate.clone());
        let sealed_leave = engine.seal_for_all_members(&LogEntry::Membership(leave.clone()));
        let sealed_rotate = engine.seal_for_all_members(&rotate_entry);
        // A copy on each control token, for members offline for the rotation.
        let control_rotate = engine.seal_for_control_all_members(&rotate_entry);
        let notice = sync::seal_removal_notice(&engine, device_id, &leave, &rotate);
        drop(engine);

        self.emit(SessionEvent::MemberLeft(device_id));
        self.emit(SessionEvent::EpochChanged(rotate.epoch));
        self.send_membership(sealed_leave.map(Outbound::Mailbox), "member removal")
            .await;
        self.send_membership(sealed_rotate.map(Outbound::Mailbox), "epoch rotation")
            .await;
        self.send_membership(control_rotate.map(Outbound::Control), "epoch rotation copy")
            .await;
        self.send_membership(notice.map(Outbound::Control), "removal notice")
            .await;
        Ok(())
    }
}
