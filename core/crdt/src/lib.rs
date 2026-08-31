//! stash-crdt: the replicated item log — an Observed-Remove-flavored set of
//! `StashItem`s with Last-Write-Wins field resolution and durable tombstones
//! for shared removal (see technical.md section 5 and readme.md's local-delete
//! vs shared-removal distinction) — see the `items` module, built on the `hlc`
//! module's clock-skew-safe timestamps.
//!
//! Also owns `MembershipSet` (an OR-Set of devices) and epoch key rotation
//! (technical.md section 9): agreeing on *who* is in the group is a plain CRDT,
//! but *excluding* a removed device from future key material needs fresh,
//! asymmetrically-delivered secrets — see the `rotation` module. `envelope`
//! builds on `rotation`'s `EpochState` to seal/open the actual `WireEnvelope`
//! frames that travel over `stash-transport`. `pairing` reuses the same
//! wrap mechanism to bootstrap a brand-new device into an existing group
//! (technical.md section 7's PAIR_REQUEST/PAIR_RESPONSE). `control` is the
//! one exception to "addresses rotate every epoch" — a stable,
//! epoch-independent channel for `EpochRotate` breadcrumbs and epoch
//! catch-up, both of which need to reach a device that doesn't (yet) share
//! a current epoch with the sender.

pub mod control;
pub mod envelope;
pub mod hlc;
pub mod items;
pub mod pairing;
pub mod rotation;

pub use control::{control_token, open_control_entry, seal_control_entry, ControlError};
pub use envelope::{open_log_entry, seal_log_entry, EnvelopeError};
pub use hlc::HlcClock;
pub use items::{new_item_id, ItemLog};
pub use pairing::{accept_pair_request, apply_pair_response, pair_response_token, PairingError};
pub use rotation::{
    apply_catchup_response, apply_rotation, handle_catchup_request, initiate_rotation,
    self_signed_join, signed_leave, EpochState, MembershipSet, RotationError, RotationOutcome,
};
