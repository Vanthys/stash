//! The inverted index and query evaluation.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Bound;

use stash_schema::{GroupId, HlcTimestamp, ItemId, StashItem};

use crate::query::{DateBucket, Group, GroupBy, GroupKey, Query, SortOrder};
use crate::{ItemKind, classify, kinds, tokenize};

#[derive(Debug, Clone)]
struct Doc {
    kind: ItemKind,
    /// What a kind filter matches, see `kinds`.
    kinds: Vec<ItemKind>,
    group_id: Option<GroupId>,
    created_at: HlcTimestamp,
    modified_at: HlcTimestamp,
    created_ms: u64,
    modified_ms: u64,
    /// Kept so `remove` only touches this item's postings.
    terms: Vec<String>,
}

/// Postings are a `BTreeMap` so a prefix lookup is a range scan.
#[derive(Debug, Default)]
pub struct SearchIndex {
    postings: BTreeMap<String, HashSet<ItemId>>,
    docs: HashMap<ItemId, Doc>,
}

impl SearchIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Each item with its group's name, if it has one.
    pub fn rebuild<'a>(&mut self, items: impl IntoIterator<Item = (&'a StashItem, Option<&'a str>)>) {
        self.postings.clear();
        self.docs.clear();
        for (item, group_name) in items {
            self.upsert(item, group_name);
        }
    }

    /// `group_name` makes the item match its group's name. Call again for
    /// every member when a group is renamed.
    pub fn upsert(&mut self, item: &StashItem, group_name: Option<&str>) {
        self.remove(&item.item_id);
        let mut terms = tokenize(&indexed_text(item, group_name));
        terms.sort_unstable();
        terms.dedup();
        for term in &terms {
            self.postings.entry(term.clone()).or_default().insert(item.item_id);
        }
        self.docs.insert(
            item.item_id,
            Doc {
                kind: classify(item),
                kinds: kinds(item),
                group_id: item.group_id,
                created_at: item.created_at,
                modified_at: item.modified_at,
                created_ms: physical_ms(item.created_at),
                modified_ms: physical_ms(item.modified_at),
                terms,
            },
        );
    }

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
                (query.kinds.is_empty() || query.kinds.iter().any(|kind| doc.kinds.contains(kind)))
                    && query.created_after_ms.is_none_or(|after| doc.created_ms >= after)
                    && query.created_before_ms.is_none_or(|before| doc.created_ms < before)
                    && query.group_id.is_none_or(|group| doc.group_id == Some(group))
                    && query.only.as_ref().is_none_or(|only| only.contains(id))
            })
            .collect();

        let sort = match query.sort {
            SortOrder::Relevance if terms.is_empty() => SortOrder::CreatedDesc,
            sort => sort,
        };
        // Sort on raw HLCs, then id, for a stable total order.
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

    /// `None` without terms. Otherwise items matching every term, scored
    /// 2 per exact hit and 1 per prefix-only hit.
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

/// The text, each attachment's name and MIME type, and the group's name.
/// Attachment contents aren't indexed; the blob may not be on this device yet.
fn indexed_text(item: &StashItem, group_name: Option<&str>) -> String {
    let mut text = item.text.clone();
    if let Some(name) = group_name {
        text.push(' ');
        text.push_str(name);
    }
    for attachment in &item.attachments {
        text.push(' ');
        text.push_str(&attachment.name);
        text.push(' ');
        text.push_str(&attachment.mime_type);
    }
    text
}

