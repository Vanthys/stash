#include "window_chrome.h"

#include <dwmapi.h>
#include <flutter/standard_method_codec.h>

#include <map>
#include <string>

#include "shell_integration.h"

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

// Whether the taskbar uses the light theme, so its tray icons should be dark.
bool TaskbarIsLight() {
  DWORD light = 0;
  DWORD size = sizeof(light);
  return RegGetValue(HKEY_CURRENT_USER,
                     L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
                     L"SystemUsesLightTheme", RRF_RT_REG_DWORD, nullptr, &light,
                     &size) == ERROR_SUCCESS &&
         light != 0;
}

// uxtheme's undocumented menu theming, by ordinal. Null before Windows 10
// 1809, where the ordinals meant something else.
FARPROC MenuThemeFunction(WORD ordinal) {
  using RtlGetVersion = LONG(WINAPI*)(OSVERSIONINFOW*);
  static const bool supported = [] {
    auto get_version = reinterpret_cast<RtlGetVersion>(
        GetProcAddress(GetModuleHandle(L"ntdll.dll"), "RtlGetVersion"));
    OSVERSIONINFOW version = {sizeof(version)};
    return get_version != nullptr && get_version(&version) == 0 &&
           version.dwBuildNumber >= 17763;
  }();
  static const HMODULE uxtheme =
      supported ? LoadLibraryEx(L"uxtheme.dll", nullptr,
                                LOAD_LIBRARY_SEARCH_SYSTEM32)
                : nullptr;
  return uxtheme != nullptr ? GetProcAddress(uxtheme, MAKEINTRESOURCEA(ordinal))
                            : nullptr;
}

void FlushMenuThemes() {
  using Flush = void(WINAPI*)();
  if (auto flush = reinterpret_cast<Flush>(MenuThemeFunction(136))) flush();
}

constexpr UINT_PTR kShowTimer = 1;
constexpr UINT kShowTimeoutMs = 300;
// From pressing on the tray icon to the click arriving.
constexpr ULONGLONG kClickGraceMs = 600;

}  // namespace

void WindowChrome::FollowSystemMenuTheme() {
  // SetPreferredAppMode(AllowDark); AllowDarkModeForApp(true) on 1809.
  using SetPreferredAppMode = int(WINAPI*)(int);
  if (auto set_mode =
          reinterpret_cast<SetPreferredAppMode>(MenuThemeFunction(135))) {
    set_mode(1);
    FlushMenuThemes();
  }
}

UINT WindowChrome::ActivateMessage() {
  static const UINT message = RegisterWindowMessage(L"stash.activate");
  return message;
}

WindowChrome::WindowChrome(HWND window, flutter::BinaryMessenger* messenger,
                           FrameRequest request_frame)
    : window_(window),
      request_frame_(std::move(request_frame)),
      channel_(std::make_unique<flutter::MethodChannel<EncodableValue>>(
          messenger, "stash/window",
          &flutter::StandardMethodCodec::GetInstance())) {
  maximized_ = IsZoomed(window_);
  taskbar_light_ = TaskbarIsLight();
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
          {EncodableValue("visible"), EncodableValue(visible_)},
          {EncodableValue("taskbarLight"), EncodableValue(taskbar_light_)},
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
    } else if (method == "setHideOnClose") {
      const auto* on = std::get_if<bool>(call.arguments());
      hide_on_close_ = on != nullptr && *on;
      result->Success();
    } else if (method == "show") {
      Show();
      result->Success();
    } else if (method == "setBackgroundColor") {
      // ARGB; Dart sends small ints as int32 and larger ones as int64.
      int64_t argb = 0;
      if (const auto* as_int32 = std::get_if<int32_t>(call.arguments())) {
        argb = static_cast<uint32_t>(*as_int32);
      } else if (const auto* as_int64 = std::get_if<int64_t>(call.arguments())) {
        argb = *as_int64;
      }
      SetBackground(RGB((argb >> 16) & 0xFF, (argb >> 8) & 0xFF, argb & 0xFF));
      result->Success();
    } else if (method == "toggle") {
      Toggle();
      result->Success();
    } else if (method == "hide") {
      ShowWindow(window_, SW_HIDE);
      result->Success();
    } else if (method == "quit") {
      hide_on_close_ = false;
      PostMessage(window_, WM_CLOSE, 0, 0);
      result->Success();
    } else if (method == "setStartMenuShortcut") {
      // False outside the portable build, which has no Start menu entry.
      const auto* on = std::get_if<bool>(call.arguments());
      result->Success(EncodableValue(
          on != nullptr && shell_integration::SetStartMenuShortcut(window_, *on)));
    } else if (method == "showWindowMenu") {
      ShowWindowMenu();
      result->Success();
    } else {
      result->NotImplemented();
    }
  });
}

