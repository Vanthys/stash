//! Replicated item log (LWW fields, durable tombstones), device membership,
//! and epoch key rotation. See technical.md sections 5, 7 and 9.
//!
//! `control` is the one channel whose address changes per week, not per
//! epoch, so it can reach devices that don't share a current epoch with the
//! sender.

pub mod control;
pub mod envelope;
pub mod hlc;
pub mod items;
pub mod pairing;
pub mod reconcile;
pub mod rotation;

pub use control::{
    ControlError, control_token_from, control_token_to, control_tokens_to_pull, open_control_entry, seal_control_entry,
};
pub use envelope::{EnvelopeError, open_log_entry, seal_log_entry};
pub use hlc::HlcClock;
pub use items::{ItemLog, new_item_id};
pub use pairing::{
    PairingError, accept_pair_request, apply_pair_response, open_pair_code, open_pair_frame, pair_channel_token,
    pair_commitment, seal_pair_code, seal_pair_frame, short_code, verified_join,
};
pub use rotation::{
    EpochState, MembershipSet, RotationError, RotationOutcome, apply_catchup_response, apply_rotation,
    initiate_rotation, self_signed_join, signed_leave, verify_rotation, wrap_current_epoch,
};
