#include "window_chrome.h"

#include <dwmapi.h>
#include <flutter/standard_method_codec.h>

#include <map>
#include <string>

using flutter::EncodableList;
using flutter::EncodableMap;
using flutter::EncodableValue;

namespace {

const std::map<std::string, WPARAM> kResizeEdges = {
    {"top", HTTOP},          {"bottom", HTBOTTOM},
    {"left", HTLEFT},        {"right", HTRIGHT},
    {"topLeft", HTTOPLEFT},  {"topRight", HTTOPRIGHT},
    {"bottomLeft", HTBOTTOMLEFT}, {"bottomRight", HTBOTTOMRIGHT},
};

}  // namespace

WindowChrome::WindowChrome(HWND window, flutter::BinaryMessenger* messenger)
    : window_(window),
      channel_(std::make_unique<flutter::MethodChannel<EncodableValue>>(
          messenger, "stash/window",
          &flutter::StandardMethodCodec::GetInstance())) {
  maximized_ = IsZoomed(window_);
  channel_->SetMethodCallHandler([this](const auto& call, auto result) {
    const std::string& method = call.method_name();
    if (method == "getInfo") {
      result->Success(EncodableMap{
          {EncodableValue("supported"), EncodableValue(true)},
          // The side and bottom borders stay native; the top one is gone with
          // the caption and Flutter's child window covers where it was.
          {EncodableValue("resizeEdges"),
           EncodableValue(EncodableList{EncodableValue("top")})},
          {EncodableValue("maximized"), EncodableValue(maximized_)},
      });
    } else if (method == "setCustomFrame") {
      const auto* on = std::get_if<bool>(call.arguments());
      SetCustomFrame(on != nullptr && *on);
      result->Success();
    } else if (method == "startDrag") {
      StartNativeDrag(HTCAPTION);
      result->Success();
    } else if (method == "startResize") {
      const auto* edge = std::get_if<std::string>(call.arguments());
      auto hit = edge ? kResizeEdges.find(*edge) : kResizeEdges.end();
      if (hit == kResizeEdges.end()) {
        result->Error("bad_args", "Unknown resize edge");
        return;
      }
      StartNativeDrag(hit->second);
      result->Success();
    } else if (method == "minimize") {
      ShowWindow(window_, SW_MINIMIZE);
      result->Success();
    } else if (method == "toggleMaximize") {
      ShowWindow(window_, IsZoomed(window_) ? SW_RESTORE : SW_MAXIMIZE);
      result->Success();
    } else if (method == "close") {
      PostMessage(window_, WM_CLOSE, 0, 0);
      result->Success();
    } else if (method == "showWindowMenu") {
      ShowWindowMenu();
      result->Success();
    } else {
      result->NotImplemented();
    }
  });
}

std::optional<LRESULT> WindowChrome::HandleMessage(HWND hwnd, UINT message,
                                                   WPARAM wparam,
                                                   LPARAM lparam) {
  switch (message) {
    case WM_NCCALCSIZE: {
      if (!custom_frame_ || !wparam) break;
      auto* params = reinterpret_cast<NCCALCSIZE_PARAMS*>(lparam);
      const LONG top = params->rgrc[0].top;
      DefWindowProc(hwnd, message, wparam, lparam);
      // Keep the default side and bottom borders, drop the caption.
      params->rgrc[0].top = top;
      if (IsZoomed(hwnd)) {
        // A maximized window hangs over the monitor edge by its frame.
        const UINT dpi = GetDpiForWindow(hwnd);
        params->rgrc[0].top += GetSystemMetricsForDpi(SM_CYFRAME, dpi) +
                               GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
      }
      return 0;
    }
    case WM_SIZE:
      if (wparam != SIZE_MINIMIZED && maximized_ != (wparam == SIZE_MAXIMIZED)) {
        maximized_ = wparam == SIZE_MAXIMIZED;
        SendState();
      }
      break;
    case WM_ACTIVATE: {
      const bool focused = LOWORD(wparam) != WA_INACTIVE;
      if (focused != focused_) {
        focused_ = focused;
        SendState();
      }
      break;
    }
  }
  return std::nullopt;
}

void WindowChrome::SetCustomFrame(bool on) {
  if (on == custom_frame_) return;
  custom_frame_ = on;
  // A 1px frame keeps the DWM shadow and, on Windows 11, the rounded corners.
  const MARGINS margins = {0, 0, on ? 1 : 0, 0};
  DwmExtendFrameIntoClientArea(window_, &margins);
  SetWindowPos(window_, nullptr, 0, 0, 0, 0,
               SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER |
                   SWP_NOACTIVATE);
}

void WindowChrome::StartNativeDrag(WPARAM hit) {
  POINT cursor;
  GetCursorPos(&cursor);
  // Flutter's view holds the mouse capture from the press.
  ReleaseCapture();
  SendMessage(window_, WM_NCLBUTTONDOWN, hit, MAKELPARAM(cursor.x, cursor.y));
}

void WindowChrome::ShowWindowMenu() {
  HMENU menu = GetSystemMenu(window_, FALSE);
  if (menu == nullptr) return;
  const bool zoomed = IsZoomed(window_);
  auto enable = [menu](UINT item, bool enabled) {
    EnableMenuItem(menu, item, MF_BYCOMMAND | (enabled ? MF_ENABLED : MF_GRAYED));
  };
  enable(SC_RESTORE, zoomed);
  enable(SC_MOVE, !zoomed);
  enable(SC_SIZE, !zoomed);
  enable(SC_MINIMIZE, true);
  enable(SC_MAXIMIZE, !zoomed);
  enable(SC_CLOSE, true);
  POINT cursor;
  GetCursorPos(&cursor);
  const UINT command = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON,
                                      cursor.x, cursor.y, 0, window_, nullptr);
  if (command != 0) PostMessage(window_, WM_SYSCOMMAND, command, 0);
}

void WindowChrome::SendState() {
  channel_->InvokeMethod(
      "stateChanged",
      std::make_unique<EncodableValue>(EncodableMap{
          {EncodableValue("maximized"), EncodableValue(maximized_)},
          {EncodableValue("focused"), EncodableValue(focused_)},
      }));
}
