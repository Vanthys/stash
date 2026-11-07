//! The desktop tray icon, through tauri's `tray-icon`. Knows nothing about
//! stash: it shows an icon with a small menu and reports what was clicked.
//!
//! Every call must come from the platform's main thread, the one running the
//! window's event loop: Windows and macOS deliver the tray's events there.
//! Flutter runs Dart on that thread, so `#[frb(sync)]` calls qualify.

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod platform;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
#[path = "unsupported.rs"]
mod platform;

pub use platform::{available, set_icon, set_latest, set_menu_icons, set_show_copy, start, stop};

/// What the user asked for from the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// "Open Stash".
    ShowWindow,
    /// A click on the icon itself.
    ToggleWindow,
    NewNote,
    /// Compose with the clipboard's contents.
    Paste,
    /// The newest note or link to the clipboard.
    CopyLatest,
    Quit,
}

/// Icons for the menu entries, drawn to match the menu. Linux ignores them
/// and uses the desktop's icon theme instead.
#[derive(Debug, Clone, Default)]
pub struct MenuIcons {
    pub open: Option<TrayImage>,
    pub new_note: Option<TrayImage>,
    pub paste: Option<TrayImage>,
    pub copy: Option<TrayImage>,
    pub quit: Option<TrayImage>,
}

#[derive(Debug)]
pub struct TrayError(pub String);

impl std::fmt::Display for TrayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TrayError {}

/// A decoded icon, RGBA8.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayImage {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl TrayImage {
    pub fn from_png(data: &[u8]) -> Result<Self, TrayError> {
        let bad = |e: &dyn std::fmt::Display| TrayError(format!("bad tray icon: {e}"));
        let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
        // Palette and low bit depths become 8-bit, grey and RGB get alpha below.
        decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
        let mut reader = decoder.read_info().map_err(|e| bad(&e))?;
        let mut buf = vec![0; reader.output_buffer_size().ok_or_else(|| bad(&"too large"))?];
        let frame = reader.next_frame(&mut buf).map_err(|e| bad(&e))?;
        buf.truncate(frame.buffer_size());
        let rgba = match frame.color_type {
            png::ColorType::Rgba => buf,
            png::ColorType::GrayscaleAlpha => buf.as_chunks::<2>().0.iter().flat_map(|&[v, a]| [v, v, v, a]).collect(),
            other => return Err(bad(&format!("unexpected colour type {other:?}"))),
        };
        Ok(Self {
            rgba,
            width: frame.width,
            height: frame.height,
        })
    }
}

#[cfg(any(test, windows, target_os = "linux", target_os = "macos"))]
use menu::*;

mod menu {
    // Unused where there's no tray.
    #![cfg_attr(not(any(windows, target_os = "linux", target_os = "macos")), allow(dead_code))]

    use crate::TrayAction;

    /// Menu entry ids.
    pub const OPEN: &str = "open";
    pub const NEW_NOTE: &str = "new_note";
    pub const PASTE: &str = "paste";
    pub const COPY_LATEST: &str = "copy_latest";
    pub const QUIT: &str = "quit";

    pub fn menu_action(id: &str) -> Option<TrayAction> {
        match id {
            OPEN => Some(TrayAction::ShowWindow),
            NEW_NOTE => Some(TrayAction::NewNote),
            PASTE => Some(TrayAction::Paste),
            COPY_LATEST => Some(TrayAction::CopyLatest),
            QUIT => Some(TrayAction::Quit),
            _ => None,
        }
    }

    /// How much of the latest note the Copy entry shows.
    const PREVIEW_CHARS: usize = 28;

    /// "Copy latest", or the start of what it would copy: its first line,
    /// shortened. `&` is muda's mnemonic marker, so it's doubled.
    pub fn copy_label(latest: Option<&str>) -> String {
        let line = latest
            .and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()))
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "));
        let Some(line) = line else {
            return "Copy latest".into();
        };
        let mut preview: String = line.chars().take(PREVIEW_CHARS).collect();
        if line.chars().count() > PREVIEW_CHARS {
            // At a word break, unless that drops most of it.
            if let Some(space) = preview.rfind(' ').filter(|&i| i >= PREVIEW_CHARS / 2) {
                preview.truncate(space);
            }
            preview = format!("{}\u{2026}", preview.trim_end());
        }
        format!("Copy \u{201C}{}\u{201D}", preview.replace('&', "&&"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_ids_map_to_actions() {
        assert_eq!(menu_action(OPEN), Some(TrayAction::ShowWindow));
        assert_eq!(menu_action(NEW_NOTE), Some(TrayAction::NewNote));
        assert_eq!(menu_action(PASTE), Some(TrayAction::Paste));
        assert_eq!(menu_action(COPY_LATEST), Some(TrayAction::CopyLatest));
        assert_eq!(menu_action(QUIT), Some(TrayAction::Quit));
        assert_eq!(menu_action("other"), None);
    }

    #[test]
    fn copy_label_previews_the_first_line() {
        assert_eq!(copy_label(None), "Copy latest");
        assert_eq!(copy_label(Some("  \n ")), "Copy latest");
        assert_eq!(
            copy_label(Some("\n  milk  and\teggs\nbread")),
            "Copy \u{201C}milk and eggs\u{201D}"
        );
        assert_eq!(
            copy_label(Some("Shopping list: milk, eggs, bread, butter")),
            "Copy \u{201C}Shopping list: milk, eggs,\u{2026}\u{201D}"
        );
        // No space to break at.
        assert_eq!(
            copy_label(Some(&"x".repeat(40))),
            format!("Copy \u{201C}{}\u{2026}\u{201D}", "x".repeat(28))
        );
        assert_eq!(copy_label(Some("salt & pepper")), "Copy \u{201C}salt && pepper\u{201D}");
    }

    fn encode(color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, 2, 1);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(pixels).unwrap();
        out
    }

    #[test]
    fn decodes_rgba_png() {
        let image = TrayImage::from_png(&encode(png::ColorType::Rgba, &[1, 2, 3, 4, 5, 6, 7, 8])).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(image.rgba, [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn expands_grey_alpha_png() {
        let image = TrayImage::from_png(&encode(png::ColorType::GrayscaleAlpha, &[255, 128, 0, 0])).unwrap();
        assert_eq!(image.rgba, [255, 255, 255, 128, 0, 0, 0, 0]);
    }

    #[test]
    fn rejects_garbage() {
        assert!(TrayImage::from_png(b"not a png").is_err());
    }
}
