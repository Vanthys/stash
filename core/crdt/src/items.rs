//! Replicated item log: LWW on `modified_at` (HLC) per item, with one-way
//! tombstones. Every add mints a fresh `ItemId`, so there is no add/remove
//! race on one id. A removed id never comes back, whatever a late edit's
//! timestamp. Group names are a second LWW map, keyed by group id.
//! See technical.md section 5.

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
}

impl ItemLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Idempotent.
    pub fn apply(&mut self, op: ItemOp) {
        match op {
            ItemOp::Add(item) => self.apply_add(item),
            ItemOp::Remove { item_id, tombstone_at } => self.apply_remove(item_id, tombstone_at),
            ItemOp::NameGroup {
                group_id,
                name,
                named_at,
            } => self.apply_name_group(group_id, name, named_at),
        }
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
            // LWW on modified_at. Two edits can carry the same one, so the
            // encoded item breaks the tie and all replicas pick the same winner.
            Some(current) => {
                let newer = match item.modified_at.cmp(&current.modified_at) {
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
