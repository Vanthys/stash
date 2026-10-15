# third_party/

Vendored copies of pub.dev packages, overridden via this app's
`pubspec.yaml` `dependency_overrides`. Used only when there's no other way
to get the behavior we need — prefer a real upstream fix or a normal pub
dependency whenever possible; a vendored copy is a maintenance liability
(no automatic updates, has to be manually re-synced against upstream
releases) and should be retired the moment it's no longer needed.

## desktop_drop

Vendored at 0.8.3 with the `android` platform entry removed from its
`pubspec.yaml` (and the `android/` directory not copied in at all), so this
app's Android build never attempts to compile it. desktop_drop's real
`android/build.gradle` is incompatible with this project's AGP 9 +
`android.builtInKotlin=false` combination (see docs/roadmap.md's "Gate
desktop_drop off Android" item), and desktop_drop is only ever used for the
LAN-drag-target feature on Windows/Linux/macOS anyway (see
`_supportsDrop` in `lib/src/features/home/home_page.dart`) — there's
nothing to lose by excluding it from Android entirely rather than chasing
upstream AGP-compat breakage in a feature this app never uses on that
platform.

**To retire this override**: once upstream desktop_drop ships a version
whose Android target builds cleanly again (or if this project ever *does*
want Android drag-and-drop support), delete `third_party/desktop_drop/` and
the corresponding `dependency_overrides` entry in `../pubspec.yaml`, then
`flutter pub get`.

## video_player_win_patched

`video_player_win` 3.2.2 with a fix in its Windows plugin: upstream never
calls `MFShutdown()` and doesn't wait for its playback thread to exit, so
the process hangs on exit after a video has played (#49).

**To retire this override**: once upstream
([jakky1/video_player_win](https://github.com/jakky1/video_player_win))
fixes this, delete `third_party/video_player_win_patched/` and its
`dependency_overrides` entry in `../pubspec.yaml`, then `flutter pub get`.
