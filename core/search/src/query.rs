//! Query parameters and grouped results.

use std::collections::HashSet;

use stash_schema::{GroupId, ItemId};

use crate::ItemKind;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortOrder {
    #[default]
    CreatedDesc,
    CreatedAsc,
    ModifiedDesc,
    /// Falls back to `CreatedDesc` without search text.
    Relevance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupBy {
    #[default]
    None,
    Kind,
    /// Buckets by `modified_at` when sorting by `ModifiedDesc`, else `created_at`.
    Date,
}

#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Every term must prefix-match some indexed term.
    pub text: String,
    /// Empty = every kind.
    pub kinds: Vec<ItemKind>,
    /// Inclusive, wall-clock ms.
    pub created_after_ms: Option<u64>,
    /// Exclusive, wall-clock ms.
    pub created_before_ms: Option<u64>,
    /// Only this group's items.
    pub group_id: Option<GroupId>,
    /// For filters on state this crate doesn't track.
    pub only: Option<HashSet<ItemId>>,
    pub sort: SortOrder,
    pub group_by: GroupBy,
    /// For `GroupBy::Date`, which buckets by the viewer's local calendar day.
    pub now_ms: u64,
    pub utc_offset_ms: i64,
}

/// Declaration order is display order (newest first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DateBucket {
    Today,
    Yesterday,
    /// The five days before yesterday.
    PastWeek,
    /// Earlier in the current calendar month.
    ThisMonth,
    Older,
}

impl DateBucket {
    pub const ALL: [DateBucket; 5] = [
        DateBucket::Today,
        DateBucket::Yesterday,
        DateBucket::PastWeek,
        DateBucket::ThisMonth,
        DateBucket::Older,
    ];

    pub(crate) fn of(ms: u64, now_ms: u64, utc_offset_ms: i64) -> Self {
        let day = local_day(ms, utc_offset_ms);
        let today = local_day(now_ms, utc_offset_ms);
        // Future timestamps from clock skew count as today.
        match today - day {
            ..=0 => DateBucket::Today,
            1 => DateBucket::Yesterday,
            2..=6 => DateBucket::PastWeek,
            _ if year_month(day) == year_month(today) => DateBucket::ThisMonth,
            _ => DateBucket::Older,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKey {
    All,
    Kind(ItemKind),
    Date(DateBucket),
}

impl GroupKey {
    /// The group an item of `kind` added now falls in.
    pub fn for_new_item(kind: ItemKind, group_by: GroupBy) -> Self {
        match group_by {
            GroupBy::None => GroupKey::All,
            GroupBy::Kind => GroupKey::Kind(kind),
            GroupBy::Date => GroupKey::Date(DateBucket::Today),
        }
    }

    /// Stable id for UI keys and persisted collapse state.
    pub fn id(&self) -> &'static str {
        match self {
            GroupKey::All => "all",
            GroupKey::Kind(ItemKind::Text) => "kind:text",
            GroupKey::Kind(ItemKind::Link) => "kind:link",
            GroupKey::Kind(ItemKind::Image) => "kind:image",
            GroupKey::Kind(ItemKind::Video) => "kind:video",
            GroupKey::Kind(ItemKind::Audio) => "kind:audio",
            GroupKey::Kind(ItemKind::Pdf) => "kind:pdf",
            GroupKey::Kind(ItemKind::File) => "kind:file",
            GroupKey::Date(DateBucket::Today) => "date:today",
            GroupKey::Date(DateBucket::Yesterday) => "date:yesterday",
            GroupKey::Date(DateBucket::PastWeek) => "date:past_week",
            GroupKey::Date(DateBucket::ThisMonth) => "date:this_month",
            GroupKey::Date(DateBucket::Older) => "date:older",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            GroupKey::All => "",
            GroupKey::Kind(ItemKind::Text) => "Notes",
            GroupKey::Kind(ItemKind::Link) => "Links",
            GroupKey::Kind(ItemKind::Image) => "Images",
            GroupKey::Kind(ItemKind::Video) => "Videos",
            GroupKey::Kind(ItemKind::Audio) => "Audio",
            GroupKey::Kind(ItemKind::Pdf) => "PDFs",
            GroupKey::Kind(ItemKind::File) => "Files",
            GroupKey::Date(DateBucket::Today) => "Today",
            GroupKey::Date(DateBucket::Yesterday) => "Yesterday",
            GroupKey::Date(DateBucket::PastWeek) => "Past week",
            GroupKey::Date(DateBucket::ThisMonth) => "Earlier this month",
            GroupKey::Date(DateBucket::Older) => "Older",
        }
    }
}

/// Empty groups are never returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub key: GroupKey,
    pub items: Vec<ItemId>,
}

fn local_day(ms: u64, utc_offset_ms: i64) -> i64 {
    (ms as i64 + utc_offset_ms).div_euclid(DAY_MS)
}

/// Howard Hinnant's `civil_from_days` for days since 1970-01-01, trimmed to (year, month).
fn year_month(days: i64) -> (i64, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-10-10T12:00:00Z
    const NOW: u64 = 1_791_633_600_000;
    const DAY: u64 = DAY_MS as u64;

    #[test]
    fn year_month_matches_known_dates() {
        assert_eq!(year_month(0), (1970, 1));
        assert_eq!(year_month(local_day(NOW, 0)), (2026, 10));
        // 2024-02-29
        assert_eq!(year_month(19_782), (2024, 2));
        // 1969-12-31
        assert_eq!(year_month(-1), (1969, 12));
    }

    #[test]
    fn buckets_by_local_calendar_day() {
        assert_eq!(DateBucket::of(NOW, NOW, 0), DateBucket::Today);
        assert_eq!(DateBucket::of(NOW + DAY, NOW, 0), DateBucket::Today);
        assert_eq!(DateBucket::of(NOW - DAY, NOW, 0), DateBucket::Yesterday);
        assert_eq!(DateBucket::of(NOW - 6 * DAY, NOW, 0), DateBucket::PastWeek);
        // 2026-10-03 is 7 days back but still October.
        assert_eq!(DateBucket::of(NOW - 7 * DAY, NOW, 0), DateBucket::ThisMonth);
        assert_eq!(DateBucket::of(NOW - 10 * DAY, NOW, 0), DateBucket::Older);
    }

    #[test]
    fn a_new_item_falls_in_its_kind_or_today() {
        let group = |group_by| GroupKey::for_new_item(ItemKind::Pdf, group_by).id();
        assert_eq!(group(GroupBy::None), "all");
        assert_eq!(group(GroupBy::Kind), "kind:pdf");
        assert_eq!(group(GroupBy::Date), "date:today");
    }

    #[test]
    fn utc_offset_moves_the_day_boundary() {
        // 23:00Z the day before is "yesterday" in UTC but "today" at UTC+2.
        let late_yesterday = NOW - 13 * 60 * 60 * 1000;
        assert_eq!(DateBucket::of(late_yesterday, NOW, 0), DateBucket::Yesterday);
        assert_eq!(
            DateBucket::of(late_yesterday, NOW, 2 * 60 * 60 * 1000),
            DateBucket::Today
        );
    }
}
