//! Transport: the mailbox relay client and LAN direct sync (technical.md section 6).

pub mod direct;
pub mod lan;
pub mod mailbox;

pub use direct::{DirectConnection, DirectError, DirectListener, FrameReader, FrameWriter};
pub use lan::{Browser, LanError, LanPresence, Presence};
pub use mailbox::{MailboxClient, RelayLimits, TransportError};
