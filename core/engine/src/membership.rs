//! Group membership and epoch rotations.

use stash_crdt::{
    RotationError, RotationOutcome, apply_rotation, initiate_rotation, signed_leave, verify_rotation,
    wrap_current_epoch,
};
use stash_schema::{DeviceId, DevicePublicIdentity, EpochCatchupResponse, EpochRotate, MembershipOp};

use crate::{Engine, MembershipChange};

impl Engine {
    /// An op this device already has changes nothing and isn't stored again.
    pub fn apply_membership_op(&mut self, op: &MembershipOp) -> Result<(), RotationError> {
        self.apply_membership(op, false)
    }

    /// `vouched` is for a leave inside an active member's rotation, see
    /// `MembershipSet::apply_vouched`.
    fn apply_membership(&mut self, op: &MembershipOp, vouched: bool) -> Result<(), RotationError> {
        let known = match op {
            MembershipOp::Join { device, .. } => self.is_active_member(&device.device_id),
            // Its remover may have been removed since, which would fail the check.
            MembershipOp::Leave { device_id, .. } if self.membership.is_removed(device_id) => return Ok(()),
            MembershipOp::Leave { .. } => false,
        };
        if vouched {
            self.membership.apply_vouched(op)?;
        } else {
            self.membership.apply(op)?;
        }
        if !known {
            self.persist_membership_op(op);
        }
        Ok(())
    }

