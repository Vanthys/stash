use super::*;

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

impl AttachmentView {
    pub(super) fn from_attachment(attachment: &Attachment) -> Self {
        Self {
            blob_id: attachment.blob_id.to_vec(),
            name: attachment.name.clone(),
            mime_type: attachment.mime_type.clone(),
            size_bytes: attachment.size_bytes,
            kind: stash_search::classify_attachment(attachment).into(),
            preview: attachment.preview.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Text,
    Link,
    Image,
    Video,
    Pdf,
    File,
}

impl From<stash_search::ItemKind> for ItemKind {
    fn from(kind: stash_search::ItemKind) -> Self {
        match kind {
            stash_search::ItemKind::Text => Self::Text,
            stash_search::ItemKind::Link => Self::Link,
            stash_search::ItemKind::Image => Self::Image,
            stash_search::ItemKind::Video => Self::Video,
            stash_search::ItemKind::Pdf => Self::Pdf,
            stash_search::ItemKind::File => Self::File,
        }
    }
}

impl From<ItemKind> for stash_search::ItemKind {
    fn from(kind: ItemKind) -> Self {
        match kind {
            ItemKind::Text => Self::Text,
            ItemKind::Link => Self::Link,
            ItemKind::Image => Self::Image,
            ItemKind::Video => Self::Video,
            ItemKind::Pdf => Self::Pdf,
            ItemKind::File => Self::File,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    CreatedDesc,
    CreatedAsc,
    ModifiedDesc,
    /// Best text match first. Same as `CreatedDesc` with no search text.
    Relevance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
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

impl ItemView {
    /// The engine supplies the group's name.
    pub(super) fn from_item(engine: &Engine, item: &StashItem, synced: bool) -> Self {
        let (created_ms, _, _) = stash_crdt_hlc_unpack(item.created_at);
        let (modified_ms, _, _) = stash_crdt_hlc_unpack(item.modified_at);
        Self {
            id: item.item_id.to_vec(),
            text: item.text.clone(),
            attachments: item.attachments.iter().map(AttachmentView::from_attachment).collect(),
            group_id: item.group_id.map(|id| id.to_vec()),
            group_name: item.group_id.and_then(|id| engine.group_name(&id)).map(str::to_string),
            created_at_ms: created_ms,
            modified_at_ms: modified_ms,
            expires_at_ms: item.expires_at,
            synced,
            kind: stash_search::classify(item).into(),
        }
    }
}

fn stash_crdt_hlc_unpack(hlc: u64) -> (u64, u16, u8) {
    stash_crdt::hlc::unpack(hlc)
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceView {
    pub device_id: Vec<u8>,
    pub is_self: bool,
}

impl DeviceView {
    pub(super) fn from_identity(device: &DevicePublicIdentity, me: DeviceId) -> Self {
        Self {
            device_id: device.device_id.to_vec(),
            is_self: device.device_id == me,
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

impl From<sync::SyncSummary> for SyncSummaryView {
    fn from(s: sync::SyncSummary) -> Self {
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

#[derive(Debug, Clone)]
pub struct PairAcceptResult {
    pub device_id: Vec<u8>,
    /// For the manual QR/paste fallback.
    pub response_bytes: Vec<u8>,
    pub relay_delivered: bool,
    /// `None` when `relay_delivered` is true.
    pub relay_error: Option<String>,
}
