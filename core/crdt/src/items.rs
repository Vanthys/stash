//! Replicated item log: LWW on `modified_at` (HLC) per item, with one-way
//! tombstones. Every add mints a fresh `ItemId`, so there is no add/remove
//! race on one id. A removed id never comes back, whatever a late edit's
//! timestamp. Group names are a second LWW map, keyed by group id.
//!
//! A version a member got while its `modified_at` was far ahead of the
//! member's clock is retimed (`ItemOp::Retime`): it counts as the earliest
//! time any member gave it, so a device with a far-future clock can't win
//! every later edit. See technical.md section 5.

use std::cmp::Ordering;
use std::collections::HashMap;

use stash_schema::{GroupId, HlcTimestamp, ItemId, ItemOp, StashItem, wire};

/// Time-sortable UUID v7.
pub fn new_item_id() -> ItemId {
    uuid::Uuid::now_v7().into_bytes()
}

#[derive(Debug, Default)]
pub struct ItemLog {
    pub(crate) active: HashMap<ItemId, StashItem>,
    /// Tombstone HLC per id, kept so `compact_tombstones` can age them out.
    pub(crate) tombstones: HashMap<ItemId, HlcTimestamp>,
    /// Latest name per group, with when it was set.
    pub(crate) group_names: HashMap<GroupId, (String, HlcTimestamp)>,
    /// The earliest time a member gave each version, by item and the
    /// version's own `modified_at`.
    pub(crate) retimes: HashMap<(ItemId, HlcTimestamp), HlcTimestamp>,
}

/// What `apply` changed.
#[derive(Debug, PartialEq, Eq)]
pub enum Applied {
    Done,
    /// A retime made the current version of this item older: some version it
    /// once beat may win now. Pass every version held to `reconsider`.
    Reconsider(ItemId),
}

