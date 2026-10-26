use flutter_rust_bridge::frb;
use stash_session::{Attachment, DeviceId, ItemSnapshot, SessionEvent, SyncSummary};

#[derive(Debug, Clone, PartialEq)]
pub struct ItemView {
    pub id: Vec<u8>,
    pub text: String,
    pub attachments: Vec<AttachmentView>,
    /// Items with the same group id are shown and handled together.
    pub group_id: Option<Vec<u8>>,
    /// The group's name, if it has one.
    pub group_name: Option<String>,
    /// Wall-clock part of the HLC. For display only, not ordering.
    pub created_at_ms: u64,
    pub modified_at_ms: u64,
    /// Wall-clock ms at which every device drops the item. `None` for a normal item.
    pub expires_at_ms: Option<u64>,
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
            id: item.item_id.to_vec(),
            text: item.text,
            attachments: item.attachments.iter().map(AttachmentView::from).collect(),
            group_id: item.group_id.map(|id| id.to_vec()),
            group_name: snapshot.group_name,
            created_at_ms: created_ms,
            modified_at_ms: modified_ms,
            expires_at_ms: item.expires_at,
            synced: snapshot.synced,
            kind: snapshot.kind,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttachmentView {
    /// Identifies the attachment within its item, and keys its thumbnail.
    pub blob_id: Vec<u8>,
    pub name: String,
    pub mime_type: String,
    /// Plaintext size.
    pub size_bytes: u64,
    pub kind: ItemKind,
    /// ThumbHash, see `thumbhash_to_image`.
    pub preview: Option<Vec<u8>>,
}

impl From<&Attachment> for AttachmentView {
    fn from(attachment: &Attachment) -> Self {
        Self {
            blob_id: attachment.blob_id.to_vec(),
            name: attachment.name.clone(),
            mime_type: attachment.mime_type.clone(),
            size_bytes: attachment.size_bytes,
            kind: stash_session::classify_attachment(attachment),
            preview: attachment.preview.clone(),
        }
    }
}

// Mirrored, so Dart gets the engine's own enums without a copy here.
pub use stash_session::{GroupBy, ItemKind, SortOrder};

#[frb(mirror(ItemKind))]
pub enum _ItemKind {
    Text,
    Link,
    Image,
    Video,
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

#[derive(Debug, Clone, PartialEq)]
pub struct ItemQuery {
    /// Every term must prefix-match. Empty = no text filter.
    pub text: String,
    /// Empty = every kind.
    pub kinds: Vec<ItemKind>,
    /// Inclusive, wall-clock ms.
    pub created_after_ms: Option<u64>,
    /// Exclusive, wall-clock ms.
    pub created_before_ms: Option<u64>,
    pub unsynced_only: bool,
    pub sort: SortOrder,
    pub group_by: GroupBy,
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
    pub device_id: Vec<u8>,
    pub is_self: bool,
}

impl DeviceView {
    pub(super) fn new(device_id: DeviceId, me: DeviceId) -> Self {
        Self {
            device_id: device_id.to_vec(),
            is_self: device_id == me,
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
    pub applied: usize,
    pub rejected: usize,
    /// From devices on another protocol version, so unreadable. They need the same app version.
    pub incompatible: usize,
}

impl From<SyncSummary> for SyncSummaryView {
    fn from(s: SyncSummary) -> Self {
        Self {
            applied: s.applied,
            rejected: s.rejected,
            incompatible: s.incompatible,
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
        id: Vec<u8>,
    },
    MemberJoined(DeviceView),
    MemberLeft {
        device_id: Vec<u8>,
    },
    EpochChanged {
        epoch: u64,
    },
    SyncCompleted {
        path: SyncPathView,
        summary: SyncSummaryView,
    },
    /// `total_bytes` is 0 when unknown.
    TransferProgress {
        item_id: Vec<u8>,
        direction: TransferDirection,
        sent_bytes: u64,
        total_bytes: u64,
    },
    /// A background poll failed.
    SyncError {
        message: String,
    },
    /// Another member removed this device. Sent once; see `StashHandle::is_removed`.
    RemovedFromGroup,
}

impl StashEvent {
    pub(super) fn from_session(event: SessionEvent, me: DeviceId) -> Self {
        match event {
            SessionEvent::ItemUpsert(snapshot) => Self::ItemUpsert(snapshot.into()),
            SessionEvent::ItemRemoved(id) => Self::ItemRemoved { id: id.to_vec() },
            SessionEvent::MemberJoined(device_id) => Self::MemberJoined(DeviceView::new(device_id, me)),
            SessionEvent::MemberLeft(device_id) => Self::MemberLeft {
                device_id: device_id.to_vec(),
            },
            SessionEvent::EpochChanged(epoch) => Self::EpochChanged { epoch },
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
                item_id: item_id.to_vec(),
                direction: match direction {
                    stash_session::TransferDirection::Upload => TransferDirection::Upload,
                    stash_session::TransferDirection::Download => TransferDirection::Download,
                },
                sent_bytes,
                total_bytes,
            },
            SessionEvent::SyncError(message) => Self::SyncError { message },
            SessionEvent::RemovedFromGroup => Self::RemovedFromGroup,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PairAcceptResult {
    pub device_id: Vec<u8>,
    /// For the manual QR/paste fallback.
    pub response_bytes: Vec<u8>,
    pub relay_delivered: bool,
    /// `None` when `relay_delivered` is true.
    pub relay_error: Option<String>,
}
