//! Windows, Linux (StatusNotifierItem through ksni) and macOS.

use std::cell::RefCell;
use std::sync::{Mutex, Once};

use tray_icon::menu::{IconMenuItem, IsMenuItem, Menu, MenuEvent, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::{
    COPY_LATEST, MenuIcons, NEW_NOTE, OPEN, PASTE, QUIT, TrayAction, TrayError, TrayImage, copy_label, menu_action,
};

struct Entries {
    open: IconMenuItem,
    new_note: IconMenuItem,
    paste: IconMenuItem,
    copy: IconMenuItem,
    quit: IconMenuItem,
}

struct Tray {
    icon: TrayIcon,
    entries: Entries,
}

type OnAction = Box<dyn Fn(TrayAction) + Send + Sync>;

/// Where events go. tray-icon and muda keep their handlers in a `OnceCell`,
/// so those are installed once, forwarding here, and only this is replaced.
static ON_ACTION: Mutex<Option<OnAction>> = Mutex::new(None);
static INSTALL_HANDLERS: Once = Once::new();

fn emit(action: TrayAction) {
    if let Some(on_action) = ON_ACTION.lock().unwrap().as_ref() {
        on_action(action);
    }
}

fn install_handlers() {
    INSTALL_HANDLERS.call_once(|| {
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(|event: MenuEvent| {
            if let Some(action) = menu_action(event.id.as_ref()) {
                emit(action);
            }
        })));
        TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                emit(TrayAction::ToggleWindow);
            }
        }));
    });
}

