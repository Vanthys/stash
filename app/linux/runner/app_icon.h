#ifndef RUNNER_APP_ICON_H_
#define RUNNER_APP_ICON_H_

#include <flutter_linux/flutter_linux.h>
#include <gtk/gtk.h>

// Switches the app icon over the `stash/app_icon` channel (see
// lib/src/core/services/app_icon.dart): to a pre-made one from the Flutter
// assets, or to PNG data Dart drew in the system accent.
//
// Wayland compositors and most launchers ignore the window's icon: they look
// up the .desktop file named after the app ID and take its icon from the icon
// theme. So besides the window icon, this installs the chosen icon into the
// user's hicolor theme and, unless a package already provides one, a .desktop
// file for the running binary.

// Opens the channel on |view|'s engine, for |window|.
void app_icon_attach(FlView* view, GtkWindow* window);

#endif  // RUNNER_APP_ICON_H_
