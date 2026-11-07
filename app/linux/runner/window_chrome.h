#ifndef RUNNER_WINDOW_CHROME_H_
#define RUNNER_WINDOW_CHROME_H_

#include <flutter_linux/flutter_linux.h>
#include <gtk/gtk.h>

// Backs the app-drawn title bar over the `stash/window` channel (see
// lib/src/core/services/window_chrome.dart). Also shows and hides the window
// for the tray, and can hide it instead of closing.

// Sets up the window's title bar. Call before the window is realized: GTK
// can't switch to client-side decorations afterwards.
void window_chrome_setup(GtkWindow* window);

// Opens the channel on |view|'s engine.
void window_chrome_attach(FlView* view);

#endif  // RUNNER_WINDOW_CHROME_H_