thread_local! {
    // `TrayIcon` isn't `Send`; it lives on the main thread.
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

fn err(e: impl std::fmt::Display) -> TrayError {
    TrayError(e.to_string())
}

fn icon(image: TrayImage) -> Result<Icon, TrayError> {
    Icon::from_rgba(image.rgba, image.width, image.height).map_err(err)
}

/// Whether the desktop shows tray icons. On Linux that needs a
/// StatusNotifier host, which GNOME only has with the AppIndicator extension;
/// without one the icon would silently never show.
pub fn available() -> bool {
    #[cfg(target_os = "linux")]
    {
        sni_host_running().unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

#[cfg(target_os = "linux")]
fn sni_host_running() -> zbus::Result<bool> {
    let connection = zbus::blocking::Connection::session()?;
    let dbus = zbus::blocking::fdo::DBusProxy::new(&connection)?;
    Ok(dbus.name_has_owner("org.kde.StatusNotifierWatcher".try_into()?)?)
}

/// Shows the icon, replacing one already shown. `template` lets macOS tint a
/// black icon to match the menu bar; elsewhere it's ignored. `show_copy`
/// includes "Copy latest" in the menu.
pub fn start(
    image: TrayImage,
    template: bool,
    tooltip: &str,
    menu_icons: MenuIcons,
    show_copy: bool,
    on_action: impl Fn(TrayAction) + Send + Sync + 'static,
) -> Result<(), TrayError> {
    stop();
    let entry = |id: &str, text: &str| IconMenuItem::with_id(id, text, true, None, None);
    let entries = Entries {
        open: entry(OPEN, "Open Stash"),
        new_note: entry(NEW_NOTE, "New note"),
        paste: entry(PASTE, "Paste from clipboard"),
        // Enabled once there's something to copy.
        copy: IconMenuItem::with_id(COPY_LATEST, copy_label(None), false, None, None),
        quit: entry(QUIT, "Quit Stash"),
    };
    let menu = build_menu(&entries, show_copy)?;
    apply_menu_icons(&entries, menu_icons);

    let image = icon(image)?;
    let builder = TrayIconBuilder::new();
    #[cfg(target_os = "macos")]
    let builder = if template {
        builder.with_icon_templated(image)
    } else {
        builder.with_icon(image)
    };
    #[cfg(not(target_os = "macos"))]
    let builder = {
        let _ = template;
        builder.with_icon(image)
    };
    let icon = builder
        .with_tooltip(tooltip)
        .with_menu(Box::new(menu))
        // A click on the icon shows the window, except on macOS, where
        // status items open their menu.
        .with_menu_on_left_click(cfg!(target_os = "macos"))
        .build()
        .map_err(err)?;

    install_handlers();
    *ON_ACTION.lock().unwrap() = Some(Box::new(on_action));
    TRAY.with(|tray| *tray.borrow_mut() = Some(Tray { icon, entries }));
    Ok(())
}

/// The menu, with or without "Copy latest". Entries keep their text and
/// state when it's rebuilt.
fn build_menu(entries: &Entries, show_copy: bool) -> Result<Menu, TrayError> {
    let separator = PredefinedMenuItem::separator();
    let bottom = PredefinedMenuItem::separator();
    let mut items: Vec<&dyn IsMenuItem> = vec![&entries.open, &separator, &entries.new_note, &entries.paste];
    if show_copy {
        items.push(&entries.copy);
    }
    items.extend([&bottom as &dyn IsMenuItem, &entries.quit]);
    let menu = Menu::with_items(&items).map_err(err)?;
    #[cfg(windows)]
    bold_first_entry(&menu);
    Ok(menu)
}

/// Adds or removes "Copy latest", keeping the icon.
pub fn set_show_copy(show: bool) -> Result<(), TrayError> {
    TRAY.with(|tray| {
        let tray = tray.borrow();
        let Some(tray) = tray.as_ref() else {
            return Ok(());
        };
        tray.icon.set_menu(Some(Box::new(build_menu(&tray.entries, show)?)));
        Ok(())
    })
}

/// Windows shows a menu's default entry, what clicking the icon does, in bold.
#[cfg(windows)]
fn bold_first_entry(menu: &Menu) {
    use tray_icon::menu::ContextMenu;
    use windows_sys::Win32::UI::WindowsAndMessaging::SetMenuDefaultItem;
    // SAFETY: the menu handle is muda's and alive for the call; 0 by
    // position is the first entry.
    unsafe { SetMenuDefaultItem(menu.hpopupmenu() as _, 0, 1) };
}

fn apply_menu_icons(entries: &Entries, icons: MenuIcons) {
    #[cfg(target_os = "linux")]
    {
        // The desktop's own icon theme, which matches its menus.
        use tray_icon::menu::NativeIcon;
        let _ = icons;
        for (entry, name) in [
            (&entries.open, "view-restore-symbolic"),
            (&entries.new_note, "document-new-symbolic"),
            (&entries.paste, "edit-paste-symbolic"),
            (&entries.copy, "edit-copy-symbolic"),
            (&entries.quit, "application-exit-symbolic"),
        ] {
            entry.set_native_icon(Some(NativeIcon::Raw(name.into())));
        }
    }
    #[cfg(not(target_os = "linux"))]
    for (entry, image) in [
        (&entries.open, icons.open),
        (&entries.new_note, icons.new_note),
        (&entries.paste, icons.paste),
        (&entries.copy, icons.copy),
        (&entries.quit, icons.quit),
    ] {
        let image =
            image.and_then(|image| tray_icon::menu::Icon::from_rgba(image.rgba, image.width, image.height).ok());
        // macOS tints a template to the menu, as it does its own icons.
        #[cfg(target_os = "macos")]
        entry.set_icon_templated(image);
        #[cfg(not(target_os = "macos"))]
        entry.set_icon(image);
    }
}

pub fn set_icon(image: TrayImage, template: bool) -> Result<(), TrayError> {
    let icon = icon(image)?;
    TRAY.with(|tray| {
        let tray = tray.borrow();
        let Some(tray) = tray.as_ref() else {
            return Ok(());
        };
        #[cfg(target_os = "macos")]
        if template {
            return tray.icon.set_icon_templated(Some(icon)).map_err(err);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = template;
        tray.icon.set_icon(Some(icon)).map_err(err)
    })
}

/// Redraws the menu's icons, e.g. after the system switched to dark mode.
pub fn set_menu_icons(icons: MenuIcons) {
    TRAY.with(|tray| {
        if let Some(tray) = tray.borrow().as_ref() {
            apply_menu_icons(&tray.entries, icons);
        }
    });
}

/// What "Copy latest" would copy, or None when there's nothing.
pub fn set_latest(text: Option<&str>) {
    TRAY.with(|tray| {
        if let Some(tray) = tray.borrow().as_ref() {
            tray.entries.copy.set_text(copy_label(text));
            tray.entries
                .copy
                .set_enabled(text.is_some_and(|t| !t.trim().is_empty()));
        }
    });
}

/// Removes the icon. Does nothing if there's none.
pub fn stop() {
    *ON_ACTION.lock().unwrap() = None;
    TRAY.with(|tray| tray.borrow_mut().take());
}
