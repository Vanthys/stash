//! In-memory search index over active items, plus dashboard filtering,
//! sorting and grouping. Never persisted: a plaintext index on disk would leak
//! what the ciphertext-only store protects.

mod index;
mod kind;
mod query;
mod tokenize;

pub use index::SearchIndex;
pub use kind::{ItemKind, classify, classify_attachment, classify_file, is_bare_url, kinds, shared_kind};
pub use query::{DateBucket, Group, GroupBy, GroupKey, Query, SortOrder};
pub use tokenize::tokenize;
