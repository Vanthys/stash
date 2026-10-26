#include "app_icon.h"

#include <flutter/standard_method_codec.h>
#include <shlobj.h>
#include <wrl/client.h>

#include <filesystem>
#include <string>
#include <system_error>

#include "app_icons.h"

using flutter::EncodableValue;
using Microsoft::WRL::ComPtr;
namespace fs = std::filesystem;

namespace {

// Empty if the folder doesn't exist.
fs::path KnownFolder(REFKNOWNFOLDERID id) {
  PWSTR path = nullptr;
  fs::path result;
  if (SUCCEEDED(SHGetKnownFolderPath(id, 0, nullptr, &path))) {
    result = path;
  }
  CoTaskMemFree(path);
  return result;
}

// Returns whether |lnk| pointed at |exe| and was changed.
bool UpdateShortcut(const fs::path& lnk, const fs::path& exe, int resource_id) {
  ComPtr<IShellLinkW> link;
  ComPtr<IPersistFile> file;
  if (FAILED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER,
                              IID_PPV_ARGS(&link))) ||
      FAILED(link.As(&file)) || FAILED(file->Load(lnk.c_str(), STGM_READ))) {
    return false;
  }
  std::error_code error;
  wchar_t target[MAX_PATH];
  if (link->GetPath(target, MAX_PATH, nullptr, 0) != S_OK ||
      !fs::equivalent(target, exe, error)) {
    return false;
  }
  wchar_t icon[MAX_PATH];
  int index = 0;
  // A negative index names a resource ID rather than a position.
  if (SUCCEEDED(link->GetIconLocation(icon, MAX_PATH, &index)) &&
      index == -resource_id && fs::equivalent(icon, exe, error)) {
    return false;
  }
  if (FAILED(link->SetIconLocation(exe.c_str(), -resource_id)) ||
      FAILED(file->Save(lnk.c_str(), TRUE))) {
    return false;
  }
  SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, lnk.c_str(), nullptr);
  return true;
}

// Points every shortcut to |exe| at the icon |resource_id|. Shortcuts the
// user can't write, such as all-users ones, are left alone.
void UpdateShortcuts(fs::path exe, int resource_id) {
  if (FAILED(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED))) return;
  const fs::path app_data = KnownFolder(FOLDERID_RoamingAppData);
  const fs::path roots[] = {
      KnownFolder(FOLDERID_Desktop),
      KnownFolder(FOLDERID_Programs),
      // Taskbar pins, and the Start menu's on older Windows.
      app_data.empty() ? fs::path()
                       : app_data / L"Microsoft" / L"Internet Explorer" /
                             L"Quick Launch" / L"User Pinned",
  };
  bool changed = false;
  for (const auto& root : roots) {
    if (root.empty()) continue;
    std::error_code error;
    for (fs::recursive_directory_iterator
             it(root, fs::directory_options::skip_permission_denied, error),
         end;
         !error && it != end; it.increment(error)) {
      if (_wcsicmp(it->path().extension().c_str(), L".lnk") == 0) {
        changed |= UpdateShortcut(it->path(), exe, resource_id);
      }
    }
  }
  // Explorer caches pinned icons; this makes the taskbar redraw them.
  if (changed) SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, nullptr, nullptr);
  CoUninitialize();
}

}  // namespace

AppIcon::AppIcon(HWND window, flutter::BinaryMessenger* messenger)
    : window_(window),
      channel_(std::make_unique<flutter::MethodChannel<EncodableValue>>(
          messenger, "stash/app_icon",
          &flutter::StandardMethodCodec::GetInstance())) {
  channel_->SetMethodCallHandler([this](const auto& call, auto result) {
    if (call.method_name() != "setIcon") {
      result->NotImplemented();
      return;
    }
    const auto* name = std::get_if<std::string>(call.arguments());
    for (const auto& icon : kAppIcons) {
      if (name != nullptr && *name == icon.name) {
        Set(icon.id);
        result->Success();
        return;
      }
    }
    result->Error("bad_args", "Unknown app icon");
  });
}

AppIcon::~AppIcon() {
  if (shortcuts_.joinable()) shortcuts_.join();
  if (big_icon_) DestroyIcon(big_icon_);
  if (small_icon_) DestroyIcon(small_icon_);
}

void AppIcon::Set(int resource_id) {
  const UINT dpi = GetDpiForWindow(window_);
  auto load = [&](int metric) {
    const int size = GetSystemMetricsForDpi(metric, dpi);
    return static_cast<HICON>(LoadImage(GetModuleHandle(nullptr),
                                        MAKEINTRESOURCE(resource_id),
                                        IMAGE_ICON, size, size, 0));
  };
  HICON big_icon = load(SM_CXICON);
  HICON small_icon = load(SM_CXSMICON);
  if (big_icon && small_icon) {
    SendMessage(window_, WM_SETICON, ICON_BIG,
                reinterpret_cast<LPARAM>(big_icon));
    SendMessage(window_, WM_SETICON, ICON_SMALL,
                reinterpret_cast<LPARAM>(small_icon));
    if (big_icon_) DestroyIcon(big_icon_);
    if (small_icon_) DestroyIcon(small_icon_);
    big_icon_ = big_icon;
    small_icon_ = small_icon;
  } else {
    if (big_icon) DestroyIcon(big_icon);
    if (small_icon) DestroyIcon(small_icon);
  }

  wchar_t exe[MAX_PATH];
  if (GetModuleFileName(nullptr, exe, MAX_PATH) == 0) return;
  if (shortcuts_.joinable()) shortcuts_.join();
  shortcuts_ = std::thread(UpdateShortcuts, fs::path(exe), resource_id);
}
