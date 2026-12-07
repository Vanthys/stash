//! Item kind, derived from the text and attachments rather than stored.

use stash_schema::{Attachment, StashItem};

/// Declaration order is the display order for `GroupBy::Kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemKind {
    Text,
    Link,
    Image,
    Video,
    Audio,
    Pdf,
    File,
}

impl ItemKind {
    pub const ALL: [ItemKind; 7] = [
        ItemKind::Text,
        ItemKind::Link,
        ItemKind::Image,
        ItemKind::Video,
        ItemKind::Audio,
        ItemKind::Pdf,
        ItemKind::File,
    ];
}

/// Text only is a note, a bare URL a link. With attachments, their shared
/// kind, or `File` when they differ.
pub fn classify(item: &StashItem) -> ItemKind {
    match shared_kind(item.attachments.iter().map(classify_attachment)) {
        Some(kind) => kind,
        None if is_bare_url(&item.text) => ItemKind::Link,
        None => ItemKind::Text,
    }
}

/// The kind of an item made of files of these kinds: their shared kind, or
/// `File` when they differ. `None` for no files.
pub fn shared_kind(kinds: impl IntoIterator<Item = ItemKind>) -> Option<ItemKind> {
    let mut kinds = kinds.into_iter();
    let first = kinds.next()?;
    Some(if kinds.all(|kind| kind == first) {
        first
    } else {
        ItemKind::File
    })
}

pub fn classify_attachment(attachment: &Attachment) -> ItemKind {
    classify_file(&attachment.mime_type, &attachment.name)
}

/// For a file before it's an attachment.
pub fn classify_file(mime: &str, name: &str) -> ItemKind {
    if mime.starts_with("image/") {
        return ItemKind::Image;
    }
    if mime.starts_with("video/") {
        return ItemKind::Video;
    }
    if mime.starts_with("audio/") {
        return ItemKind::Audio;
    }
    // MIME types are unreliable, so check the name too.
    let name = name.to_lowercase();
    if mime == "application/pdf" || name.ends_with(".pdf") {
        return ItemKind::Pdf;
    }
    let extension = name.rsplit_once('.').map(|(_, ext)| ext);
    if extension.is_some_and(|ext| AUDIO_EXTENSIONS.contains(&ext)) {
        return ItemKind::Audio;
    }
    ItemKind::File
}

/// Audio files whose MIME type a platform may not know, e.g. `.opus` as
/// `application/octet-stream`.
const AUDIO_EXTENSIONS: [&str; 11] = [
    "mp3", "m4a", "aac", "flac", "ogg", "oga", "opus", "wav", "aiff", "aif", "wma",
];

/// The kinds a kind filter matches: the item's own plus each attachment's.
pub fn kinds(item: &StashItem) -> Vec<ItemKind> {
    let mut kinds: Vec<ItemKind> = std::iter::once(classify(item))
        .chain(item.attachments.iter().map(classify_attachment))
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    kinds
}

/// An http(s) URL with a host and nothing else. Bare domains stay notes,
/// since false positives would misclassify ordinary text. Mirrors
/// `looksLikeUrl` in the app.
pub fn is_bare_url(text: &str) -> bool {
    let text = text.trim();
    if text.chars().any(char::is_whitespace) {
        return false;
    }
    let Some(rest) = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://")) else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_and_port = authority.rsplit('@').next().unwrap_or_default();
    let host = host_and_port.split(':').next().unwrap_or_default();
    !host.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> StashItem {
        StashItem {
            item_id: [0; 16],
            created_at: 0,
            modified_at: 0,
            text: text.into(),
            attachments: Vec::new(),
            group_id: None,
            expires_at: None,
        }
    }

    fn attachment(name: &str, mime: &str) -> Attachment {
        Attachment {
            name: name.into(),
            mime_type: mime.into(),
            size_bytes: 0,
            blob_id: [0; 32],
            blob_key: [0; 32],
            preview: None,
        }
    }

    fn files(attachments: &[(&str, &str)]) -> StashItem {
        StashItem {
            attachments: attachments.iter().map(|(name, mime)| attachment(name, mime)).collect(),
            ..text("")
        }
    }

    #[test]
    fn classifies_every_kind() {
        assert_eq!(classify(&text("hello")), ItemKind::Text);
        assert_eq!(classify(&text("https://example.com/a?b")), ItemKind::Link);
        assert_eq!(classify(&files(&[("a.png", "image/png")])), ItemKind::Image);
        assert_eq!(classify(&files(&[("a.mp4", "video/mp4")])), ItemKind::Video);
        assert_eq!(classify(&files(&[("a", "application/pdf")])), ItemKind::Pdf);
        assert_eq!(
            classify(&files(&[("Report.PDF", "application/octet-stream")])),
            ItemKind::Pdf
        );
        assert_eq!(classify(&files(&[("Invoice.pdf", "")])), ItemKind::Pdf);
        assert_eq!(classify(&files(&[("a.mp3", "audio/mpeg")])), ItemKind::Audio);
        assert_eq!(
            classify(&files(&[("Voice Memo.OPUS", "application/octet-stream")])),
            ItemKind::Audio
        );
        assert_eq!(classify(&files(&[("song.flac", "")])), ItemKind::Audio);
        assert_eq!(classify(&files(&[("a.zip", "application/zip")])), ItemKind::File);
        assert_eq!(classify(&files(&[("mp3", "")])), ItemKind::File);
    }

    #[test]
    fn attachments_decide_the_kind_even_with_text() {
        let item = StashItem {
            text: "https://example.com".into(),
            ..files(&[("a.png", "image/png")])
        };
        assert_eq!(classify(&item), ItemKind::Image);
    }

    #[test]
    fn mixed_attachments_are_files_but_match_each_kind() {
        let item = files(&[("a.png", "image/png"), ("b.pdf", "application/pdf")]);
        assert_eq!(classify(&item), ItemKind::File);
        assert_eq!(kinds(&item), [ItemKind::Image, ItemKind::Pdf, ItemKind::File]);

        let same = files(&[("a.png", "image/png"), ("b.jpg", "image/jpeg")]);
        assert_eq!(classify(&same), ItemKind::Image);
        assert_eq!(kinds(&same), [ItemKind::Image]);
    }

    #[test]
    fn only_bare_http_urls_are_links() {
        assert!(is_bare_url("  https://docs.rs/tokio  "));
        assert!(is_bare_url("http://user@host:8080/path"));
        assert!(!is_bare_url("docs.rs"));
        assert!(!is_bare_url("ftp://example.com"));
        assert!(!is_bare_url("https://"));
        assert!(!is_bare_url("https://example.com and more"));
        assert!(!is_bare_url(""));
    }
}
