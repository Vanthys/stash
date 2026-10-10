//! Item kind, derived from `content_type` and `attachment` rather than stored.

use stash_schema::StashItem;

/// Declaration order is the display order for `GroupBy::Kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemKind {
    Text,
    Link,
    Image,
    Video,
    Pdf,
    File,
}

impl ItemKind {
    pub const ALL: [ItemKind; 6] = [
        ItemKind::Text,
        ItemKind::Link,
        ItemKind::Image,
        ItemKind::Video,
        ItemKind::Pdf,
        ItemKind::File,
    ];
}

pub fn classify(item: &StashItem) -> ItemKind {
    let Some(attachment) = &item.attachment else {
        return if item.content_type == "text/uri-list" {
            ItemKind::Link
        } else {
            ItemKind::Text
        };
    };
    let mime = attachment.mime_type.as_str();
    if mime.starts_with("image/") {
        return ItemKind::Image;
    }
    if mime.starts_with("video/") {
        return ItemKind::Video;
    }
    // For attachments `content_type` is the file name. MIME types are unreliable, so check both.
    if mime == "application/pdf" || item.content_type.to_lowercase().ends_with(".pdf") {
        return ItemKind::Pdf;
    }
    ItemKind::File
}

#[cfg(test)]
mod tests {
    use super::*;
    use stash_schema::AttachmentRef;

    fn inline(content_type: &str) -> StashItem {
        StashItem {
            item_id: [0; 16],
            created_at: 0,
            modified_at: 0,
            content_type: content_type.into(),
            inline_payload: Vec::new(),
            attachment: None,
        }
    }

    fn file(name: &str, mime: &str) -> StashItem {
        StashItem {
            attachment: Some(AttachmentRef {
                blob_id: [0; 32],
                size_bytes: 0,
                blob_key: [0; 32],
                mime_type: mime.into(),
            }),
            ..inline(name)
        }
    }

    #[test]
    fn classifies_every_kind() {
        assert_eq!(classify(&inline("text/plain")), ItemKind::Text);
        assert_eq!(classify(&inline("text/uri-list")), ItemKind::Link);
        assert_eq!(classify(&file("a.png", "image/png")), ItemKind::Image);
        assert_eq!(classify(&file("a.mp4", "video/mp4")), ItemKind::Video);
        assert_eq!(classify(&file("a", "application/pdf")), ItemKind::Pdf);
        assert_eq!(classify(&file("Report.PDF", "application/octet-stream")), ItemKind::Pdf);
        assert_eq!(classify(&file("Invoice.pdf", "")), ItemKind::Pdf);
        assert_eq!(classify(&file("a.zip", "application/zip")), ItemKind::File);
    }
}