fn physical_ms(hlc: HlcTimestamp) -> u64 {
    stash_crdt::hlc::unpack(hlc).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use stash_crdt::hlc::pack;
    use stash_schema::Attachment;

    const DAY: u64 = 24 * 60 * 60 * 1000;
    // 2026-10-10T12:00:00Z
    const NOW: u64 = 1_791_633_600_000;

    fn note(id: u8, created_ms: u64, text: &str) -> StashItem {
        StashItem {
            item_id: [id; 16],
            created_at: pack(created_ms, 0, 0),
            modified_at: pack(created_ms, 0, 0),
            text: text.into(),
            attachments: Vec::new(),
            group_id: None,
            expires_at: None,
        }
    }

    fn link(id: u8, created_ms: u64, url: &str) -> StashItem {
        note(id, created_ms, url)
    }

    fn attachment(name: &str, mime: &str) -> Attachment {
        Attachment {
            name: name.into(),
            mime_type: mime.into(),
            size_bytes: 0,
            blob_id: [0; 32],
            blob_key: [0; 32],
            preview: None,
        }
    }

    fn file(id: u8, created_ms: u64, name: &str, mime: &str) -> StashItem {
        StashItem {
            attachments: vec![attachment(name, mime)],
            ..note(id, created_ms, "")
        }
    }

    fn index(items: &[StashItem]) -> SearchIndex {
        let mut index = SearchIndex::new();
        index.rebuild(items.iter().map(|item| (item, None)));
        index
    }

    fn query(text: &str) -> Query {
        Query {
            text: text.into(),
            now_ms: NOW,
            ..Query::default()
        }
    }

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
    fn matches_the_text_and_every_attachment_name() {
        let item = StashItem {
            attachments: vec![
                attachment("chapter one.pdf", "application/pdf"),
                attachment("worksheet.docx", "application/octet-stream"),
            ],
            ..note(1, NOW, "Homework for Monday")
        };
        let index = index(&[item, note(2, NOW, "unrelated")]);
        for text in ["homework", "chapter", "worksheet", "docx"] {
            assert_eq!(ids(&index.query(&query(text))), [1], "searching {text:?}");
        }
    }

    #[test]
    fn matches_the_group_name() {
        let photo = StashItem {
            group_id: Some([9; 16]),
            ..file(1, NOW, "IMG_0001.jpg", "image/jpeg")
        };
        let mut index = SearchIndex::new();
        index.rebuild([(&photo, Some("Japan trip")), (&note(2, NOW, "unrelated"), None)]);
        assert_eq!(ids(&index.query(&query("japan"))), [1]);

        index.upsert(&photo, None);
        assert!(ids(&index.query(&query("japan"))).is_empty());
    }

    #[test]
    fn kind_filter_matches_any_attachment() {
        let mixed = StashItem {
            attachments: vec![attachment("a.png", "image/png"), attachment("b.zip", "application/zip")],
            ..note(1, NOW, "")
        };
        let index = index(&[mixed, note(2, NOW, "text")]);
        let q = Query {
            kinds: vec![ItemKind::Image],
            ..query("")
        };
        assert_eq!(ids(&index.query(&q)), [1]);
    }

    #[test]
    fn relevance_prefers_exact_over_prefix_hits() {
        let index = index(&[note(1, NOW, "rusty nail"), note(2, NOW - DAY, "rust book")]);
        let q = Query {
            sort: SortOrder::Relevance,
            ..query("rust")
        };
        assert_eq!(ids(&index.query(&q)), [2, 1]);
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
    fn group_filter_combines_with_the_others() {
        let grouped = |id, text| StashItem {
            group_id: Some([9; 16]),
            ..note(id, NOW + u64::from(id), text)
        };
        let mut index = index(&[
            grouped(1, "oak shelf"),
            grouped(2, "ash shelf"),
            note(3, NOW, "oak table"),
        ]);
        let in_group = |text| Query {
            group_id: Some([9; 16]),
            ..query(text)
        };
        assert_eq!(ids(&index.query(&in_group(""))), [2, 1]);
        assert_eq!(ids(&index.query(&in_group("oak"))), [1]);
        let q = Query {
            only: Some(HashSet::from([[2; 16], [3; 16]])),
            ..in_group("")
        };
        assert_eq!(ids(&index.query(&q)), [2]);

        // An item that leaves the group stops matching.
        index.upsert(&note(2, NOW, "ash shelf"), None);
        assert_eq!(ids(&index.query(&in_group(""))), [1]);
        let q = Query {
            group_id: Some([8; 16]),
            ..query("")
        };
        assert!(index.query(&q).is_empty());
    }

    #[test]
    fn sorts_ascending_and_by_modified() {
        let mut index = sample();
        assert_eq!(
            ids(&index.query(&Query {
                sort: SortOrder::CreatedAsc,
                ..query("")
            })),
            [5, 1, 2, 3, 4]
        );
        let mut edited = note(1, NOW - 3 * DAY, "Meeting notes");
        edited.modified_at = pack(NOW + 1000, 0, 0);
        index.upsert(&edited, None);
        assert_eq!(
            ids(&index.query(&Query {
                sort: SortOrder::ModifiedDesc,
                ..query("")
            })),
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
            [
                ("date:today", 1),
                ("date:yesterday", 1),
                ("date:past_week", 2),
                ("date:older", 1)
            ]
        );
    }

    #[test]
    fn upsert_replaces_old_terms_and_remove_purges() {
        let mut index = sample();
        index.upsert(&note(1, NOW - 3 * DAY, "completely different"), None);
        assert!(ids(&index.query(&query("meeting"))).is_empty());
        assert_eq!(ids(&index.query(&query("different"))), [1]);

        index.remove(&[1; 16]);
        assert!(ids(&index.query(&query("different"))).is_empty());
        assert_eq!(index.len(), 4);
        assert!(!index.postings.contains_key("different"));
        index.remove(&[1; 16]);
    }

    #[test]
    fn incremental_updates_match_a_rebuild() {
        let mut incremental = SearchIndex::new();
        incremental.upsert(&note(1, NOW, "first draft"), None);
        incremental.upsert(&note(2, NOW, "second"), None);
        incremental.upsert(&note(1, NOW, "final version"), None);
        incremental.remove(&[2; 16]);

        let rebuilt = index(&[note(1, NOW, "final version")]);
        assert_eq!(incremental.postings, rebuilt.postings);
        assert_eq!(
            incremental.docs.keys().collect::<Vec<_>>(),
            rebuilt.docs.keys().collect::<Vec<_>>()
        );
    }
}
