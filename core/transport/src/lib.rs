//! Transport: the mailbox relay client and LAN direct sync (technical.md section 6).

pub mod direct;
pub mod mailbox;

pub use direct::{DirectConnection, DirectError, DirectListener};
pub use mailbox::{MailboxClient, TransportError};

// TODO: mDNS presence broadcast/discovery
