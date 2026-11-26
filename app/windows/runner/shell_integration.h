#ifndef RUNNER_SHELL_INTEGRATION_H_
#define RUNNER_SHELL_INTEGRATION_H_

#include <windows.h>

#include <filesystem>
#include <optional>

// How the portable build (see desktop/update) shows up in the Windows shell.
// That build sits in a version folder an update later removes, next to a
// launcher that stays, so the taskbar and the Start menu point at the
// launcher. Builds outside that layout, like `flutter run`, are left alone.
namespace shell_integration {

// The launcher of the portable layout this exe runs in, if it does.
std::optional<std::filesystem::path> PortableLauncher();

// Points the window's taskbar pin and relaunch at the launcher.
void RelaunchThroughLauncher(HWND window);

// Adds or removes Stash.lnk in the user's Start menu, pointing at the
// launcher. Only touches a shortcut that is this copy's, or one whose target
// is gone (a moved or deleted folder), never another copy's. Returns false
// outside the portable layout, where there is nothing to point at. Needs COM.
bool SetStartMenuShortcut(bool on);

}  // namespace shell_integration

#endif  // RUNNER_SHELL_INTEGRATION_H_
