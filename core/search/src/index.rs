//! The inverted index and query evaluation.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Bound;

use stash_schema::{HlcTimestamp, ItemId, StashItem};

use crate::query::{DateBucket, Group, GroupBy, GroupKey, Query, SortOrder};
use crate::{classify, tokenize, ItemKind};

/// What a query needs to know about one item without going back to the
/// `ItemLog`.
#[derive(Debug, Clone)]
struct Doc {
    kind: ItemKind,
    created_at: HlcTimestamp,
    modified_at: HlcTimestamp,
    created_ms: u64,
    modified_ms: u64,
    /// Deduplicated — kept so `remove` only touches this item's own postings.
    terms: Vec<String>,
}

/// Term → items containing it, plus per-item metadata. A `BTreeMap` rather
/// than a hash map so a prefix is a contiguous range scan (search-as-you-type).
#[derive(Debug, Default)]
pub struct SearchIndex {
    postings: BTreeMap<String, HashSet<ItemId>>,
    docs: HashMap<ItemId, Doc>,
}

impl SearchIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the whole index with `items` — for engine startup, after the
    /// item log has been replayed.
    pub fn rebuild<'a>(&mut self, items: impl IntoIterator<Item = &'a StashItem>) {
        self.postings.clear();
        self.docs.clear();
        for item in items {
            self.upsert(item);
        }
    }

    /// Indexes `item`, replacing whatever was indexed for its id before.
    pub fn upsert(&mut self, item: &StashItem) {
        self.remove(&item.item_id);
        let mut terms = tokenize(&indexed_text(item));
        terms.sort_unstable();
        terms.dedup();
        for term in &terms {
            self.postings.entry(term.clone()).or_default().insert(item.item_id);
        }
        self.docs.insert(
            item.item_id,
            Doc {
                kind: classify(item),
                created_at: item.created_at,
                modified_at: item.modified_at,
                created_ms: physical_ms(item.created_at),
                modified_ms: physical_ms(item.modified_at),
                terms,
            },
        );
    }

    /// Drops `item_id` from the index; a no-op if it isn't there.
    pub fn remove(&mut self, item_id: &ItemId) {
        let Some(doc) = self.docs.remove(item_id) else {
            return;
        };
        for term in doc.terms {
            if let Some(ids) = self.postings.get_mut(&term) {
                ids.remove(item_id);
                if ids.is_empty() {
                    self.postings.remove(&term);
                }
            }
        }
    }

    pub fn len(&self) -> usize {
        self.docs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    /// Evaluates `query` into display-ordered groups of item ids.
    pub fn query(&self, query: &Query) -> Vec<Group> {
        let mut terms = tokenize(&query.text);
        terms.sort_unstable();
        terms.dedup();
        let scores = self.text_scores(&terms);

        let mut hits: Vec<(ItemId, &Doc, u32)> = self
            .docs
            .iter()
            .filter_map(|(id, doc)| match &scores {
                None => Some((*id, doc, 0)),
                Some(scores) => scores.get(id).map(|&score| (*id, doc, score)),
            })
            .filter(|(id, doc, _)| {
                (query.kinds.is_empty() || query.kinds.contains(&doc.kind))
                    && query.created_after_ms.is_none_or(|after| doc.created_ms >= after)
                    && query.created_before_ms.is_none_or(|before| doc.created_ms < before)
                    && query.only.as_ref().is_none_or(|only| only.contains(id))
            })
            .collect();

        let sort = match query.sort {
            SortOrder::Relevance if terms.is_empty() => SortOrder::CreatedDesc,
            sort => sort,
        };
        // Raw HLCs, not the unpacked ms, so ties only happen on the same
        // clock tick; the id breaks any that remain, keeping order stable.
        match sort {
            SortOrder::CreatedDesc => hits.sort_by_key(|(id, d, _)| Reverse((d.created_at, *id))),
            SortOrder::CreatedAsc => hits.sort_by_key(|(id, d, _)| (d.created_at, *id)),
            SortOrder::ModifiedDesc => hits.sort_by_key(|(id, d, _)| Reverse((d.modified_at, *id))),
            SortOrder::Relevance => hits.sort_by_key(|(id, d, score)| Reverse((*score, d.modified_at, *id))),
        }

        match query.group_by {
            GroupBy::None => {
                if hits.is_empty() {
                    return Vec::new();
                }
                vec![Group {
                    key: GroupKey::All,
                    items: hits.into_iter().map(|(id, _, _)| id).collect(),
                }]
            }
            GroupBy::Kind => bucket(&hits, ItemKind::ALL.map(GroupKey::Kind), |d| GroupKey::Kind(d.kind)),
            GroupBy::Date => {
                let by_modified = sort == SortOrder::ModifiedDesc;
                let mut order = DateBucket::ALL.map(GroupKey::Date);
                if sort == SortOrder::CreatedAsc {
                    order.reverse();
                }
                bucket(&hits, order, |d| {
                    let ms = if by_modified { d.modified_ms } else { d.created_ms };
                    GroupKey::Date(DateBucket::of(ms, query.now_ms, query.utc_offset_ms))
                })
            }
        }
    }

    /// `None` when there are no terms (nothing to filter by). Otherwise the
    /// items matching *every* term, each scored 2 per exact term hit and 1
    /// per prefix-only hit.
    fn text_scores(&self, terms: &[String]) -> Option<HashMap<ItemId, u32>> {
        let (first, rest) = terms.split_first()?;
        let mut scores = self.term_scores(first);
        for term in rest {
            if scores.is_empty() {
                break;
            }
            let next = self.term_scores(term);
            scores.retain(|id, score| match next.get(id) {
                Some(s) => {
                    *score += s;
                    true
                }
                None => false,
            });
        }
        Some(scores)
    }

    fn term_scores(&self, term: &str) -> HashMap<ItemId, u32> {
        let mut scores: HashMap<ItemId, u32> = HashMap::new();
        let matching = self
            .postings
            .range::<str, _>((Bound::Included(term), Bound::Unbounded))
            .take_while(|(key, _)| key.starts_with(term));
        for (key, ids) in matching {
            let weight = if key == term { 2 } else { 1 };
            for id in ids {
                let score = scores.entry(*id).or_default();
                *score = (*score).max(weight);
            }
        }
        scores
    }
}

