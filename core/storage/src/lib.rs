//! stash-storage: local persistence — SQLite for the item log and the
//! membership log (both durable, replayable event logs — see `items`/
//! `membership`), a single-row store for the current epoch (`epoch` — not
//! a log, since there's nothing to merge, just "what's most recent"), and a
//! content-addressed local blob disk store for inlined/attached content
//! (`blobs`).
//!
//! This crate deliberately has no merge/CRDT logic of its own — that lives in
//! `stash-crdt`. Storage just remembers what happened and can play it back.

pub mod blobs;
pub mod epoch;
pub mod items;
pub mod membership;

pub use blobs::BlobStore;
pub use epoch::EpochStore;
pub use items::ItemOpStore;
pub use membership::MembershipOpStore;
