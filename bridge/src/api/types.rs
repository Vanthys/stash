use super::id_string;
use flutter_rust_bridge::frb;
use stash_session::{
    Attachment, DeviceId, ItemSnapshot, LanStatus, NearbyEvent, PairFailure, SessionEvent, SyncSummary,
};

#[derive(Debug, Clone, PartialEq)]
pub struct ItemView {
    pub id: String,
    pub text: String,
    pub attachments: Vec<AttachmentView>,
    /// Items with the same group id are shown and handled together.
    pub group_id: Option<String>,
    /// The group's name, if it has one.
    pub group_name: Option<String>,
    /// Wall-clock part of the HLC. For display only, not ordering.
    pub created_at_ms: i64,
    pub modified_at_ms: i64,
    /// Wall-clock ms at which every device drops the item. `None` for a normal item.
    pub expires_at_ms: Option<i64>,
    /// Whether this device's last add/edit was broadcast. Not a delivery receipt.
    /// Session-local: every item reads as synced after a restart.
    pub synced: bool,
    pub kind: ItemKind,
}

impl From<ItemSnapshot> for ItemView {
    fn from(snapshot: ItemSnapshot) -> Self {
        let item = snapshot.item;
        let (created_ms, _, _) = stash_session::hlc::unpack(item.created_at);
        let (modified_ms, _, _) = stash_session::hlc::unpack(item.modified_at);
        Self {
            id: id_string(&item.item_id),
            text: item.text,
            attachments: item.attachments.iter().map(AttachmentView::from).collect(),
            group_id: item.group_id.map(|id| id_string(&id)),
            group_name: snapshot.group_name,
            created_at_ms: created_ms as i64,
            modified_at_ms: modified_ms as i64,
            expires_at_ms: item.expires_at.map(|ms| ms as i64),
            synced: snapshot.synced,
            kind: snapshot.kind,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttachmentView {
    /// Identifies the attachment within its item, and keys its thumbnail.
    pub blob_id: String,
    pub name: String,
    pub mime_type: String,
    /// Plaintext size.
    pub size_bytes: i64,
    pub kind: ItemKind,
    /// ThumbHash, see `thumbhash_to_image`.
    pub preview: Option<Vec<u8>>,
}

impl From<&Attachment> for AttachmentView {
    fn from(attachment: &Attachment) -> Self {
        Self {
            blob_id: id_string(&attachment.blob_id),
            name: attachment.name.clone(),
            mime_type: attachment.mime_type.clone(),
            size_bytes: attachment.size_bytes as i64,
            kind: stash_session::classify_attachment(attachment),
            preview: attachment.preview.clone(),
        }
    }
}

/// Where an attachment can be fetched from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentLocation {
    ThisDevice,
    Relay,
    /// A device that has it must be nearby, or online to upload it.
    OtherDevice,
    /// Not on this device, and the relay didn't answer.
    Unknown,
}

impl From<stash_session::BlobLocation> for AttachmentLocation {
    fn from(location: stash_session::BlobLocation) -> Self {
        match location {
            stash_session::BlobLocation::ThisDevice => Self::ThisDevice,
            stash_session::BlobLocation::Relay => Self::Relay,
            stash_session::BlobLocation::OtherDevice => Self::OtherDevice,
            stash_session::BlobLocation::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentLocationView {
    pub blob_id: String,
    pub location: AttachmentLocation,
}

// Mirrored, so Dart gets the engine's own enums without a copy here.
pub use stash_session::{GroupBy, ItemKind, SortOrder};

#[frb(mirror(ItemKind))]
pub enum _ItemKind {
    Text,
    Link,
    Image,
    Video,
    Audio,
    Pdf,
    File,
}

#[frb(mirror(SortOrder))]
pub enum _SortOrder {
    CreatedDesc,
    CreatedAsc,
    ModifiedDesc,
    /// Best text match first. Same as `CreatedDesc` with no search text.
    Relevance,
}

#[frb(mirror(GroupBy))]
pub enum _GroupBy {
    None,
    Kind,
    Date,
}

/// A file not yet staged, see `files_kind`.
#[derive(Debug, Clone)]
pub struct FileMeta {
    pub name: String,
    pub mime_type: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemQuery {
    /// Every term must prefix-match. Empty = no text filter.
    pub text: String,
    /// Empty = every kind.
    pub kinds: Vec<ItemKind>,
    /// Inclusive, wall-clock ms.
    pub created_after_ms: Option<i64>,
    /// Exclusive, wall-clock ms.
    pub created_before_ms: Option<i64>,
    /// Only this group's items.
    pub group_id: Option<String>,
    pub unsynced_only: bool,
    pub sort: SortOrder,
    pub group_by: GroupBy,
}

/// An `ItemGroup`'s key and label, see `new_item_section`.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemSection {
    pub key: String,
    pub label: String,
}

/// One section of `items_query` results. Never empty.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemGroup {
    /// Stable id ("all", "kind:pdf", "date:today", ...) for widget keys.
    pub key: String,
    /// Section header; empty for the single ungrouped section.
    pub label: String,
    pub items: Vec<ItemView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceView {
    pub device_id: String,
    pub is_self: bool,
    /// Reachable on the same network right now.
    pub nearby: bool,
    /// Last reached or heard from on the network, in Unix ms. Since app start.
    pub last_seen_ms: Option<i64>,
}

impl DeviceView {
    pub(super) fn new(device_id: DeviceId, me: DeviceId) -> Self {
        Self::with_lan(device_id, me, LanStatus::default())
    }

    pub(super) fn with_lan(device_id: DeviceId, me: DeviceId, lan: LanStatus) -> Self {
        Self {
            device_id: id_string(&device_id),
            is_self: device_id == me,
            nearby: lan.nearby,
            last_seen_ms: lan.last_seen_ms.map(|ms| ms as i64),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPathView {
    Direct,
    Relay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncSummaryView {
    pub applied: u32,
    pub rejected: u32,
    /// From devices on another protocol version, so unreadable. They need the same app version.
    pub incompatible: u32,
}

impl From<SyncSummary> for SyncSummaryView {
    fn from(s: SyncSummary) -> Self {
        Self {
            applied: s.applied as u32,
            rejected: s.rejected as u32,
            incompatible: s.incompatible as u32,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Debug, Clone)]
pub enum StashEvent {
    /// Added or changed, here or by a peer.
    ItemUpsert(ItemView),
    ItemRemoved {
        id: String,
    },
    MemberJoined(DeviceView),
    MemberLeft {
        device_id: String,
    },
    EpochChanged {
        epoch: i64,
    },
    SyncCompleted {
        path: SyncPathView,
        summary: SyncSummaryView,
    },
    /// `total_bytes` is 0 when unknown.
    TransferProgress {
        item_id: String,
        direction: TransferDirection,
        sent_bytes: i64,
        total_bytes: i64,
    },
    /// A background poll failed.
    SyncError {
        message: String,
    },
    /// The relay refused this device's passphrase, or wants one it didn't get.
    RelayPassphraseRejected,
    /// Another member removed this device. Sent once; see `StashHandle::is_removed`.
    RemovedFromGroup,
    /// A member became reachable on the network, or stopped being. Reload the devices.
    NearbyChanged,
    /// The devices waiting to join changed. Reload `nearby_pairables`.
    NearbyPairablesChanged,
    /// Both devices show `code`, a 6-digit number, and wait for their user.
    /// `peer_name` is the name the joining device suggests, on the inviter.
    /// `by_code` for a pairing by code, through the relay.
    NearbyCode {
        code: u32,
        peer_name: Option<String>,
        by_code: bool,
    },
    /// This device's user confirmed; the other's hasn't yet.
    NearbyWaiting,
    /// This device joined. The session already moved to the inviter's relay,
    /// if it had one; save it.
    NearbyJoined {
        relay_url: Option<String>,
        relay_passphrase: Option<String>,
        by_code: bool,
    },
    /// The inviter admitted the device.
    NearbyAdmitted(DeviceView),
    NearbyFailed {
        reason: NearbyFailure,
        /// Only for `NearbyFailure::Error`.
        message: Option<String>,
    },
}

/// Why a nearby pairing ended without one. Cancelling on this device reports nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NearbyFailure {
    /// The other device cancelled, or went away.
    Cancelled,
    TimedOut,
    /// The joining device is pairing with another device already.
    Busy,
    Error,
}

/// A device waiting to join, on the invite screen.
#[derive(Debug, Clone)]
pub struct PairableView {
    pub id: String,
    /// The name it suggests. Unverified: anyone can advertise any name.
    pub name: String,
}

impl StashEvent {
    pub(super) fn from_session(event: SessionEvent, me: DeviceId) -> Self {
        match event {
            SessionEvent::ItemUpsert(snapshot) => Self::ItemUpsert(snapshot.into()),
            SessionEvent::ItemRemoved(id) => Self::ItemRemoved { id: id_string(&id) },
            SessionEvent::MemberJoined(device_id) => Self::MemberJoined(DeviceView::new(device_id, me)),
            SessionEvent::MemberLeft(device_id) => Self::MemberLeft {
                device_id: id_string(&device_id),
            },
            SessionEvent::EpochChanged(epoch) => Self::EpochChanged { epoch: epoch as i64 },
            SessionEvent::SyncCompleted { path, summary } => Self::SyncCompleted {
                path: match path {
                    stash_session::SyncPath::Direct => SyncPathView::Direct,
                    stash_session::SyncPath::Relay => SyncPathView::Relay,
                },
                summary: summary.into(),
            },
            SessionEvent::TransferProgress {
                item_id,
                direction,
                sent_bytes,
                total_bytes,
            } => Self::TransferProgress {
                item_id: id_string(&item_id),
                direction: match direction {
                    stash_session::TransferDirection::Upload => TransferDirection::Upload,
                    stash_session::TransferDirection::Download => TransferDirection::Download,
                },
                sent_bytes: sent_bytes as i64,
                total_bytes: total_bytes as i64,
            },
            SessionEvent::SyncError(message) => Self::SyncError { message },
            SessionEvent::RelayPassphraseRejected => Self::RelayPassphraseRejected,
            SessionEvent::RemovedFromGroup => Self::RemovedFromGroup,
            SessionEvent::NearbyChanged => Self::NearbyChanged,
            SessionEvent::Nearby(event) => Self::from_nearby(event, me),
        }
    }

    fn from_nearby(event: NearbyEvent, me: DeviceId) -> Self {
        match event {
            NearbyEvent::PairablesChanged => Self::NearbyPairablesChanged,
            NearbyEvent::Code {
                code,
                peer_name,
                by_code,
            } => Self::NearbyCode {
                code,
                peer_name,
                by_code,
            },
            NearbyEvent::WaitingForPeer => Self::NearbyWaiting,
            NearbyEvent::Joined { relay, by_code } => Self::NearbyJoined {
                relay_url: relay.as_ref().map(|r| r.url.clone()),
                relay_passphrase: relay.and_then(|r| r.passphrase),
                by_code,
            },
            NearbyEvent::Admitted(device_id) => Self::NearbyAdmitted(DeviceView::new(device_id, me)),
            NearbyEvent::Failed(failure) => {
                let (reason, message) = match failure {
                    PairFailure::Cancelled => (NearbyFailure::Cancelled, None),
                    PairFailure::TimedOut => (NearbyFailure::TimedOut, None),
                    PairFailure::Busy => (NearbyFailure::Busy, None),
                    PairFailure::Error(message) => (NearbyFailure::Error, Some(message)),
                };
                Self::NearbyFailed { reason, message }
            }
        }
    }
}

/// The relay a response code moved this device to. Both `None` if the
/// inviter had none.
#[derive(Debug, Clone)]
pub struct PairJoinResult {
    pub relay_url: Option<String>,
    pub relay_passphrase: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PairAcceptResult {
    /// Empty if the request wasn't a join.
    pub device_id: String,
    /// The response code the new device scans.
    pub response_bytes: Vec<u8>,
}
