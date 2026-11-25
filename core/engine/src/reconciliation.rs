//! Finding out what this device and a member hold differently.

use std::collections::{HashMap, HashSet};

use stash_crdt::{RotationError, apply_catchup_response as crdt_apply_catchup_response, reconcile};
use stash_schema::{DeviceId, Digest, EpochCatchupResponse, IdEntry, IdList, ItemId, ItemOp, LogEntry};

use crate::{DigestAnswer, Engine, InboundEvent, Reconcile};

impl Engine {
    /// What this device holds, as hashes, to send every member now and then.
    pub fn digest(&self, now_ms: u64) -> Digest {
        Digest {
            epoch: self.epoch.as_ref().map_or(0, |e| e.epoch),
            membership: reconcile::membership_hash(&self.membership.history()),
            group_names: self.items.group_names_hash(),
            buckets: self.items.bucket_hashes(now_ms),
        }
    }

    /// The buckets where `theirs` holds exactly what this device does, so
    /// every item in them has reached its sender. None across epochs.
    pub fn matching_buckets(&self, now_ms: u64, theirs: &Digest) -> HashSet<u32> {
        let ours = self.digest(now_ms);
        if theirs.epoch != ours.epoch {
            return HashSet::new();
        }
        let ours: HashMap<u32, [u8; 32]> = ours.buckets.into_iter().collect();
        theirs
            .buckets
            .iter()
            .filter(|(bucket, hash)| ours.get(bucket) == Some(hash))
            .map(|(bucket, _)| *bucket)
            .collect()
    }

    /// Reconciliation messages from active members since the last call, in order.
    pub fn take_reconcile(&mut self) -> Vec<(DeviceId, Reconcile)> {
        std::mem::take(&mut self.reconcile_inbox)
    }

    /// What `sender` needs, going by its digest. A member behind on the
    /// epoch or the membership gets those, over the control channel. Items
    /// are only compared on the same epoch: it couldn't open them otherwise.
    /// At most `max_lists` buckets are listed, newest first, in lists of
    /// `max_entries`. The rest follow its next digest.
    pub fn answer_digest(
        &self,
        now_ms: u64,
        sender: DeviceId,
        theirs: &Digest,
        max_lists: usize,
        max_entries: usize,
    ) -> DigestAnswer {
        let mut answer = DigestAnswer::default();
        if !self.is_active_member(&sender) || self.is_removed() {
            return answer;
        }
        let ours = self.digest(now_ms);
        let behind = theirs.epoch < ours.epoch;
        if behind || theirs.membership != ours.membership {
            answer
                .control
                .extend(self.membership_history().into_iter().map(LogEntry::Membership));
        }
        if behind && let Ok(response) = self.catchup_response_for(sender) {
            answer.control.push(LogEntry::EpochCatchupResponse(response));
        }
        if theirs.epoch != ours.epoch {
            return answer;
        }
        let ours_by_bucket: HashMap<u32, [u8; 32]> = ours.buckets.iter().copied().collect();
        let theirs_by_bucket: HashMap<u32, [u8; 32]> = theirs.buckets.iter().copied().collect();
        let mut differing: Vec<u32> = ours_by_bucket
            .keys()
            .chain(theirs_by_bucket.keys())
            .filter(|bucket| ours_by_bucket.get(bucket) != theirs_by_bucket.get(bucket))
            .copied()
            .collect();
        differing.sort_unstable_by(|a, b| b.cmp(a));
        differing.dedup();
        for bucket in differing.into_iter().take(max_lists) {
            answer.control.extend(
                self.items
                    .id_lists(now_ms, bucket, None, None, true, max_entries)
                    .into_iter()
                    .map(LogEntry::IdList),
            );
        }
        if theirs.group_names != ours.group_names {
            answer.names = self.group_name_ops().collect();
        }
        answer
    }

    /// What a member's id list has that this device lacks, and whether this
    /// device holds more in the list's range.
    pub fn compare_id_list(&self, now_ms: u64, list: &IdList) -> reconcile::Comparison {
        self.items.compare(now_ms, list)
    }

    /// This device's own lists over the range of `list`, to send back.
    pub fn id_lists_over(&self, now_ms: u64, list: &IdList, max_entries: usize) -> Vec<IdList> {
        self.items
            .id_lists(now_ms, list.bucket, list.after, list.to, false, max_entries)
    }

    /// Whether this device still lacks what `entry` names.
    pub fn lacks(&self, entry: &IdEntry) -> bool {
        self.items.lacks(entry)
    }

    /// The op that brings a member up to date on each id it asked for.
    pub fn ops_for_items(&self, now_ms: u64, item_ids: &[ItemId]) -> Vec<ItemOp> {
        self.items.ops_for(now_ms, item_ids)
    }

    pub(crate) fn receive_reconcile(&mut self, sender_id: DeviceId, message: Reconcile) -> InboundEvent {
        // Nothing to work out with a device removed since.
        if self.is_active_member(&sender_id) && sender_id != self.device_id() {
            self.reconcile_inbox.push((sender_id, message));
        }
        InboundEvent::Reconcile
    }

    pub fn apply_catchup_response(
        &mut self,
        responder_x25519_public: &[u8; 32],
        response: &EpochCatchupResponse,
    ) -> Result<(), RotationError> {
        // Several peers may answer, and a late answer can trail a rotation.
        if !self.is_newer_epoch(response.epoch) {
            return Ok(());
        }
        let state = crdt_apply_catchup_response(&self.identity, responder_x25519_public, response)?;
        self.set_epoch(state);
        Ok(())
    }
}
