//! Lets two devices find out what one holds and the other lacks without
//! sending everything: a `Digest` of hashes per bucket, then the id lists of
//! the buckets that differ. See technical.md section 6.
//!
//! An item's bucket is the 30 days its id was made in (ids are UUID v7), so
//! old buckets stop changing and a digest stays small.

use std::collections::BTreeMap;

use stash_crypto::hmac_sha256;
use stash_schema::{IdEntry, IdList, ItemId, ItemOp, MembershipOp, wire};

use crate::items::ItemLog;

const BUCKET_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// The 30 days `item_id` was made in, from its UUID v7 timestamp.
pub fn bucket_of(item_id: &ItemId) -> u32 {
    let mut ms = [0u8; 8];
    ms[2..].copy_from_slice(&item_id[..6]);
    u32::try_from(u64::from_be_bytes(ms) / BUCKET_MS).unwrap_or(u32::MAX)
}

fn hash(domain: &[u8], data: &[u8]) -> [u8; 32] {
    hmac_sha256(domain, data)
}

/// Order doesn't matter: devices apply the same ops in different orders.
pub fn membership_hash(history: &[MembershipOp]) -> [u8; 32] {
    let mut ops: Vec<Vec<u8>> = history.iter().filter_map(|op| wire::encode(op).ok()).collect();
    ops.sort();
    ops.dedup();
    hash(b"stash-digest-membership", &stash_schema::framing::encode_frames(&ops))
}

/// What `compare` found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Comparison {
    /// What the list has that this log lacks or has an older version of.
    pub wanted: Vec<IdEntry>,
    /// This log holds something in the list's range that the list lacks.
    pub has_more: bool,
    /// Items the list holds at a version this log knows was retimed, while
    /// this log holds another: send them `ops_for` these, which carries the
    /// retimes, or they keep a version that should have lost.
    pub outdated: Vec<ItemId>,
}

impl ItemLog {
    /// Every item and tombstone as an entry, by bucket, sorted by id. Expired
    /// items are left out: each device drops those on its own clock.
    fn entries(&self, now_ms: u64) -> BTreeMap<u32, Vec<IdEntry>> {
        let active = self
            .active
            .values()
            .filter(|item| !item.is_expired(now_ms))
            .map(|item| IdEntry {
                item_id: item.item_id,
                modified_at: Some(item.modified_at),
            });
        let removed = self.tombstones.keys().map(|item_id| IdEntry {
            item_id: *item_id,
            modified_at: None,
        });
        let mut buckets: BTreeMap<u32, Vec<IdEntry>> = BTreeMap::new();
        for entry in active.chain(removed) {
            buckets.entry(bucket_of(&entry.item_id)).or_default().push(entry);
        }
        for entries in buckets.values_mut() {
            entries.sort_by_key(|entry| entry.item_id);
        }
        buckets
    }

    /// A hash per bucket that holds anything, in bucket order. Two logs with
    /// the same items at the same versions and the same removals agree.
    pub fn bucket_hashes(&self, now_ms: u64) -> Vec<(u32, [u8; 32])> {
        self.entries(now_ms)
            .into_iter()
            .map(|(bucket, entries)| {
                let mut data = Vec::with_capacity(entries.len() * 25);
                for entry in &entries {
                    data.extend_from_slice(&entry.item_id);
                    // A tombstone's time isn't compared: only that it's there.
                    data.push(u8::from(entry.modified_at.is_some()));
                    data.extend_from_slice(&entry.modified_at.unwrap_or(0).to_be_bytes());
                }
                (bucket, hash(b"stash-digest-bucket", &data))
            })
            .collect()
    }

    pub fn group_names_hash(&self) -> [u8; 32] {
        let mut names: Vec<_> = self.group_names.iter().collect();
        names.sort();
        let mut data = Vec::new();
        for (group_id, (name, named_at)) in names {
            data.extend_from_slice(group_id.as_slice());
            data.extend_from_slice(&named_at.to_be_bytes());
            data.extend_from_slice(&(name.len() as u32).to_be_bytes());
            data.extend_from_slice(name.as_bytes());
        }
        hash(b"stash-digest-group-names", &data)
    }

