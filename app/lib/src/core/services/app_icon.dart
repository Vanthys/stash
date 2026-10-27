import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../icon/design.dart' show IconTint, iconPresets;
import '../icon/render.dart';

/// Switches the icon on the home screen, taskbar or dock to one of the
/// variants in assets/icon/app/, or to one drawn in any colour, over `stash/app_icon` (see `MainActivity.kt`,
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

  /// Platforms that can show an icon drawn at runtime, for [setColor].
  /// Android launchers only show icons built into the app.
  static bool get supportsColor =>
      supported && defaultTargetPlatform != TargetPlatform.android;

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
    // macOS has nowhere to keep pre-made icons outside the Flutter assets, so
    // it gets them drawn like any other.
    if (defaultTargetPlatform == TargetPlatform.macOS) {
      final tint = iconPresets.where((p) => p.$1 == name).firstOrNull?.$2;
      if (tint != null) await _setImage(tint, name);
      return;
    }
    await _invoke('setIcon', name, name);
  }

  /// Draws the icon in [color] and shows it.
  static Future<void> setColor(Color color) async {
    if (!supportsColor) return;
    // Names the file on Windows, where Explorer caches icons by path.
    final name = (color.toARGB32() & 0xFFFFFF)
        .toRadixString(16)
        .padLeft(6, '0');
    await _setImage(IconTint.of(color.toARGB32()), name);
  }

  /// The sizes and margins match what tool/icons/generate.dart writes for
  /// each platform.
  static Future<void> _setImage(IconTint tint, String name) async {
    final Uint8List data;
    switch (defaultTargetPlatform) {
      case TargetPlatform.windows:
        data = icoFromPngs([
          for (final size in const [16, 24, 32, 48, 64, 128, 256])
            (size, await renderAppIconPng(tint, size, fraction: 0.94)),
        ]);
      case TargetPlatform.macOS:
        // Apple's grid leaves an 824px body on the 1024px canvas.
        data = await renderAppIconPng(tint, 1024, fraction: 0.8);
      default:
        data = await renderAppIconPng(tint, 512);
    }
    await _invoke('setIconImage', {'name': name, 'data': data}, name);
  }

  static Future<void> _invoke(String method, Object args, String name) async {
    try {
      await _channel.invokeMethod<void>(method, args);
    } on MissingPluginException {
      // Tests, and runners built before the channel existed.
    } on PlatformException catch (e) {
      debugPrint('App icon: could not switch to $name: ${e.message}');
    }
  }
}
