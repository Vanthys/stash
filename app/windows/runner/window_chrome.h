#ifndef RUNNER_WINDOW_CHROME_H_
#define RUNNER_WINDOW_CHROME_H_

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>
#include <windows.h>

#include <functional>
#include <memory>
#include <optional>

// Backs the app-drawn title bar over the `stash/window` channel (see
// lib/src/core/services/window_chrome.dart). With the custom frame on, the
// caption is removed and the client area extends to the top of the window;
// the side and bottom resize borders stay native. Also shows and hides the
// window for the tray, and can hide it instead of closing.
class WindowChrome {
 public:
  // Asks Flutter for a fresh frame and calls back once it's on screen.
  using FrameRequest = std::function<void(std::function<void()>)>;

  WindowChrome(HWND window, flutter::BinaryMessenger* messenger,
               FrameRequest request_frame);

  // Posted by a second instance to the running one's window, to show it.
  static UINT ActivateMessage();

  // Lets popup menus, the tray's and the window menu, follow the system's
  // dark or light mode, as Electron apps do. Call once at startup.
  static void FollowSystemMenuTheme();

  // Hides the window if closing it should only hide it. Called before
  // Flutter sees WM_CLOSE, which would otherwise end the app.
  bool InterceptClose();

  // Returns a result when the message is fully handled here.
  std::optional<LRESULT> HandleMessage(HWND hwnd, UINT message, WPARAM wparam,
                                       LPARAM lparam);

 private:
  // Shows the window and brings it to the front. A hidden one waits for a
  // fresh frame first, as at startup: Flutter draws nothing while it's
  // hidden, and showing it at once flashes the empty window.
  void Show();
  void FinishShow();
  // The tray icon's click: hides the window if it was in front, else shows
  // it, also when it's open behind others.
  void Toggle();
  // Paints what shows before Flutter's first frame after showing the window,
  // in the app's background colour instead of white.
  void SetBackground(COLORREF color);
  void SetCustomFrame(bool on);
  // Hands the press to the native move or size loop. |hit| is HTCAPTION, HTTOP, ...
  void StartNativeDrag(WPARAM hit);
  void ShowWindowMenu();
  void SendState();

  HWND window_;
  bool custom_frame_ = false;
  bool maximized_ = false;
  bool focused_ = true;
  bool visible_ = false;
  bool hide_on_close_ = false;
  bool taskbar_light_ = false;
  bool show_pending_ = false;
  // When the window last lost focus. Clicking the tray takes focus first, so
  // a click just after this means the window was in front.
  ULONGLONG deactivated_at_ = 0;
  FrameRequest request_frame_;
  // Shared with the window classes, so it lives as long as the process.
  HBRUSH background_ = nullptr;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> channel_;
};

#endif  // RUNNER_WINDOW_CHROME_H_