    /// This log's entries in `bucket` between `after` and `to`, as lists of
    /// at most `max_entries`, which together cover that whole range.
    pub fn id_lists(
        &self,
        now_ms: u64,
        bucket: u32,
        after: Option<ItemId>,
        to: Option<ItemId>,
        answer: bool,
        max_entries: usize,
    ) -> Vec<IdList> {
        let entries: Vec<IdEntry> = self
            .entries(now_ms)
            .remove(&bucket)
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| in_range(&entry.item_id, &after, &to))
            .collect();
        let mut lists = Vec::new();
        let mut after = after;
        let mut chunks = entries.chunks(max_entries.max(1)).peekable();
        loop {
            let chunk = chunks.next().unwrap_or_default();
            let last = chunks.peek().is_none();
            // Every list but the last ends at its last entry.
            let end = if last {
                to
            } else {
                chunk.last().map(|entry| entry.item_id)
            };
            lists.push(IdList {
                bucket,
                after,
                to: end,
                entries: chunk.to_vec(),
                answer,
            });
            if last {
                return lists;
            }
            after = end;
        }
    }

    /// Whether this log lacks `entry`: the item, a newer version of it, or its removal.
    pub fn lacks(&self, entry: &IdEntry) -> bool {
        if self.tombstones.contains_key(&entry.item_id) {
            return false;
        }
        match (entry.modified_at, self.active.get(&entry.item_id)) {
            (None, _) | (Some(_), None) => true,
            (Some(theirs), Some(ours)) => {
                self.effective_time(&entry.item_id, theirs) > self.effective_time(&ours.item_id, ours.modified_at)
            }
        }
    }

    /// Compares another device's list with this log, over the list's range.
    pub fn compare(&self, now_ms: u64, list: &IdList) -> Comparison {
        let ours = self
            .id_lists(now_ms, list.bucket, list.after, list.to, false, usize::MAX)
            .pop()
            .map(|list| list.entries)
            .unwrap_or_default();
        let theirs: BTreeMap<ItemId, Option<u64>> = list
            .entries
            .iter()
            .filter(|entry| bucket_of(&entry.item_id) == list.bucket && in_range(&entry.item_id, &list.after, &list.to))
            .map(|entry| (entry.item_id, entry.modified_at))
            .collect();
        let effective = |item_id: &ItemId, modified_at: u64| self.effective_time(item_id, modified_at);
        let has_more = ours.iter().any(|entry| match theirs.get(&entry.item_id) {
            None => true,
            // They removed it: nothing of ours is news to them.
            Some(None) => false,
            Some(Some(theirs)) => entry
                .modified_at
                .is_none_or(|ours| effective(&entry.item_id, ours) > effective(&entry.item_id, *theirs)),
        });
        let outdated = theirs
            .iter()
            .filter_map(|(item_id, modified_at)| {
                let theirs = (*modified_at)?;
                let ours = self.active.get(item_id)?.modified_at;
                (ours != theirs && effective(item_id, theirs) < theirs).then_some(*item_id)
            })
            .collect();
        let wanted = theirs
            .into_iter()
            .map(|(item_id, modified_at)| IdEntry { item_id, modified_at })
            .filter(|entry| self.lacks(entry))
            .collect();
        Comparison {
            wanted,
            has_more,
            outdated,
        }
    }

    /// The ops that bring another device up to date on each id: the item's
    /// retimes and the item, or its removal. Ids this log doesn't know, and
    /// expired items, are skipped.
    pub fn ops_for(&self, now_ms: u64, item_ids: &[ItemId]) -> Vec<ItemOp> {
        item_ids
            .iter()
            .flat_map(|item_id| {
                if let Some(tombstone_at) = self.tombstones.get(item_id) {
                    return vec![ItemOp::Remove {
                        item_id: *item_id,
                        tombstone_at: *tombstone_at,
                    }];
                }
                match self.active.get(item_id).filter(|item| !item.is_expired(now_ms)) {
                    Some(item) => self
                        .retime_ops_for(*item_id)
                        .chain([ItemOp::Add(item.clone())])
                        .collect(),
                    None => Vec::new(),
                }
            })
            .collect()
    }
}

