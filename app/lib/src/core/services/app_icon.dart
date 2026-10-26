import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Switches the icon on the home screen, taskbar or dock to one of the
/// variants in assets/icon/app/, over `stash/app_icon` (see `MainActivity.kt`,
/// `windows/runner/app_icon.cpp`, `linux/runner/app_icon.cc` and
/// `macos/Runner/MainFlutterWindow.swift`).
abstract final class AppIcon {
  static const _channel = MethodChannel('stash/app_icon');

  /// Platforms whose runner implements the channel.
  static bool get supported =>
      !kIsWeb &&
      switch (defaultTargetPlatform) {
        TargetPlatform.android ||
        TargetPlatform.windows ||
        TargetPlatform.linux ||
        TargetPlatform.macOS => true,
        _ => false,
      };

  /// When a change shows, where that isn't right away.
  static String? get delayNote => switch (defaultTargetPlatform) {
    // Swapping launcher entries can close the app, so it waits.
    TargetPlatform.android =>
      'The home screen icon changes when you leave Stash.',
    TargetPlatform.linux => 'Some launchers show the new icon after a restart.',
    _ => null,
  };

  /// [name] is an `AccentColor` name; each has a generated icon.
  static Future<void> set(String name) async {
    if (!supported) return;
    try {
      await _channel.invokeMethod<void>('setIcon', name);
    } on MissingPluginException {
      // Tests, and runners built before the channel existed.
    } on PlatformException catch (e) {
      debugPrint('App icon: could not switch to $name: ${e.message}');
    }
  }
}
