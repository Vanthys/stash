#ifndef RUNNER_SYSTEM_ACCENT_H_
#define RUNNER_SYSTEM_ACCENT_H_

#include <flutter_linux/flutter_linux.h>

// The desktop's accent colour over the `stash/system_colors` channel (see
// lib/src/core/services/system_colors.dart): `getAccentColor` answers with
// 0xAARRGGBB or null, and `accentChanged` sends the same whenever it changes.
//
// Read from the freedesktop settings portal (org.freedesktop.appearance
// accent-color), which GNOME, KDE and others set and signal changes of. Where
// the portal has none, falls back to the GTK theme's accent, if it names one,
// and follows changes to the user's gtk.css, which GTK itself reads only at
// startup: theming tools like noctalia rewrite it instead of using the portal.

// Opens the channel on |view|'s engine.
void system_accent_attach(FlView* view);

#endif  // RUNNER_SYSTEM_ACCENT_H_
