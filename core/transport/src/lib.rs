//! stash-transport: LAN discovery + direct sync (mDNS, mutual TLS) and the
//! WebSocket/HTTP client for the blind mailbox relay. Each device acts as
//! both client and server on the LAN (see technical.md section 6).
//!
//! Two of three pieces are real now:
//! - `mailbox` — the relay client (`BLOB_PUT/GET/ACK` + `LOG_PUSH/PULL` over
//!   plain HTTP against `stash-server`), proven against a real bound socket.
//! - `direct` — peer-to-peer TCP framing for LAN sync, proven the same way.
//!   Plain TCP, no TLS/mTLS yet: `WireEnvelope`'s own AEAD + signature (see
//!   `stash-crdt::envelope`) already carry confidentiality/authenticity, so
//!   this is missing transport-layer defense-in-depth, not security outright.
//!
//! Still missing: mDNS presence broadcast/discovery. That needs real
//! multicast networking to test meaningfully (an isolated sandbox process
//! advertising to and discovering itself proves much less than real
//! cross-device discovery would), so it's deliberately left for whenever
//! there's an actual network to validate it against, rather than shipped
//! with test coverage that doesn't mean much.

pub mod direct;
pub mod mailbox;

pub use direct::{DirectConnection, DirectError, DirectListener};
pub use mailbox::{MailboxClient, TransportError};

// TODO: mDNS presence broadcast/discovery