bool WindowChrome::InterceptClose() {
  if (!hide_on_close_) return false;
  ShowWindow(window_, SW_HIDE);
  return true;
}

std::optional<LRESULT> WindowChrome::HandleMessage(HWND hwnd, UINT message,
                                                   WPARAM wparam,
                                                   LPARAM lparam) {
  if (message == ActivateMessage()) {
    Show();
    return 0;
  }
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
      if (!focused) deactivated_at_ = GetTickCount64();
      if (focused != focused_) {
        focused_ = focused;
        SendState();
      }
      break;
    }
    case WM_TIMER:
      if (wparam == kShowTimer) {
        if (show_pending_) FinishShow();
        return 0;
      }
      break;
    case WM_SHOWWINDOW:
      if (visible_ != (wparam != FALSE)) {
        visible_ = wparam != FALSE;
        SendState();
      }
      break;
    case WM_SETTINGCHANGE:
      if (lparam != 0 &&
          wcscmp(reinterpret_cast<const wchar_t*>(lparam),
                 L"ImmersiveColorSet") == 0) {
        // Menus pick up a changed dark or light mode.
        FlushMenuThemes();
        if (taskbar_light_ != TaskbarIsLight()) {
          taskbar_light_ = !taskbar_light_;
          SendState();
        }
      }
      break;
  }
  return std::nullopt;
}

void WindowChrome::SetBackground(COLORREF color) {
  HBRUSH brush = CreateSolidBrush(color);
  SetClassLongPtr(window_, GCLP_HBRBACKGROUND,
                  reinterpret_cast<LONG_PTR>(brush));
  // Flutter's view, which covers the whole client area.
  if (HWND view = GetWindow(window_, GW_CHILD)) {
    SetClassLongPtr(view, GCLP_HBRBACKGROUND,
                    reinterpret_cast<LONG_PTR>(brush));
  }
  if (background_ != nullptr) DeleteObject(background_);
  background_ = brush;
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

void WindowChrome::Show() {
  if (IsWindowVisible(window_) || !request_frame_) {
    FinishShow();
    return;
  }
  if (show_pending_) return;
  show_pending_ = true;
  // In case no frame comes, e.g. while Flutter isn't drawing at all.
  SetTimer(window_, kShowTimer, kShowTimeoutMs, nullptr);
  request_frame_([this] {
    if (show_pending_) FinishShow();
  });
}

void WindowChrome::FinishShow() {
  if (show_pending_) {
    show_pending_ = false;
    KillTimer(window_, kShowTimer);
  }
  ShowWindow(window_, IsIconic(window_) ? SW_RESTORE : SW_SHOW);
  SetForegroundWindow(window_);
}

void WindowChrome::Toggle() {
  const bool shown = IsWindowVisible(window_) && !IsIconic(window_);
  const bool in_front = GetForegroundWindow() == window_ ||
                        GetTickCount64() - deactivated_at_ < kClickGraceMs;
  if (shown && in_front) {
    ShowWindow(window_, SW_HIDE);
  } else {
    Show();
  }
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
          {EncodableValue("visible"), EncodableValue(visible_)},
          {EncodableValue("taskbarLight"), EncodableValue(taskbar_light_)},
      }));
}
