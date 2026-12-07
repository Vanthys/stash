#ifndef RUNNER_APP_ICON_H_
#define RUNNER_APP_ICON_H_

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>
#include <windows.h>

#include <filesystem>
#include <functional>
#include <memory>
#include <string>
#include <thread>
#include <vector>

// Switches the app icon over the `stash/app_icon` channel (see
// lib/src/core/services/app_icon.dart): the window's own icon, which the
// taskbar shows, and the icon of every shortcut to this .exe on the desktop,
// in the Start menu and pinned to the taskbar. In the portable build that
// includes shortcuts to its launcher, and the window's relaunch icon, which
// pins take theirs from (see shell_integration.h). Pre-made icons are
// resources of the .exe; icons drawn by Dart are written to %LOCALAPPDATA%
// for the shortcuts to point at. The .exe's own icon is fixed at build time,
// so it stays the default.
class AppIcon {
 public:
  AppIcon(HWND window, flutter::BinaryMessenger* messenger);
  ~AppIcon();

 private:
  // |resource_id| is one of the IDs in app_icons.h.
  void Set(int resource_id);

  // |ico| is a whole .ico file and |name| the colour it's drawn in, which
  // names the file: Explorer caches icons by path. Returns false if the file
  // couldn't be written.
  bool SetImage(const std::string& name, const std::vector<uint8_t>& ico);

  // Shows the icon |load| returns for a pixel size on the window.
  void ApplyWindowIcon(const std::function<HICON(int)>& load);

  void UpdateShortcutsLater(const std::filesystem::path& icon_file, int index);

  HWND window_;
  HICON big_icon_ = nullptr;
  HICON small_icon_ = nullptr;
  // Rewrites shortcuts off the UI thread; joined before the next and on exit.
  std::thread shortcuts_;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> channel_;
};

#endif  // RUNNER_APP_ICON_H_