impl ItemLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Idempotent. Apply retimes before the versions they name where possible,
    /// as replaying a stored log does, so a version doesn't win on its own
    /// time first.
    pub fn apply(&mut self, op: ItemOp) -> Applied {
        match op {
            ItemOp::Add(item) => self.apply_add(item),
            ItemOp::Remove { item_id, tombstone_at } => self.apply_remove(item_id, tombstone_at),
            ItemOp::NameGroup {
                group_id,
                name,
                named_at,
            } => self.apply_name_group(group_id, name, named_at),
            ItemOp::Retime { item_id, of, at } => return self.apply_retime(item_id, of, at),
        }
        Applied::Done
    }

    fn apply_retime(&mut self, item_id: ItemId, of: HlcTimestamp, at: HlcTimestamp) -> Applied {
        let key = (item_id, of);
        if self.retimes.get(&key).is_some_and(|earliest| *earliest <= at) {
            return Applied::Done;
        }
        self.retimes.insert(key, at);
        match self.active.get(&item_id) {
            Some(current) if current.modified_at == of && at < of => Applied::Reconsider(item_id),
            _ => Applied::Done,
        }
    }

    /// When the version of `item_id` stamped `modified_at` counts as made: its
    /// own time, or the earliest retime of it.
    pub fn effective_time(&self, item_id: &ItemId, modified_at: HlcTimestamp) -> HlcTimestamp {
        self.retimes
            .get(&(*item_id, modified_at))
            .map_or(modified_at, |at| (*at).min(modified_at))
    }

    /// Picks `item_id`'s version again from `versions`, every one this device
    /// holds, after `apply` returned `Applied::Reconsider`.
    pub fn reconsider(&mut self, item_id: &ItemId, versions: impl IntoIterator<Item = StashItem>) {
        let Some(current) = self.active.remove(item_id) else {
            return;
        };
        self.apply_add(current);
        for version in versions.into_iter().filter(|version| version.item_id == *item_id) {
            self.apply_add(version);
        }
    }

    /// The retimes to send along with `item_id`: of versions stamped later
    /// than the current one counts as made, which without them would beat it.
    /// Usually none, and one per far-future version.
    pub fn retime_ops_for(&self, item_id: ItemId) -> impl Iterator<Item = ItemOp> + '_ {
        let current = self
            .active
            .get(&item_id)
            .map(|item| self.effective_time(&item_id, item.modified_at));
        self.retimes
            .iter()
            .filter(move |((id, of), _)| *id == item_id && current.is_some_and(|current| *of > current))
            .map(|((item_id, of), at)| ItemOp::Retime {
                item_id: *item_id,
                of: *of,
                at: *at,
            })
    }

    /// Every retime, for a device catching up.
    pub fn retime_ops(&self) -> impl Iterator<Item = ItemOp> + '_ {
        self.retimes.iter().map(|((item_id, of), at)| ItemOp::Retime {
            item_id: *item_id,
            of: *of,
            at: *at,
        })
    }

    /// LWW on `named_at`, tiebreak on the name so all replicas pick the same winner.
    fn apply_name_group(&mut self, group_id: GroupId, name: String, named_at: HlcTimestamp) {
        let newer = self
            .group_names
            .get(&group_id)
            .is_none_or(|(current, current_at)| (named_at, &name) > (*current_at, current));
        if newer {
            self.group_names.insert(group_id, (name, named_at));
        }
    }

    /// `None` if the group was never named or its name was cleared.
    pub fn group_name(&self, group_id: &GroupId) -> Option<&str> {
        self.group_names
            .get(group_id)
            .map(|(name, _)| name.as_str())
            .filter(|name| !name.is_empty())
    }

    /// Every group name as its op, for resending to other devices.
    pub fn group_name_ops(&self) -> impl Iterator<Item = ItemOp> + '_ {
        self.group_names
            .iter()
            .map(|(group_id, (name, named_at))| ItemOp::NameGroup {
                group_id: *group_id,
                name: name.clone(),
                named_at: *named_at,
            })
    }

    /// Every kept tombstone as its op, for a device that missed the removals.
    pub fn remove_ops(&self) -> impl Iterator<Item = ItemOp> + '_ {
        self.tombstones.iter().map(|(item_id, tombstone_at)| ItemOp::Remove {
            item_id: *item_id,
            tombstone_at: *tombstone_at,
        })
    }

    fn apply_add(&mut self, item: StashItem) {
        // Tombstones always win, regardless of timestamp.
        if self.tombstones.contains_key(&item.item_id) {
            return;
        }
        match self.active.get(&item.item_id) {
            None => {
                self.active.insert(item.item_id, item);
            }
            // LWW on when each counts as made, see `effective_time`. Two edits
            // can carry the same time, so the encoded item breaks the tie and
            // all replicas pick the same winner.
            Some(current) => {
                let ours = self.effective_time(&current.item_id, current.modified_at);
                let theirs = self.effective_time(&item.item_id, item.modified_at);
                let newer = match theirs.cmp(&ours) {
                    Ordering::Greater => true,
                    Ordering::Less => false,
                    Ordering::Equal => item != *current && wire::encode(&item).ok() > wire::encode(current).ok(),
                };
                if newer {
                    self.active.insert(item.item_id, item);
                }
            }
        }
    }

    fn apply_remove(&mut self, item_id: ItemId, tombstone_at: HlcTimestamp) {
        self.active.remove(&item_id);
        self.tombstones
            .entry(item_id)
            .and_modify(|existing| *existing = (*existing).max(tombstone_at))
            .or_insert(tombstone_at);
    }

    pub fn get(&self, item_id: &ItemId) -> Option<&StashItem> {
        self.active.get(item_id)
    }

    pub fn is_removed(&self, item_id: &ItemId) -> bool {
        self.tombstones.contains_key(item_id)
    }

    pub fn active_items(&self) -> impl Iterator<Item = &StashItem> {
        self.active.values()
    }

    pub fn len(&self) -> usize {
        self.active.len()
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    /// Drops tombstones older than `window_ms`. Safe as long as every replica
    /// applies the `Remove` before its own compaction, since ids are never reused.
    pub fn compact_tombstones(&mut self, now_ms: u64, window_ms: u64) {
        self.tombstones.retain(|_, tombstone_at| {
            let (physical_ms, _, _) = crate::hlc::unpack(*tombstone_at);
            now_ms.saturating_sub(physical_ms) < window_ms
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hlc::HlcClock;

    fn item(item_id: ItemId, created_at: HlcTimestamp, modified_at: HlcTimestamp, text: &str) -> StashItem {
        StashItem {
            item_id,
            created_at,
            modified_at,
            text: text.to_string(),
            attachments: Vec::new(),
            group_id: None,
            expires_at: None,
        }
    }

    /// Applies `ops` in order, reconsidering from every version seen so far
    /// when a retime asks for it, as the engine does from its store.
    fn apply_all(log: &mut ItemLog, ops: &[ItemOp]) {
        let mut seen = Vec::new();
        for op in ops {
            if let ItemOp::Add(item) = op {
                seen.push(item.clone());
            }
            if let Applied::Reconsider(item_id) = log.apply(op.clone()) {
                log.reconsider(&item_id, seen.clone());
            }
        }
    }

    /// A version from a far-future clock, retimed by a member, loses to an
    /// edit made after the retime, in whatever order the three arrive.
    #[test]
    fn a_retimed_version_loses_to_a_later_edit_in_any_order() {
        let id = [7u8; 16];
        let future = ItemOp::Add(item(id, 1, 1_000_000, "from the future"));
        let retime = ItemOp::Retime {
            item_id: id,
            of: 1_000_000,
            at: 100,
        };
        let later = ItemOp::Add(item(id, 1, 200, "later"));
        let orders = [
            [&future, &retime, &later],
            [&future, &later, &retime],
            [&retime, &future, &later],
            [&retime, &later, &future],
            [&later, &future, &retime],
            [&later, &retime, &future],
        ];
        for order in orders {
            let mut log = ItemLog::new();
            apply_all(&mut log, &order.map(Clone::clone));
            assert_eq!(log.get(&id).unwrap().text, "later", "{order:?}");
        }
    }

    #[test]
    fn a_version_counts_as_its_earliest_retime() {
        let id = [8u8; 16];
        let mut log = ItemLog::new();
        for at in [150, 100, 120] {
            log.apply(ItemOp::Retime {
                item_id: id,
                of: 1_000_000,
                at,
            });
        }
        assert_eq!(log.effective_time(&id, 1_000_000), 100);
        assert_eq!(log.effective_time(&id, 999), 999, "only the version it names");
    }

    #[test]
    fn a_retime_of_a_version_that_already_lost_changes_nothing() {
        let id = [9u8; 16];
        let mut log = ItemLog::new();
        log.apply(ItemOp::Add(item(id, 1, 50, "old")));
        log.apply(ItemOp::Add(item(id, 1, 200, "current")));
        let applied = log.apply(ItemOp::Retime {
            item_id: id,
            of: 50,
            at: 10,
        });
        assert_eq!(applied, Applied::Done);
        assert_eq!(log.get(&id).unwrap().text, "current");
    }

    #[test]
    fn new_item_id_is_fresh_each_time() {
        assert_ne!(new_item_id(), new_item_id());
    }

    #[test]
    fn add_then_get() {
        let mut clock = HlcClock::new(&[1u8; 32]);
        let ts = clock.next(1_000);
        let id = [1u8; 16];

        let mut log = ItemLog::new();
        log.apply(ItemOp::Add(item(id, ts, ts, "hello")));

        assert_eq!(log.get(&id).unwrap().text, "hello");
        assert_eq!(log.len(), 1);
    }

    #[test]
    fn later_edit_wins_over_earlier_one_regardless_of_arrival_order() {
        let mut clock = HlcClock::new(&[1u8; 32]);
        let id = [2u8; 16];
        let created = clock.next(1_000);
        let early_edit = item(id, created, created, "v1");
        let late_edit = item(id, created, clock.next(2_000), "v2");

        let mut in_order = ItemLog::new();
        in_order.apply(ItemOp::Add(early_edit.clone()));
        in_order.apply(ItemOp::Add(late_edit.clone()));
        assert_eq!(in_order.get(&id).unwrap().text, "v2");

        let mut out_of_order = ItemLog::new();
        out_of_order.apply(ItemOp::Add(late_edit));
        out_of_order.apply(ItemOp::Add(early_edit));
        assert_eq!(out_of_order.get(&id).unwrap().text, "v2");
    }

    #[test]
    fn two_edits_with_the_same_timestamp_converge() {
        let id = [6u8; 16];
        let (one, two) = (item(id, 1, 5, "one"), item(id, 1, 5, "two"));

        let mut first = ItemLog::new();
        first.apply(ItemOp::Add(one.clone()));
        first.apply(ItemOp::Add(two.clone()));
        let mut second = ItemLog::new();
        second.apply(ItemOp::Add(two));
        second.apply(ItemOp::Add(one));

        assert_eq!(first.get(&id), second.get(&id));
    }

    #[test]
    fn remove_is_permanent_even_against_a_later_edit() {
        let mut clock = HlcClock::new(&[1u8; 32]);
        let id = [3u8; 16];
        let created = clock.next(1_000);
        let remove_at = clock.next(2_000);
        let late_edit = item(id, created, clock.next(3_000), "resurrected?");

        let mut log = ItemLog::new();
        log.apply(ItemOp::Add(item(id, created, created, "v1")));
        log.apply(ItemOp::Remove {
            item_id: id,
            tombstone_at: remove_at,
        });
        log.apply(ItemOp::Add(late_edit));

        assert!(log.get(&id).is_none());
        assert!(log.is_removed(&id));
    }

    #[test]
    fn replaying_the_same_op_twice_is_a_no_op() {
        let mut clock = HlcClock::new(&[1u8; 32]);
        let id = [4u8; 16];
        let ts = clock.next(1_000);
        let add = item(id, ts, ts, "hello");

        let mut log = ItemLog::new();
        log.apply(ItemOp::Add(add.clone()));
        log.apply(ItemOp::Add(add));
        assert_eq!(log.len(), 1);
    }

    #[test]
    fn latest_group_name_wins_regardless_of_arrival_order() {
        let mut clock = HlcClock::new(&[1u8; 32]);
        let group = [7u8; 16];
        let first = ItemOp::NameGroup {
            group_id: group,
            name: "Trip".to_string(),
            named_at: clock.next(1_000),
        };
        let second = ItemOp::NameGroup {
            group_id: group,
            name: "Japan trip".to_string(),
            named_at: clock.next(2_000),
        };

        for order in [[first.clone(), second.clone()], [second.clone(), first.clone()]] {
            let mut log = ItemLog::new();
            for op in order {
                log.apply(op);
            }
            assert_eq!(log.group_name(&group), Some("Japan trip"));
        }

        let mut log = ItemLog::new();
        log.apply(second);
        log.apply(ItemOp::NameGroup {
            group_id: group,
            name: String::new(),
            named_at: clock.next(3_000),
        });
        assert_eq!(log.group_name(&group), None, "an empty name clears it");
        assert_eq!(log.group_name_ops().count(), 1, "the clear is still resent");
    }

    #[test]
    fn tombstone_compaction_only_forgets_after_the_window() {
        let mut clock = HlcClock::new(&[1u8; 32]);
        let id = [5u8; 16];
        let created = clock.next(1_000);

        let mut log = ItemLog::new();
        log.apply(ItemOp::Add(item(id, created, created, "v1")));
        log.apply(ItemOp::Remove {
            item_id: id,
            tombstone_at: clock.next(2_000),
        });

        log.compact_tombstones(10_000, 30 * 24 * 60 * 60 * 1000); // well within 30 days
        assert!(log.is_removed(&id), "tombstone should not be forgotten yet");

        log.compact_tombstones(40 * 24 * 60 * 60 * 1000, 30 * 24 * 60 * 60 * 1000); // 40 days later
        assert!(!log.is_removed(&id), "tombstone should be forgotten after the window");
        assert!(log.get(&id).is_none());
    }
}
