#include <flutter/dart_project.h>
#include <flutter/flutter_view_controller.h>
#include <windows.h>
#include <propkey.h>
#include <propvarutil.h>
#include <shobjidl.h>

#include <filesystem>
#include <string>

#include "flutter_window.h"
#include "utils.h"
#include "window_chrome.h"

// In the portable build's layout (see desktop/update), this exe sits in a
// version folder that a later update removes. Points the taskbar's pin and
// relaunch at the launcher one folder up instead.
static void RelaunchThroughLauncher(HWND window) {
  wchar_t exe[MAX_PATH];
  DWORD length = ::GetModuleFileNameW(nullptr, exe, MAX_PATH);
  if (length == 0 || length == MAX_PATH) return;
  std::error_code error;
  const auto version = std::filesystem::path(exe).parent_path();
  if (version.filename().wstring().rfind(L"app-", 0) != 0) return;
  const auto root = version.parent_path();
  const auto launcher = root / L"stash.exe";
  if (!std::filesystem::is_regular_file(launcher, error) ||
      !std::filesystem::is_regular_file(root / L"current", error)) {
    return;
  }
  IPropertyStore *store = nullptr;
  if (FAILED(::SHGetPropertyStoreForWindow(window, IID_PPV_ARGS(&store)))) {
    return;
  }
  auto set = [store](const PROPERTYKEY &key, const std::wstring &text) {
    PROPVARIANT value;
    if (SUCCEEDED(::InitPropVariantFromString(text.c_str(), &value))) {
      store->SetValue(key, value);
      ::PropVariantClear(&value);
    }
  };
  // The relaunch properties only apply to a window with its own id.
  set(PKEY_AppUserModel_ID, L"Vanthys.Stash");
  set(PKEY_AppUserModel_RelaunchCommand, L"\"" + launcher.wstring() + L"\"");
  set(PKEY_AppUserModel_RelaunchDisplayNameResource, L"Stash");
  set(PKEY_AppUserModel_RelaunchIconResource, launcher.wstring() + L",0");
  store->Commit();
  store->Release();
}

int APIENTRY wWinMain(_In_ HINSTANCE instance, _In_opt_ HINSTANCE prev,
                      _In_ wchar_t *command_line, _In_ int show_command) {
  // Attach to console when present (e.g., 'flutter run') or create a
  // new console when running with a debugger.
  if (!::AttachConsole(ATTACH_PARENT_PROCESS) && ::IsDebuggerPresent()) {
    CreateAndAttachConsole();
  }

  // One instance at a time: a second one would open the same stash. Launching
  // again shows the running one's window, which may be hidden in the tray.
  // The mutex is released when the process exits.
  HANDLE single_instance = ::CreateMutex(nullptr, FALSE, L"Local\\com.vanthys.stash");
  bool already_running = ::GetLastError() == ERROR_ALREADY_EXISTS;
  // After installing an update, the old instance starts this one and quits.
  // Wait up to 10 s for it to go instead of handing over to it. Each handle
  // keeps the mutex alive, so close ours before asking again.
  if (already_running && wcsstr(command_line, L"--after-update") != nullptr) {
    for (int tries = 0; already_running && tries < 100; ++tries) {
      ::CloseHandle(single_instance);
      ::Sleep(100);
      single_instance = ::CreateMutex(nullptr, FALSE, L"Local\\com.vanthys.stash");
      already_running = ::GetLastError() == ERROR_ALREADY_EXISTS;
    }
  }
  if (already_running) {
    HWND running = ::FindWindow(L"FLUTTER_RUNNER_WIN32_WINDOW", L"stash");
    if (running != nullptr) {
      DWORD process = 0;
      ::GetWindowThreadProcessId(running, &process);
      // Lets the running instance bring itself to the front.
      ::AllowSetForegroundWindow(process);
      ::PostMessage(running, WindowChrome::ActivateMessage(), 0, 0);
    }
    return EXIT_SUCCESS;
  }

  WindowChrome::FollowSystemMenuTheme();

  // Initialize COM, so that it is available for use in the library and/or
  // plugins.
  ::CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);

  flutter::DartProject project(L"data");

  std::vector<std::string> command_line_arguments =
      GetCommandLineArguments();

  project.set_dart_entrypoint_arguments(std::move(command_line_arguments));

  FlutterWindow window(project);
  Win32Window::Point origin(10, 10);
  Win32Window::Size size(1280, 720);
  if (!window.Create(L"stash", origin, size)) {
    return EXIT_FAILURE;
  }
  RelaunchThroughLauncher(window.GetHandle());
  window.SetQuitOnClose(true);

  ::MSG msg;
  while (::GetMessage(&msg, nullptr, 0, 0)) {
    ::TranslateMessage(&msg);
    ::DispatchMessage(&msg);
  }

  ::CoUninitialize();
  return EXIT_SUCCESS;
}