/// Splits already-sorted `hits` into groups, in `order`, skipping empty ones.
fn bucket<const N: usize>(
    hits: &[(ItemId, &Doc, u32)],
    order: [GroupKey; N],
    key_of: impl Fn(&Doc) -> GroupKey,
) -> Vec<Group> {
    let mut groups: Vec<Group> = order.into_iter().map(|key| Group { key, items: Vec::new() }).collect();
    for (id, doc, _) in hits {
        let key = key_of(doc);
        if let Some(group) = groups.iter_mut().find(|g| g.key == key) {
            group.items.push(*id);
        }
    }
    groups.retain(|g| !g.items.is_empty());
    groups
}

/// The searchable text of an item: a note's or link's own text, or an
/// attachment's file name and MIME type. Attachment *contents* (PDF text,
/// ...) aren't indexed — the blob may not even be on this device yet.
fn indexed_text(item: &StashItem) -> String {
    match &item.attachment {
        Some(attachment) => format!("{} {}", item.content_type, attachment.mime_type),
        None if item.content_type.starts_with("text/") => String::from_utf8_lossy(&item.inline_payload).into_owned(),
        None => String::new(),
    }
}

fn physical_ms(hlc: HlcTimestamp) -> u64 {
    stash_crdt::hlc::unpack(hlc).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use stash_crdt::hlc::pack;
    use stash_schema::AttachmentRef;

    const DAY: u64 = 24 * 60 * 60 * 1000;
    // 2026-10-10T12:00:00Z
    const NOW: u64 = 1_791_633_600_000;

    fn note(id: u8, created_ms: u64, text: &str) -> StashItem {
        StashItem {
            item_id: [id; 16],
            created_at: pack(created_ms, 0, 0),
            modified_at: pack(created_ms, 0, 0),
            content_type: "text/plain".into(),
            inline_payload: text.as_bytes().to_vec(),
            attachment: None,
        }
    }

    fn link(id: u8, created_ms: u64, url: &str) -> StashItem {
        StashItem {
            content_type: "text/uri-list".into(),
            ..note(id, created_ms, url)
        }
    }

    fn file(id: u8, created_ms: u64, name: &str, mime: &str) -> StashItem {
        StashItem {
            content_type: name.into(),
            inline_payload: Vec::new(),
            attachment: Some(AttachmentRef {
                blob_id: [0; 32],
                size_bytes: 0,
                blob_key: [0; 32],
                mime_type: mime.into(),
            }),
            ..note(id, created_ms, "")
        }
    }

    fn index(items: &[StashItem]) -> SearchIndex {
        let mut index = SearchIndex::new();
        index.rebuild(items);
        index
    }

    fn query(text: &str) -> Query {
        Query {
            text: text.into(),
            now_ms: NOW,
            ..Query::default()
        }
    }

    /// The ids of a single-group (or empty) result, flattened.
    fn ids(groups: &[Group]) -> Vec<u8> {
        groups.iter().flat_map(|g| g.items.iter().map(|id| id[0])).collect()
    }

    fn sample() -> SearchIndex {
        index(&[
            note(1, NOW - 3 * DAY, "Meeting notes: **Rust** sync design"),
            note(2, NOW - 2 * DAY, "Groceries: milk, café beans"),
            link(3, NOW - DAY, "https://docs.rs/tokio/latest"),
            file(4, NOW, "Quarterly Report.pdf", "application/pdf"),
            file(5, NOW - 20 * DAY, "holiday.png", "image/png"),
        ])
    }

    #[test]
    fn empty_query_returns_everything_newest_first() {
        assert_eq!(ids(&sample().query(&query(""))), [4, 3, 2, 1, 5]);
    }

    #[test]
    fn matches_prefixes_of_every_term() {
        let index = sample();
        assert_eq!(ids(&index.query(&query("meet"))), [1]);
        assert_eq!(ids(&index.query(&query("rust sync"))), [1]);
        assert_eq!(ids(&index.query(&query("rust milk"))), Vec::<u8>::new());
        assert_eq!(ids(&index.query(&query("CAFE"))), [2]);
        assert_eq!(ids(&index.query(&query("tokio"))), [3]);
        assert_eq!(ids(&index.query(&query("report"))), [4]);
        assert_eq!(ids(&index.query(&query("png"))), [5]);
        assert_eq!(ids(&index.query(&query("nothing"))), Vec::<u8>::new());
    }

    #[test]
    fn relevance_prefers_exact_over_prefix_hits() {
        let index = index(&[note(1, NOW, "rusty nail"), note(2, NOW - DAY, "rust book")]);
        let q = Query {
            sort: SortOrder::Relevance,
            ..query("rust")
        };
        assert_eq!(ids(&index.query(&q)), [2, 1]);
        // Newest first without relevance.
        assert_eq!(ids(&index.query(&query("rust"))), [1, 2]);
    }

    #[test]
    fn filters_by_kind_and_date_range() {
        let index = sample();
        let q = Query {
            kinds: vec![ItemKind::Text, ItemKind::Pdf],
            ..query("")
        };
        assert_eq!(ids(&index.query(&q)), [4, 2, 1]);
        let q = Query {
            created_after_ms: Some(NOW - 2 * DAY),
            created_before_ms: Some(NOW),
            ..query("")
        };
        assert_eq!(ids(&index.query(&q)), [3, 2]);
        let q = Query {
            only: Some(HashSet::from([[5; 16], [1; 16]])),
            ..query("")
        };
        assert_eq!(ids(&index.query(&q)), [1, 5]);
    }

    #[test]
    fn sorts_ascending_and_by_modified() {
        let mut index = sample();
        assert_eq!(
            ids(&index.query(&Query { sort: SortOrder::CreatedAsc, ..query("") })),
            [5, 1, 2, 3, 4]
        );
        let mut edited = note(1, NOW - 3 * DAY, "Meeting notes");
        edited.modified_at = pack(NOW + 1000, 0, 0);
        index.upsert(&edited);
        assert_eq!(
            ids(&index.query(&Query { sort: SortOrder::ModifiedDesc, ..query("") })),
            [1, 4, 3, 2, 5]
        );
    }

    #[test]
    fn groups_by_kind_in_fixed_order() {
        let groups = sample().query(&Query {
            group_by: GroupBy::Kind,
            ..query("")
        });
        let keys: Vec<_> = groups.iter().map(|g| g.key).collect();
        assert_eq!(
            keys,
            [
                GroupKey::Kind(ItemKind::Text),
                GroupKey::Kind(ItemKind::Link),
                GroupKey::Kind(ItemKind::Image),
                GroupKey::Kind(ItemKind::Pdf),
            ]
        );
        assert_eq!(groups[0].items, [[2; 16], [1; 16]]);
    }

    #[test]
    fn groups_by_date_bucket() {
        let groups = sample().query(&Query {
            group_by: GroupBy::Date,
            ..query("")
        });
        let summary: Vec<_> = groups.iter().map(|g| (g.key.id(), g.items.len())).collect();
        assert_eq!(
            summary,
            [("date:today", 1), ("date:yesterday", 1), ("date:past_week", 2), ("date:older", 1)]
        );
    }

    #[test]
    fn upsert_replaces_old_terms_and_remove_purges() {
        let mut index = sample();
        index.upsert(&note(1, NOW - 3 * DAY, "completely different"));
        assert!(ids(&index.query(&query("meeting"))).is_empty());
        assert_eq!(ids(&index.query(&query("different"))), [1]);

        index.remove(&[1; 16]);
        assert!(ids(&index.query(&query("different"))).is_empty());
        assert_eq!(index.len(), 4);
        // No orphaned postings left behind.
        assert!(!index.postings.contains_key("different"));
        index.remove(&[1; 16]);
    }

    #[test]
    fn incremental_updates_match_a_rebuild() {
        let mut incremental = SearchIndex::new();
        incremental.upsert(&note(1, NOW, "first draft"));
        incremental.upsert(&note(2, NOW, "second"));
        incremental.upsert(&note(1, NOW, "final version"));
        incremental.remove(&[2; 16]);

        let rebuilt = index(&[note(1, NOW, "final version")]);
        assert_eq!(incremental.postings, rebuilt.postings);
        assert_eq!(incremental.docs.keys().collect::<Vec<_>>(), rebuilt.docs.keys().collect::<Vec<_>>());
    }
}
