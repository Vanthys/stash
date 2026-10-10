//! Replicated item log: LWW on `modified_at` (HLC) per item, with one-way
//! tombstones. Every add mints a fresh `ItemId`, so there is no add/remove
//! race on one id. A removed id never comes back, whatever a late edit's
//! timestamp. See technical.md section 5.

use std::collections::HashMap;

use stash_schema::{HlcTimestamp, ItemId, ItemOp, StashItem};

/// Time-sortable UUID v7.
pub fn new_item_id() -> ItemId {
    uuid::Uuid::now_v7().into_bytes()
}

#[derive(Debug, Default)]
pub struct ItemLog {
    active: HashMap<ItemId, StashItem>,
    /// Tombstone HLC per id, kept so `compact_tombstones` can age them out.
    tombstones: HashMap<ItemId, HlcTimestamp>,
}

impl ItemLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Idempotent.
    pub fn apply(&mut self, op: ItemOp) {
        match op {
            ItemOp::Add(item) => self.apply_add(item),
            ItemOp::Remove {
                item_id,
                tombstone_at,
            } => self.apply_remove(item_id, tombstone_at),
        }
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
            // LWW on modified_at, tiebreak on (created_at, item_id) so all replicas pick the same winner.
            Some(current) => {
                if (item.modified_at, item.created_at, item.item_id)
                    > (current.modified_at, current.created_at, current.item_id)
                {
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
            content_type: "text/plain".to_string(),
            inline_payload: text.as_bytes().to_vec(),
            attachment: None,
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

        assert_eq!(log.get(&id).unwrap().inline_payload, b"hello");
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
        assert_eq!(in_order.get(&id).unwrap().inline_payload, b"v2");

        let mut out_of_order = ItemLog::new();
        out_of_order.apply(ItemOp::Add(late_edit));
        out_of_order.apply(ItemOp::Add(early_edit));
        assert_eq!(out_of_order.get(&id).unwrap().inline_payload, b"v2");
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
