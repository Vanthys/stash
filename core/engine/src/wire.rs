//! Sealing log entries for members and opening and dispatching theirs.

use stash_crdt::{RotationError, RotationOutcome, open_log_entry, seal_log_entry};
use stash_schema::{DeviceId, LogEntry, MailboxToken, MembershipOp, WireEnvelope};

use crate::{ControlFor, Engine, EngineError, InboundEvent, MembershipChange, Reconcile, SealedFor};

impl Engine {
    /// Changes with every epoch (technical.md §9.2).
    pub fn own_mailbox_token(&self) -> Result<MailboxToken, EngineError> {
        let epoch = self.epoch.as_ref().ok_or(EngineError::NoEpoch)?;
        Ok(epoch.mailbox_token(&self.identity.device_id()))
    }

    pub fn seal_for(&self, recipient: DeviceId, entry: &LogEntry) -> Result<(MailboxToken, WireEnvelope), EngineError> {
        let epoch = self.epoch.as_ref().ok_or(EngineError::NoEpoch)?;
        let token = epoch.mailbox_token(&recipient);
        let envelope = seal_log_entry(&self.identity, epoch, token, entry)?;
        Ok((token, envelope))
    }

    /// Mailboxes are per-device, so a broadcast is one envelope per member.
    /// Each comes with its recipient, so it can go over the LAN instead.
    pub fn seal_for_all_members(&self, entry: &LogEntry) -> Result<Vec<SealedFor>, EngineError> {
        let me = self.identity.device_id();
        self.membership
            .active_members()
            .filter(|member| member.device_id != me)
            .map(|member| {
                let (token, envelope) = self.seal_for(member.device_id, entry)?;
                Ok((member.device_id, token, envelope))
            })
            .collect()
    }

    /// Returns the sender too. Requires a current epoch. Stale devices recover
    /// via `open_from_control`.
    pub fn open_from_mailbox(
        &mut self,
        now_ms: u64,
        envelope: &WireEnvelope,
    ) -> Result<(DeviceId, InboundEvent), EngineError> {
        let epoch = self.epoch.clone().ok_or(EngineError::NoEpoch)?;
        let (sender_id, entry) = open_log_entry(&epoch, &self.membership, envelope)?;
        self.heard_from.insert(sender_id);
        Ok((sender_id, self.dispatch_log_entry(now_ms, sender_id, entry)?))
    }

    /// Two per other member, this period's and the last, see
    /// `stash_crdt::control`. Independent of epochs; works without one.
    pub fn own_control_tokens(&self, now_ms: u64) -> Vec<stash_schema::ControlToken> {
        stash_crdt::control_tokens_to_pull(&self.identity, &self.membership, now_ms)
    }

    /// Doesn't depend on any epoch secret, so works when ours is missing or stale.
    pub fn seal_for_control(
        &self,
        now_ms: u64,
        recipient: DeviceId,
        entry: &LogEntry,
    ) -> Result<stash_schema::ControlEnvelope, EngineError> {
        Ok(stash_crdt::seal_control_entry(
            &self.identity,
            &self.membership,
            recipient,
            entry,
            now_ms,
        )?)
    }

    /// Used to double-deliver `EpochRotate` as a durable breadcrumb.
    pub fn seal_for_control_all_members(&self, now_ms: u64, entry: &LogEntry) -> Result<Vec<ControlFor>, EngineError> {
        let me = self.identity.device_id();
        self.membership
            .active_members()
            .filter(|member| member.device_id != me)
            .map(|member| {
                Ok((
                    member.device_id,
                    self.seal_for_control(now_ms, member.device_id, entry)?,
                ))
            })
            .collect()
    }

    /// Works with no current epoch; this is how a stale device recovers one.
    pub fn open_from_control(
        &mut self,
        now_ms: u64,
        envelope: &stash_schema::ControlEnvelope,
    ) -> Result<(DeviceId, InboundEvent), EngineError> {
        let (sender_id, entry) = stash_crdt::open_control_entry(&self.identity, &self.membership, envelope, now_ms)?;
        self.heard_from.insert(sender_id);
        Ok((sender_id, self.dispatch_log_entry(now_ms, sender_id, entry)?))
    }

    fn dispatch_log_entry(
        &mut self,
        now_ms: u64,
        sender_id: DeviceId,
        entry: LogEntry,
    ) -> Result<InboundEvent, EngineError> {
        match entry {
            LogEntry::Item(op) => {
                self.apply_remote_item_op(now_ms, op);
                Ok(InboundEvent::ItemApplied)
            }
            LogEntry::Membership(op) => {
                let left_on_its_own = matches!(
                    &op,
                    MembershipOp::Leave { device_id, removed_by, .. } if device_id == removed_by
                );
                // A member that removes another rotates itself.
                if self.apply_remote_membership(&op, false)? && left_on_its_own && !self.is_removed() {
                    self.rotate_if_lowest()?;
                }
                Ok(InboundEvent::MembershipApplied)
            }
            LogEntry::EpochRotate(rotate) => {
                let outcome = self.apply_epoch_rotation(&rotate)?;
                if let RotationOutcome::Included(state) = &outcome {
                    self.membership_changes.push(MembershipChange::Epoch(state.epoch));
                }
                Ok(InboundEvent::EpochRotationApplied(outcome))
            }
            LogEntry::EpochCatchupResponse(response) => {
                let sender_x25519 = self
                    .membership
                    .get(&sender_id)
                    .map(|d| d.x25519_public)
                    .ok_or(RotationError::NotActiveMember)?;
                let before = self.current_epoch().map(|e| e.epoch);
                self.apply_catchup_response(&sender_x25519, &response)?;
                let after = self.current_epoch().map(|e| e.epoch);
                if after != before
                    && let Some(epoch) = after
                {
                    self.membership_changes.push(MembershipChange::Epoch(epoch));
                }
                Ok(InboundEvent::CatchupResponseApplied)
            }
            LogEntry::Transports(transports) => {
                self.apply_transports(sender_id, transports);
                Ok(InboundEvent::TransportsApplied)
            }
            LogEntry::BlobWanted(blob_id) => {
                // Only for a blob of an item, so a member can't have this
                // device upload whatever it once staged.
                let attached = self
                    .items
                    .active_items()
                    .any(|item| item.attachments.iter().any(|a| a.blob_id == blob_id));
                if attached && self.has_blob(&blob_id) {
                    self.blob_requests.push(blob_id);
                }
                Ok(InboundEvent::BlobWanted)
            }
            LogEntry::Digest(digest) => Ok(self.receive_reconcile(sender_id, Reconcile::Digest(digest))),
            LogEntry::IdList(list) => Ok(self.receive_reconcile(sender_id, Reconcile::IdList(list))),
            LogEntry::ItemsWanted(item_ids) => Ok(self.receive_reconcile(sender_id, Reconcile::Wanted(item_ids))),
        }
    }
}
