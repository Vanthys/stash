use stash_schema::{DeviceId, LogEntry};

use super::{Outbound, Session, SessionError, SessionEvent, now_ms};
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
    /// removed device. Returns whether all of that reached the relay; what
    /// didn't is sent again with the next sync.
    pub async fn remove_member(&self, device_id: DeviceId) -> Result<bool, SessionError> {
        let mut engine = self.engine.lock().await;
        let (leave, rotate) = engine.remove_device(device_id)?;
        let rotate_entry = LogEntry::EpochRotate(rotate.clone());
        let sealed_leave = engine.seal_for_all_members(&LogEntry::Membership(leave.clone()));
        let sealed_rotate = engine.seal_for_all_members(&rotate_entry);
        // A copy on each control token, for members offline for the rotation.
        let now = now_ms();
        let control_rotate = engine.seal_for_control_all_members(now, &rotate_entry);
        let notice = sync::seal_removal_notice(&engine, device_id, &leave, &rotate, now);
        drop(engine);

        self.forget_member(device_id);
        self.membership_changed();
        self.emit(SessionEvent::MemberLeft(device_id));
        self.emit(SessionEvent::EpochChanged(rotate.epoch));
        let sent = [
            self.send_membership(sealed_leave.map(Outbound::Mailbox), "member removal")
                .await,
            self.send_membership(sealed_rotate.map(Outbound::Mailbox), "epoch rotation")
                .await,
            self.send_membership(control_rotate.map(Outbound::Control), "epoch rotation copy")
                .await,
            self.send_membership(notice.map(Outbound::Control), "removal notice")
                .await,
        ];
        Ok(sent.iter().all(|&sent| sent))
    }

    /// Tells the other members this device is leaving, before a reset. The
    /// leave isn't applied here, so after an error the device is still a
    /// member. A remaining member rotates the epoch once it gets the leave.
    pub async fn leave(&self) -> Result<(), SessionError> {
        let engine = self.engine.lock().await;
        let entry = LogEntry::Membership(engine.leave_op());
        let sealed = engine.seal_for_all_members(&entry)?;
        if sealed.is_empty() {
            return Ok(());
        }
        // A copy on each control token, for members that are offline.
        let control = engine.seal_for_control_all_members(now_ms(), &entry)?;
        drop(engine);

        self.deliver(Outbound::Mailbox(sealed)).await?;
        self.deliver(Outbound::Control(control)).await?;
        Ok(())
    }

    /// Sends the rotations this device started after a member left on its own.
    pub(crate) async fn send_rotations(&self, rotations: Vec<stash_schema::EpochRotate>) {
        for rotate in rotations {
            let entry = LogEntry::EpochRotate(rotate);
            let engine = self.engine.lock().await;
            let sealed = engine.seal_for_all_members(&entry);
            let control = engine.seal_for_control_all_members(now_ms(), &entry);
            drop(engine);
            self.send_membership(sealed.map(Outbound::Mailbox), "epoch rotation")
                .await;
            self.send_membership(control.map(Outbound::Control), "epoch rotation copy")
                .await;
        }
    }
}