    /// Applies an op from another device and records what it changed.
    /// Returns whether it made an active member leave.
    pub(crate) fn apply_remote_membership(&mut self, op: &MembershipOp, vouched: bool) -> Result<bool, RotationError> {
        let device_id = match op {
            MembershipOp::Join { device, .. } => device.device_id,
            MembershipOp::Leave { device_id, .. } => *device_id,
        };
        // Replayed by a catch-up, say. The removal stands.
        if matches!(op, MembershipOp::Join { .. }) && self.membership.is_removed(&device_id) {
            return Ok(false);
        }
        // Ops arrive more than once, so only a change in standing counts.
        let was_active = self.is_active_member(&device_id);
        self.apply_membership(op, vouched)?;
        match (was_active, self.is_active_member(&device_id)) {
            (false, true) => {
                self.membership_changes.push(MembershipChange::Joined(device_id));
                Ok(false)
            }
            (true, false) => {
                // This device's own removal shows as `is_removed`.
                if device_id != self.device_id() {
                    self.membership_changes.push(MembershipChange::Left(device_id));
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Every op that built this device's view of the group, in an order that
    /// applies, to catch up a member that may have missed some.
    pub fn membership_history(&self) -> Vec<MembershipOp> {
        self.membership.history()
    }

    /// Since process start. Used to notice a freshly paired device announcing itself.
    pub fn heard_from(&self, device_id: &DeviceId) -> bool {
        self.heard_from.contains(device_id)
    }

    pub fn is_active_member(&self, device_id: &DeviceId) -> bool {
        self.membership.is_active(device_id)
    }

    pub fn active_members(&self) -> impl Iterator<Item = &DevicePublicIdentity> {
        self.membership.active_members()
    }

    /// Another member removed this device. It can't rejoin with this identity.
    pub fn is_removed(&self) -> bool {
        self.membership.is_removed(&self.identity.device_id())
    }

    /// Returns the `Leave` and `EpochRotate` to broadcast (technical.md §9.2).
    pub fn remove_device(&mut self, target: DeviceId) -> Result<(MembershipOp, EpochRotate), RotationError> {
        let next_epoch = self.epoch.as_ref().map_or(1, |e| e.epoch + 1);
        let leave = signed_leave(&self.identity, target);
        self.membership.apply(&leave)?;
        self.persist_membership_op(&leave);
        let (rotate, new_epoch) = initiate_rotation(&self.identity, &self.membership, next_epoch)?;
        self.set_epoch(new_epoch);
        Ok((leave, rotate))
    }

    /// This device's own `Leave`, to send before wiping. Not applied here:
    /// the device is about to be reset, and a leave that couldn't be sent
    /// must leave it a member.
    pub fn leave_op(&self) -> MembershipOp {
        signed_leave(&self.identity, self.identity.device_id())
    }

    /// Moves the group to a fresh epoch when the current one can't stay:
    /// - A device left on its own. It can't rotate the epoch it leaves, since
    ///   the others would drop the rotation along with its sender.
    /// - Two members rotated at once, so the group is on two secrets, or on
    ///   one that was wrapped for a device the other rotation removed.
    ///
    /// The remaining member with the lowest id does it, so only one rotates.
    /// Members that disagree on who that is for a moment rotate at once, and
    /// that is settled the same way.
    pub(crate) fn rotate_if_lowest(&mut self) -> Result<(), RotationError> {
        let me = self.identity.device_id();
        let lowest = self.membership.active_members().map(|d| d.device_id).min();
        let Some(current) = self.epoch.as_ref().map(|e| e.epoch) else {
            return Ok(());
        };
        if lowest != Some(me) {
            return Ok(());
        }
        let (rotate, new_epoch) = initiate_rotation(&self.identity, &self.membership, current + 1)?;
        self.membership_changes.push(MembershipChange::Epoch(new_epoch.epoch));
        self.set_epoch(new_epoch);
        self.rotations.push(rotate);
        Ok(())
    }

    /// Rotations from `rotate_if_lowest` since the last call. Broadcast
    /// them like `remove_device`'s.
    pub fn take_rotations(&mut self) -> Vec<EpochRotate> {
        std::mem::take(&mut self.rotations)
    }

    /// Rotations arrive twice (mailbox and control channel) and in any order
    /// (technical.md §9.3). The removals a rotation carries are applied
    /// first, whatever becomes of the rotation itself.
    ///
    /// - Newer than the current epoch: this device moves to it.
    /// - Older: ignored.
    /// - The same epoch with the same secret: the second copy, ignored.
    /// - The same epoch with another secret: two members rotated at once. The
    ///   lower secret wins, so everyone in both lands on the same one.
    ///
    /// Afterwards the lowest member rotates again if the epoch this device
    /// ends up on can't stay, see `rotate_if_lowest`.
    pub fn apply_epoch_rotation(&mut self, rotate: &EpochRotate) -> Result<RotationOutcome, RotationError> {
        let current = self.epoch.as_ref().map(|e| e.epoch);
        let older = current.is_some_and(|current| rotate.epoch < current);
        match verify_rotation(&self.membership, rotate) {
            Ok(()) => {}
            // Say from a device removed since.
            Err(_) if older => return Ok(RotationOutcome::Stale),
            Err(e) => return Err(e),
        }
        let mut someone_left = false;
        for leave in rotate
            .leaves
            .iter()
            .filter(|op| matches!(op, MembershipOp::Leave { .. }))
        {
            match self.apply_remote_membership(leave, true) {
                Ok(left) => someone_left |= left,
                Err(_) if older => {}
                Err(e) => return Err(e),
            }
        }
        if self.is_removed() {
            return Ok(RotationOutcome::Excluded);
        }

        let outcome = if older {
            RotationOutcome::Stale
        } else {
            apply_rotation(&self.identity, &self.membership, rotate)?
        };
        let same_epoch = current == Some(rotate.epoch);
        let (outcome, split) = match outcome {
            RotationOutcome::Included(state) if same_epoch => {
                let held = self.epoch.as_ref().map(|e| e.secret);
                if held == Some(state.secret) {
                    (RotationOutcome::Stale, false)
                } else if held.is_some_and(|held| state.secret < held) {
                    self.set_epoch(state.clone());
                    (RotationOutcome::Included(state), true)
                } else {
                    (RotationOutcome::Stale, true)
                }
            }
            RotationOutcome::Included(state) => {
                self.set_epoch(state.clone());
                (RotationOutcome::Included(state), false)
            }
            // No wrap at the epoch this device is on: it joined after, and
            // has that epoch from whoever invited it.
            RotationOutcome::Excluded if same_epoch => (RotationOutcome::Stale, false),
            other => (other, false),
        };

        let adopted = matches!(outcome, RotationOutcome::Included(_));
        // The epoch this device is on was wrapped for a removed device: by
        // this rotation if it moved to it, by an earlier one if it didn't.
        let leaked = if adopted {
            rotate
                .wraps
                .iter()
                .any(|wrap| self.membership.is_removed(&wrap.recipient))
        } else {
            someone_left
        };
        if split || leaked {
            self.rotate_if_lowest()?;
        }
        Ok(outcome)
    }

    pub(crate) fn is_newer_epoch(&self, epoch: u64) -> bool {
        self.epoch.as_ref().is_none_or(|current| epoch > current.epoch)
    }

    /// The current epoch wrapped for `device_id`, unasked, for a member that
    /// may have missed a rotation (technical.md §9.4). It ignores one that
    /// isn't newer. Errors for a device that isn't an active member.
    pub fn catchup_response_for(&self, device_id: DeviceId) -> Result<EpochCatchupResponse, RotationError> {
        let current = self.epoch.as_ref().ok_or(RotationError::NotActiveMember)?;
        wrap_current_epoch(&self.identity, &self.membership, current, device_id)
    }

    /// Members that remote ops added or removed, and epochs they moved to,
    /// since the last call, in order. Callers tell the UI about them.
    pub fn take_membership_changes(&mut self) -> Vec<MembershipChange> {
        std::mem::take(&mut self.membership_changes)
    }
}
