#include "app_icon.h"

#include <flutter/standard_method_codec.h>
#include <shlobj.h>
#include <wrl/client.h>

#include <filesystem>
#include <fstream>
#include <string>
#include <system_error>

#include "app_icons.h"
#include "shell_integration.h"

using flutter::EncodableMap;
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

// Where icons drawn at runtime go. Empty if there's no local app data.
fs::path DrawnIconDir() {
  const fs::path local = KnownFolder(FOLDERID_LocalAppData);
  return local.empty() ? fs::path()
                       : local / L"com.vanthys" / L"stash" / L"icons";
}

fs::path ExePath() {
  wchar_t exe[MAX_PATH];
  return GetModuleFileName(nullptr, exe, MAX_PATH) == 0 ? fs::path()
                                                         : fs::path(exe);
}

// Returns whether |lnk| pointed at |exe| or |launcher| and was changed to
// the icon at |index| in |icon_file|. A negative index names a resource ID
// rather than a position.
bool UpdateShortcut(const fs::path& lnk, const fs::path& exe,
                    const fs::path& launcher, const fs::path& icon_file,
                    int index) {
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
      !(fs::equivalent(target, exe, error) ||
        (!launcher.empty() && fs::equivalent(target, launcher, error)))) {
    return false;
  }
  wchar_t icon[MAX_PATH];
  int current = 0;
  if (SUCCEEDED(link->GetIconLocation(icon, MAX_PATH, &current)) &&
      current == index && fs::equivalent(icon, icon_file, error)) {
    return false;
  }
  if (FAILED(link->SetIconLocation(icon_file.c_str(), index)) ||
      FAILED(file->Save(lnk.c_str(), TRUE))) {
    return false;
  }
  SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, lnk.c_str(), nullptr);
  return true;
}

// Points every shortcut to |exe| or |launcher| at the icon at |index| in
// |icon_file|, then deletes the drawn icons other than |icon_file|. Shortcuts
// the user can't write, such as all-users ones, are left alone.
void UpdateShortcuts(fs::path exe, fs::path launcher, fs::path icon_file,
                     int index) {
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
        changed |= UpdateShortcut(it->path(), exe, launcher, icon_file, index);
      }
    }
  }
  // Explorer caches pinned icons; this makes the taskbar redraw them.
  if (changed) SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, nullptr, nullptr);
  CoUninitialize();

  const fs::path dir = DrawnIconDir();
  if (dir.empty()) return;
  std::error_code error;
  for (fs::directory_iterator it(dir, error), end; !error && it != end;
       it.increment(error)) {
    std::error_code ignored;
    if (!fs::equivalent(it->path(), icon_file, ignored)) {
      fs::remove(it->path(), ignored);
    }
  }
}

// Whether |name| is six lowercase hex digits, as Dart sends: anything else
// could escape the icon directory.
bool IsColorName(const std::string& name) {
  return name.size() == 6 &&
         name.find_first_not_of("0123456789abcdef") == std::string::npos;
}

const EncodableValue* Find(const EncodableMap& map, const char* key) {
  auto it = map.find(EncodableValue(key));
  return it == map.end() ? nullptr : &it->second;
}

}  // namespace

AppIcon::AppIcon(HWND window, flutter::BinaryMessenger* messenger)
    : window_(window),
      channel_(std::make_unique<flutter::MethodChannel<EncodableValue>>(
          messenger, "stash/app_icon",
          &flutter::StandardMethodCodec::GetInstance())) {
  channel_->SetMethodCallHandler([this](const auto& call, auto result) {
    if (call.method_name() == "setIconImage") {
      const auto* args = std::get_if<EncodableMap>(call.arguments());
      const auto* name =
          args ? std::get_if<std::string>(Find(*args, "name")) : nullptr;
      const auto* data =
          args ? std::get_if<std::vector<uint8_t>>(Find(*args, "data"))
               : nullptr;
      if (name == nullptr || data == nullptr || !IsColorName(*name)) {
        result->Error("bad_args", "Expected a colour name and .ico data");
      } else if (!SetImage(*name, *data)) {
        result->Error("write_failed", "Could not write the icon");
      } else {
        result->Success();
      }
      return;
    }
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
  ApplyWindowIcon([resource_id](int size) {
    return static_cast<HICON>(LoadImage(GetModuleHandle(nullptr),
                                        MAKEINTRESOURCE(resource_id),
                                        IMAGE_ICON, size, size, 0));
  });
  UpdateShortcutsLater(ExePath(), -resource_id);
}

bool AppIcon::SetImage(const std::string& name,
                       const std::vector<uint8_t>& ico) {
  const fs::path dir = DrawnIconDir();
  if (dir.empty()) return false;
  std::error_code error;
  fs::create_directories(dir, error);
  const fs::path file =
      dir / (L"app_icon_" + std::wstring(name.begin(), name.end()) + L".ico");
  {
    std::ofstream out(file, std::ios::binary | std::ios::trunc);
    out.write(reinterpret_cast<const char*>(ico.data()),
              static_cast<std::streamsize>(ico.size()));
    if (!out) return false;
  }
  ApplyWindowIcon([&file](int size) {
    return static_cast<HICON>(LoadImage(nullptr, file.c_str(), IMAGE_ICON,
                                        size, size, LR_LOADFROMFILE));
  });
  UpdateShortcutsLater(file, 0);
  return true;
}

void AppIcon::ApplyWindowIcon(const std::function<HICON(int)>& load) {
  const UINT dpi = GetDpiForWindow(window_);
  HICON big_icon = load(GetSystemMetricsForDpi(SM_CXICON, dpi));
  HICON small_icon = load(GetSystemMetricsForDpi(SM_CXSMICON, dpi));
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
}

void AppIcon::UpdateShortcutsLater(const fs::path& icon_file, int index) {
  const fs::path exe = ExePath();
  if (exe.empty()) return;
  const fs::path launcher =
      shell_integration::PortableLauncher().value_or(fs::path());
  // Pins made from now on take the window's relaunch icon.
  if (!launcher.empty()) {
    shell_integration::SetRelaunchIcon(window_, icon_file, index);
  }
  if (shortcuts_.joinable()) shortcuts_.join();
  shortcuts_ = std::thread(UpdateShortcuts, exe, launcher, icon_file, index);
}
