//! stash-search: an in-memory search index over the active item set, plus
//! the filtering, sorting and grouping a dashboard query needs.
//!
//! In memory on purpose: the item store is ciphertext-only by design (see
//! `stash-storage`'s module doc), so a persisted plaintext index (SQLite
//! FTS5, tantivy on disk, ...) would leak exactly what that store exists to
//! protect. `Engine::open` already replays every item into RAM anyway, so
//! rebuilding the index alongside that replay costs little at personal-stash
//! scale.
//!
//! No I/O, crypto or async here — the engine owns keeping the index in step
//! with its `ItemLog` (`upsert`/`remove` after every applied op); this crate
//! only answers queries over whatever it has been told.

mod index;
mod kind;
mod query;
mod tokenize;

pub use index::SearchIndex;
pub use kind::{classify, ItemKind};
pub use query::{DateBucket, Group, GroupBy, GroupKey, Query, SortOrder};
pub use tokenize::tokenize;
