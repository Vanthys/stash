#include "shell_integration.h"

#include <knownfolders.h>
#include <propkey.h>
#include <propvarutil.h>
#include <shlobj.h>
#include <shobjidl.h>

#include <cwctype>
#include <string>

namespace shell_integration {

namespace {

// Shared by the window and the shortcut, so Windows sees one app.
constexpr wchar_t kAppId[] = L"Vanthys.Stash";

// Matches stash_update::Layout::of.
bool IsVersionFolder(const std::filesystem::path& folder) {
  const std::wstring name = folder.filename().wstring();
  if (name.size() <= 4 || name.rfind(L"app-", 0) != 0) return false;
  for (size_t i = 4; i < name.size(); ++i) {
    if (!std::iswdigit(name[i])) return false;
  }
  std::error_code error;
  return std::filesystem::is_regular_file(folder / L".stash-owned", error);
}

bool SetString(IPropertyStore* store, const PROPERTYKEY& key,
               const std::wstring& text) {
  PROPVARIANT value;
  if (FAILED(::InitPropVariantFromString(text.c_str(), &value))) return false;
  const bool ok = SUCCEEDED(store->SetValue(key, value));
  ::PropVariantClear(&value);
  return ok;
}

std::optional<std::filesystem::path> StartMenuShortcut() {
  PWSTR programs = nullptr;
  if (FAILED(::SHGetKnownFolderPath(FOLDERID_Programs, 0, nullptr,
                                    &programs))) {
    return std::nullopt;
  }
  std::filesystem::path path = std::filesystem::path(programs) / L"Stash.lnk";
  ::CoTaskMemFree(programs);
  return path;
}

// The target of an existing shortcut, or empty if it can't be read.
std::filesystem::path ShortcutTarget(const std::filesystem::path& shortcut) {
  IShellLinkW* link = nullptr;
  if (FAILED(::CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&link)))) {
    return {};
  }
  std::filesystem::path target;
  IPersistFile* file = nullptr;
  if (SUCCEEDED(link->QueryInterface(IID_PPV_ARGS(&file)))) {
    wchar_t buffer[MAX_PATH] = {};
    if (SUCCEEDED(file->Load(shortcut.c_str(), STGM_READ)) &&
        SUCCEEDED(link->GetPath(buffer, MAX_PATH, nullptr, SLGP_RAWPATH))) {
      target = buffer;
    }
    file->Release();
  }
  link->Release();
  return target;
}

bool SamePath(const std::filesystem::path& a, const std::filesystem::path& b) {
  std::error_code error;
  return std::filesystem::equivalent(a, b, error);
}

// The window's relaunch icon as a path and index, if it has one.
bool RelaunchIcon(HWND window, std::wstring* path, int* index) {
  IPropertyStore* store = nullptr;
  if (FAILED(::SHGetPropertyStoreForWindow(window, IID_PPV_ARGS(&store)))) {
    return false;
  }
  PROPVARIANT value;
  ::PropVariantInit(&value);
  bool found = false;
  if (SUCCEEDED(store->GetValue(PKEY_AppUserModel_RelaunchIconResource,
                                &value)) &&
      value.vt == VT_LPWSTR) {
    const std::wstring text = value.pwszVal;
    const size_t comma = text.rfind(L',');
    if (comma != std::wstring::npos) {
      *path = text.substr(0, comma);
      *index = _wtoi(text.c_str() + comma + 1);
      found = true;
    }
  }
  ::PropVariantClear(&value);
  store->Release();
  return found;
}

bool WriteShortcut(HWND window, const std::filesystem::path& shortcut,
                   const std::filesystem::path& launcher) {
  // The themed icon the app icon gave the window (see app_icon.h).
  std::wstring icon = launcher.wstring();
  int index = 0;
  RelaunchIcon(window, &icon, &index);
  IShellLinkW* link = nullptr;
  if (FAILED(::CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&link)))) {
    return false;
  }
  bool ok = SUCCEEDED(link->SetPath(launcher.c_str())) &&
            SUCCEEDED(link->SetWorkingDirectory(
                launcher.parent_path().c_str())) &&
            SUCCEEDED(link->SetIconLocation(icon.c_str(), index)) &&
            SUCCEEDED(link->SetDescription(L"Stash"));
  IPropertyStore* store = nullptr;
  if (ok && SUCCEEDED(link->QueryInterface(IID_PPV_ARGS(&store)))) {
    ok = SetString(store, PKEY_AppUserModel_ID, kAppId) &&
         SUCCEEDED(store->Commit());
    store->Release();
  }
  IPersistFile* file = nullptr;
  if (ok && SUCCEEDED(link->QueryInterface(IID_PPV_ARGS(&file)))) {
    ok = SUCCEEDED(file->Save(shortcut.c_str(), TRUE));
    file->Release();
  }
  link->Release();
  return ok;
}

}  // namespace

std::optional<std::filesystem::path> PortableLauncher() {
  wchar_t exe[MAX_PATH];
  const DWORD length = ::GetModuleFileNameW(nullptr, exe, MAX_PATH);
  if (length == 0 || length == MAX_PATH) return std::nullopt;
  const auto version = std::filesystem::path(exe).parent_path();
  if (!IsVersionFolder(version)) return std::nullopt;
  const auto root = version.parent_path();
  const auto launcher = root / L"stash.exe";
  std::error_code error;
  if (!std::filesystem::is_regular_file(launcher, error) ||
      !std::filesystem::is_regular_file(root / L"current", error)) {
    return std::nullopt;
  }
  return launcher;
}

void RelaunchThroughLauncher(HWND window) {
  const auto launcher = PortableLauncher();
  if (!launcher) return;
  IPropertyStore* store = nullptr;
  if (FAILED(::SHGetPropertyStoreForWindow(window, IID_PPV_ARGS(&store)))) {
    return;
  }
  // The relaunch properties only apply to a window with its own id.
  SetString(store, PKEY_AppUserModel_ID, kAppId);
  SetString(store, PKEY_AppUserModel_RelaunchCommand,
            L"\"" + launcher->wstring() + L"\"");
  SetString(store, PKEY_AppUserModel_RelaunchDisplayNameResource, L"Stash");
  SetString(store, PKEY_AppUserModel_RelaunchIconResource,
            launcher->wstring() + L",0");
  store->Commit();
  store->Release();
}

void SetRelaunchIcon(HWND window, const std::filesystem::path& icon_file,
                     int index) {
  IPropertyStore* store = nullptr;
  if (FAILED(::SHGetPropertyStoreForWindow(window, IID_PPV_ARGS(&store)))) {
    return;
  }
  SetString(store, PKEY_AppUserModel_RelaunchIconResource,
            icon_file.wstring() + L"," + std::to_wstring(index));
  store->Commit();
  store->Release();
}

bool SetStartMenuShortcut(HWND window, bool on) {
  const auto launcher = PortableLauncher();
  if (!launcher) return false;
  const auto shortcut = StartMenuShortcut();
  if (!shortcut) return true;
  std::error_code error;
  const bool exists = std::filesystem::exists(*shortcut, error);
  const auto target = exists ? ShortcutTarget(*shortcut) : std::filesystem::path();
  const bool ours = exists && SamePath(target, *launcher);
  const bool dangling =
      exists && !target.empty() && !std::filesystem::exists(target, error);
  if (on) {
    // Another copy's shortcut stays, and an own one keeps its themed icon;
    // a missing or stale one is written.
    if (!exists || dangling) WriteShortcut(window, *shortcut, *launcher);
  } else if (ours) {
    std::filesystem::remove(*shortcut, error);
  }
  return true;
}

}  // namespace shell_integration
