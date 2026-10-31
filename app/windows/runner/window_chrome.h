#ifndef RUNNER_WINDOW_CHROME_H_
#define RUNNER_WINDOW_CHROME_H_

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>
#include <windows.h>

#include <memory>
#include <optional>

// Backs the app-drawn title bar over the `stash/window` channel (see
// lib/src/core/services/window_chrome.dart). With the custom frame on, the
// caption is removed and the client area extends to the top of the window;
// the side and bottom resize borders stay native.
class WindowChrome {
 public:
  WindowChrome(HWND window, flutter::BinaryMessenger* messenger);

  // Returns a result when the message is fully handled here.
  std::optional<LRESULT> HandleMessage(HWND hwnd, UINT message, WPARAM wparam,
                                       LPARAM lparam);

 private:
  void SetCustomFrame(bool on);
  // Hands the press to the native move or size loop. |hit| is HTCAPTION, HTTOP, ...
  void StartNativeDrag(WPARAM hit);
  void ShowWindowMenu();
  void SendState();

  HWND window_;
  bool custom_frame_ = false;
  bool maximized_ = false;
  bool focused_ = true;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> channel_;
};

#endif  // RUNNER_WINDOW_CHROME_H_
