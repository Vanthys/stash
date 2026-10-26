#ifndef RUNNER_APP_ICON_H_
#define RUNNER_APP_ICON_H_

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>
#include <windows.h>

#include <memory>
#include <thread>

// Switches the app icon over the `stash/app_icon` channel (see
// lib/src/core/services/app_icon.dart): the window's own icon, which the
// taskbar shows, and the icon of every shortcut to this .exe on the desktop,
// in the Start menu and pinned to the taskbar. The .exe's own icon is fixed
// at build time, so it stays the default.
class AppIcon {
 public:
  AppIcon(HWND window, flutter::BinaryMessenger* messenger);
  ~AppIcon();

 private:
  // |resource_id| is one of the IDs in app_icons.h.
  void Set(int resource_id);

  HWND window_;
  HICON big_icon_ = nullptr;
  HICON small_icon_ = nullptr;
  // Rewrites shortcuts off the UI thread; joined before the next and on exit.
  std::thread shortcuts_;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> channel_;
};

#endif  // RUNNER_APP_ICON_H_
