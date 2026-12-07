//! The desktop tray icon (`stash-tray`). Everything that touches the icon is
//! `#[frb(sync)]`: it has to run on the platform's main thread, which is
//! where Flutter runs Dart. Other calls run on a worker thread.

use std::sync::Mutex;

use flutter_rust_bridge::frb;

use super::ApiError;
use crate::frb_generated::StreamSink;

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

impl From<stash_tray::TrayAction> for TrayAction {
    fn from(action: stash_tray::TrayAction) -> Self {
        match action {
            stash_tray::TrayAction::ShowWindow => Self::ShowWindow,
            stash_tray::TrayAction::ToggleWindow => Self::ToggleWindow,
            stash_tray::TrayAction::NewNote => Self::NewNote,
            stash_tray::TrayAction::Paste => Self::Paste,
            stash_tray::TrayAction::CopyLatest => Self::CopyLatest,
            stash_tray::TrayAction::Quit => Self::Quit,
        }
    }
}

/// PNGs for the menu entries, drawn to match the menu. Empty for none.
/// Linux uses the desktop's icon theme instead.
#[derive(Debug, Clone, Default)]
pub struct TrayMenuIcons {
    pub open: Vec<u8>,
    pub new_note: Vec<u8>,
    pub paste: Vec<u8>,
    pub copy: Vec<u8>,
    pub quit: Vec<u8>,
}

impl TrayMenuIcons {
    fn decode(&self) -> stash_tray::MenuIcons {
        let one = |png: &Vec<u8>| {
            (!png.is_empty())
                .then(|| stash_tray::TrayImage::from_png(png).ok())
                .flatten()
        };
        stash_tray::MenuIcons {
            open: one(&self.open),
            new_note: one(&self.new_note),
            paste: one(&self.paste),
            copy: one(&self.copy),
            quit: one(&self.quit),
        }
    }
}

impl From<stash_tray::TrayError> for ApiError {
    fn from(e: stash_tray::TrayError) -> Self {
        ApiError { message: e.0 }
    }
}

static SINK: Mutex<Option<StreamSink<TrayAction>>> = Mutex::new(None);

/// Sends what the user picks in the tray to `sink`, replacing any earlier one.
pub fn tray_actions(sink: StreamSink<TrayAction>) {
    *SINK.lock().unwrap() = Some(sink);
}

/// Whether this desktop shows tray icons.
#[frb(sync)]
pub fn tray_available() -> bool {
    stash_tray::available()
}

/// Shows the icon, a PNG. `template` lets macOS tint it to the menu bar.
/// `show_copy` includes "Copy latest" in the menu.
#[frb(sync)]
pub fn tray_start(
    png: Vec<u8>,
    template: bool,
    tooltip: String,
    menu_icons: TrayMenuIcons,
    show_copy: bool,
) -> Result<(), ApiError> {
    let image = stash_tray::TrayImage::from_png(&png)?;
    stash_tray::start(image, template, &tooltip, menu_icons.decode(), show_copy, |action| {
        if let Some(sink) = SINK.lock().unwrap().as_ref() {
            let _ = sink.add(action.into());
        }
    })?;
    Ok(())
}

#[frb(sync)]
pub fn tray_set_icon(png: Vec<u8>, template: bool) -> Result<(), ApiError> {
    stash_tray::set_icon(stash_tray::TrayImage::from_png(&png)?, template)?;
    Ok(())
}

/// Redraws the menu's icons, e.g. after the system switched to dark mode.
#[frb(sync)]
pub fn tray_set_menu_icons(menu_icons: TrayMenuIcons) {
    stash_tray::set_menu_icons(menu_icons.decode());
}

/// The text "Copy latest" would copy, shown as a preview. None disables it.
#[frb(sync)]
pub fn tray_set_latest(text: Option<String>) {
    stash_tray::set_latest(text.as_deref());
}

/// Adds or removes "Copy latest" from the menu.
#[frb(sync)]
pub fn tray_set_show_copy(show: bool) -> Result<(), ApiError> {
    stash_tray::set_show_copy(show)?;
    Ok(())
}

#[frb(sync)]
pub fn tray_stop() {
    stash_tray::stop();
}
