//! Platforms without a tray (Android, iOS): nothing is shown.

use crate::{MenuIcons, TrayAction, TrayError, TrayImage};

pub fn available() -> bool {
    false
}

pub fn start(
    _icon: TrayImage,
    _template: bool,
    _tooltip: &str,
    _menu_icons: MenuIcons,
    _show_copy: bool,
    _on_action: impl Fn(TrayAction) + Send + Sync + 'static,
) -> Result<(), TrayError> {
    Err(TrayError("no tray on this platform".into()))
}

pub fn set_icon(_icon: TrayImage, _template: bool) -> Result<(), TrayError> {
    Ok(())
}

pub fn set_menu_icons(_icons: MenuIcons) {}

pub fn set_show_copy(_show: bool) -> Result<(), TrayError> {
    Ok(())
}

pub fn set_latest(_text: Option<&str>) {}

pub fn stop() {}