/// `after` is exclusive and `to` inclusive. `None` is unbounded.
fn in_range(item_id: &ItemId, after: &Option<ItemId>, to: &Option<ItemId>) -> bool {
    after.is_none_or(|after| *item_id > after) && to.is_none_or(|to| *item_id <= to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stash_schema::StashItem;

    const NOW: u64 = 1_800_000_000_000;

    /// An id made at `ms`, told apart by `n`.
    fn id(ms: u64, n: u8) -> ItemId {
        let mut item_id = [n; 16];
        item_id[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
        item_id
    }

    fn add(item_id: ItemId, modified_at: u64) -> ItemOp {
        ItemOp::Add(StashItem {
            item_id,
            created_at: 1,
            modified_at,
            text: format!("v{modified_at}"),
            attachments: Vec::new(),
            group_id: None,
            expires_at: None,
        })
    }

    fn remove(item_id: ItemId) -> ItemOp {
        ItemOp::Remove {
            item_id,
            tombstone_at: 99,
        }
    }

    /// Applies `ops`, reconsidering from every version in `held` (which
    /// they join) when a retime asks for it.
    fn apply_held(log: &mut ItemLog, held: &mut Vec<ItemOp>, ops: Vec<ItemOp>) {
        for op in ops {
            held.push(op.clone());
            if let crate::items::Applied::Reconsider(item_id) = log.apply(op) {
                let versions = held.iter().filter_map(|op| match op {
                    ItemOp::Add(item) => Some(item.clone()),
                    _ => None,
                });
                log.reconsider(&item_id, versions);
            }
        }
    }

    /// `to` sends `from` its lists; `from` answers with what is outdated
    /// there and what `to` asks for.
    fn repair_from(from: &ItemLog, to: &mut ItemLog, to_held: &mut Vec<ItemOp>) {
        let buckets: Vec<u32> = to.bucket_hashes(0).into_iter().map(|(bucket, _)| bucket).collect();
        for bucket in buckets {
            let list = to.id_lists(0, bucket, None, None, true, 100).remove(0);
            let comparison = from.compare(0, &list);
            let mut ops = from.ops_for(0, &comparison.outdated);
            let ours = from.id_lists(0, bucket, None, None, true, 100).remove(0);
            let wanted: Vec<ItemId> = to.compare(0, &ours).wanted.iter().map(|e| e.item_id).collect();
            ops.extend(from.ops_for(0, &wanted));
            apply_held(to, to_held, ops);
        }
    }

    /// Two devices on the same version agree on their digests even when only
    /// one knows its retime. Once a later version makes their picks differ,
    /// the digests differ and repair brings them back together.
    #[test]
    fn a_missed_retime_is_repaired_once_it_changes_the_pick() {
        let id = crate::items::new_item_id();
        let retime = ItemOp::Retime {
            item_id: id,
            of: 1_000_000,
            at: 100,
        };
        let (mut a, mut a_held) = (ItemLog::new(), Vec::new());
        let (mut b, mut b_held) = (ItemLog::new(), Vec::new());
        apply_held(&mut a, &mut a_held, vec![retime, add(id, 1_000_000)]);
        apply_held(&mut b, &mut b_held, vec![add(id, 1_000_000)]);
        assert_eq!(a.bucket_hashes(0), b.bucket_hashes(0));

        apply_held(&mut a, &mut a_held, vec![add(id, 200)]);
        apply_held(&mut b, &mut b_held, vec![add(id, 200)]);
        assert_eq!(a.get(&id).unwrap().modified_at, 200);
        assert_eq!(b.get(&id).unwrap().modified_at, 1_000_000);
        assert_ne!(a.bucket_hashes(0), b.bucket_hashes(0));

        repair_from(&a, &mut b, &mut b_held);
        repair_from(&b, &mut a, &mut a_held);
        assert_eq!(b.get(&id).unwrap().modified_at, 200);
        assert_eq!(a.bucket_hashes(0), b.bucket_hashes(0));
    }

    /// Only retimes of versions that could beat the current one go along.
    #[test]
    fn ops_for_sends_only_the_retimes_that_matter() {
        let id = crate::items::new_item_id();
        let mut log = ItemLog::new();
        for (of, at) in [(1_000_000, 100), (50, 10)] {
            log.apply(ItemOp::Retime { item_id: id, of, at });
        }
        log.apply(add(id, 1_000_000));
        log.apply(add(id, 200));
        let retimed: Vec<u64> = log
            .ops_for(0, &[id])
            .iter()
            .filter_map(|op| match op {
                ItemOp::Retime { of, .. } => Some(*of),
                _ => None,
            })
            .collect();
        assert_eq!(retimed, vec![1_000_000]);
    }

    /// A member still on a version this log retimed is told so: it gets the
    /// retime along with this log's version.
    #[test]
    fn a_member_on_a_retimed_version_is_sent_the_retime() {
        let id = crate::items::new_item_id();
        let mut ours = ItemLog::new();
        ours.apply(ItemOp::Retime {
            item_id: id,
            of: 1_000_000,
            at: 100,
        });
        ours.apply(add(id, 1_000_000));
        ours.apply(add(id, 200));
        // They hold both versions, but no retime, so the far-future one wins.
        let mut held = vec![add(id, 1_000_000), add(id, 200)];
        let mut theirs = ItemLog::new();
        for op in &held {
            theirs.apply(op.clone());
        }
        assert_eq!(theirs.get(&id).unwrap().modified_at, 1_000_000);

        let list = theirs.id_lists(0, bucket_of(&id), None, None, true, 100).remove(0);
        let comparison = ours.compare(0, &list);
        assert!(comparison.wanted.is_empty(), "their version counts as older");
        assert_eq!(comparison.outdated, vec![id]);

        let ops = ours.ops_for(0, &comparison.outdated);
        assert!(matches!(ops[0], ItemOp::Retime { .. }), "the retime comes first");
        for op in ops {
            held.push(op.clone());
            if let crate::items::Applied::Reconsider(item_id) = theirs.apply(op) {
                let versions = held.iter().filter_map(|op| match op {
                    ItemOp::Add(item) => Some(item.clone()),
                    _ => None,
                });
                theirs.reconsider(&item_id, versions);
            }
        }
        assert_eq!(theirs.get(&id).unwrap().modified_at, 200);
        assert_eq!(theirs.bucket_hashes(0), ours.bucket_hashes(0));
    }

    fn log(ops: impl IntoIterator<Item = ItemOp>) -> ItemLog {
        let mut log = ItemLog::new();
        for op in ops {
            log.apply(op);
        }
        log
    }

    /// Runs the exchange one way: `from` sends its lists, `to` asks for what it lacks.
    fn pull(to: &mut ItemLog, from: &ItemLog, max_entries: usize) -> bool {
        let mut has_more = false;
        for (bucket, _) in from.bucket_hashes(NOW) {
            for list in from.id_lists(NOW, bucket, None, None, true, max_entries) {
                let comparison = to.compare(NOW, &list);
                has_more |= comparison.has_more;
                let ids: Vec<ItemId> = comparison.wanted.iter().map(|e| e.item_id).collect();
                for op in from.ops_for(NOW, &ids) {
                    to.apply(op);
                }
            }
        }
        has_more
    }

    #[test]
    fn ids_made_30_days_apart_land_in_different_buckets() {
        assert_eq!(bucket_of(&id(0, 1)), 0);
        assert_eq!(bucket_of(&id(BUCKET_MS - 1, 1)), 0);
        assert_eq!(bucket_of(&id(BUCKET_MS, 1)), 1);
        assert_eq!(bucket_of(&id(NOW, 1)), (NOW / BUCKET_MS) as u32);
    }

    #[test]
    fn equal_logs_hash_the_same_whatever_order_they_were_built_in() {
        let ops = [add(id(1, 1), 5), add(id(2, 2), 6), remove(id(3, 3))];
        let a = log(ops.clone());
        let b = log(ops.into_iter().rev());
        assert_eq!(a.bucket_hashes(NOW), b.bucket_hashes(NOW));
        assert_eq!(a.bucket_hashes(NOW).len(), 1);
    }

    #[test]
    fn a_missing_item_an_edit_and_a_removal_each_change_only_their_bucket() {
        let old = id(1, 1);
        let new = id(BUCKET_MS * 3, 2);
        let base = log([add(old, 5), add(new, 5)]);
        for changed in [
            log([add(old, 5)]),
            log([add(old, 5), add(new, 6)]),
            log([add(old, 5), add(new, 5), remove(new)]),
        ] {
            let (ours, theirs) = (base.bucket_hashes(NOW), changed.bucket_hashes(NOW));
            assert_eq!(ours[0], theirs[0], "the old bucket is untouched");
            assert_ne!(ours.get(1), theirs.get(1));
        }
    }

    #[test]
    fn tombstones_set_at_different_times_still_agree() {
        let a = log([ItemOp::Remove {
            item_id: id(1, 1),
            tombstone_at: 10,
        }]);
        let b = log([ItemOp::Remove {
            item_id: id(1, 1),
            tombstone_at: 20,
        }]);
        assert_eq!(a.bucket_hashes(NOW), b.bucket_hashes(NOW));
    }

    #[test]
    fn an_expired_item_is_in_no_hash_and_no_answer() {
        let ItemOp::Add(mut item) = add(id(1, 1), 5) else {
            unreachable!()
        };
        item.expires_at = Some(NOW - 1);
        let expired = log([ItemOp::Add(item)]);
        assert!(expired.bucket_hashes(NOW).is_empty());
        assert!(expired.ops_for(NOW, &[id(1, 1)]).is_empty());
    }

    #[test]
    fn lists_split_a_bucket_and_still_cover_all_of_it() {
        let ids: Vec<ItemId> = (1..=10).map(|n| id(n, n as u8)).collect();
        let full = log(ids.iter().map(|item_id| add(*item_id, 5)));
        let lists = full.id_lists(NOW, 0, None, None, true, 4);
        assert_eq!(lists.iter().map(|l| l.entries.len()).collect::<Vec<_>>(), [4, 4, 2]);
        assert_eq!((lists[0].after, lists[0].to), (None, Some(ids[3])));
        assert_eq!((lists[1].after, lists[1].to), (Some(ids[3]), Some(ids[7])));
        assert_eq!((lists[2].after, lists[2].to), (Some(ids[7]), None));

        // An empty log still says so, for its whole range.
        let empty = ItemLog::new().id_lists(NOW, 0, None, None, true, 4);
        assert_eq!(empty.len(), 1);
        assert!(empty[0].entries.is_empty());
    }

    #[test]
    fn two_logs_converge_by_exchanging_lists_both_ways() {
        let shared = id(1, 1);
        let edited = id(2, 2);
        let removed = id(3, 3);
        let mut a = log([
            add(shared, 5),
            add(edited, 9),
            add(removed, 5),
            add(id(4, 4), 5),
            add(id(BUCKET_MS, 5), 5),
        ]);
        let mut b = log([
            add(shared, 5),
            add(edited, 5),
            add(removed, 5),
            remove(removed),
            add(id(6, 6), 5),
        ]);
        assert_ne!(a.bucket_hashes(NOW), b.bucket_hashes(NOW));

        // Lists of two entries, so the ranges matter.
        assert!(pull(&mut b, &a, 2), "b has an item and a removal a lacks");
        assert!(!pull(&mut a, &b, 2), "a has nothing left that b lacks");
        assert_eq!(a.bucket_hashes(NOW), b.bucket_hashes(NOW));
        assert_eq!(a.get(&edited).unwrap().modified_at, 9);
        assert_eq!(b.get(&edited).unwrap().modified_at, 9);
        assert!(a.is_removed(&removed));
        assert_eq!(a.len(), 5);
        assert_eq!(b.len(), 5);
    }

    #[test]
    fn a_removal_is_never_asked_to_be_undone() {
        let item_id = id(1, 1);
        let removed = log([add(item_id, 5), remove(item_id)]);
        let stale = log([add(item_id, 9)]);
        let list = &stale.id_lists(NOW, 0, None, None, true, 100)[0];
        let comparison = removed.compare(NOW, list);
        assert!(comparison.wanted.is_empty());
        assert!(comparison.has_more, "the stale device needs the removal");
    }

    #[test]
    fn entries_outside_a_lists_bucket_or_range_are_ignored() {
        let list = IdList {
            bucket: 0,
            after: None,
            to: Some(id(5, 5)),
            entries: vec![
                IdEntry {
                    item_id: id(9, 9),
                    modified_at: Some(5),
                },
                IdEntry {
                    item_id: id(BUCKET_MS, 1),
                    modified_at: Some(5),
                },
            ],
            answer: true,
        };
        assert_eq!(ItemLog::new().compare(NOW, &list), Comparison::default());
    }

    #[test]
    fn membership_hash_ignores_order() {
        let a = stash_crypto::DeviceIdentity::generate();
        let b = stash_crypto::DeviceIdentity::generate();
        let joins = [crate::self_signed_join(&a), crate::self_signed_join(&b)];
        let reversed = [joins[1].clone(), joins[0].clone()];
        assert_eq!(membership_hash(&joins), membership_hash(&reversed));
        assert_ne!(membership_hash(&joins), membership_hash(&joins[..1]));
    }
}
