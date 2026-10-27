import 'package:dynamic_color/dynamic_color.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// The platform's palette: Material You on Android 12+, the accent colour on
/// Windows, macOS and GTK desktops. Read as `DynamicColorBuilder` does, but
/// again whenever the app comes back to the front, so a changed wallpaper or
/// accent shows without a restart.
class SystemColors extends ChangeNotifier {
  /// Null where the platform has no palette.
  ColorScheme? light;
  ColorScheme? dark;

  /// The colour the palette comes from, for the app icon.
  Color? accent;

  AppLifecycleListener? _lifecycle;

  Future<void> load() async {
    _lifecycle ??= AppLifecycleListener(onResume: load);
    final (light, dark, accent) = await _read();
    if (accent == this.accent && light == this.light && dark == this.dark) {
      return;
    }
    this.light = light;
    this.dark = dark;
    this.accent = accent;
    notifyListeners();
  }

  static Future<(ColorScheme?, ColorScheme?, Color?)> _read() async {
    try {
      final palette = await DynamicColorPlugin.getCorePalette();
      if (palette != null) {
        return (
          palette.toColorScheme(),
          palette.toColorScheme(brightness: Brightness.dark),
          Color(palette.primary.get(40)),
        );
      }
    } on PlatformException {
      // Falls through to the accent colour.
    }
    try {
      final accent = await DynamicColorPlugin.getAccentColor();
      if (accent != null) {
        return (
          ColorScheme.fromSeed(seedColor: accent),
          ColorScheme.fromSeed(seedColor: accent, brightness: Brightness.dark),
          accent,
        );
      }
    } on PlatformException {
      // No palette.
    }
    return (null, null, null);
  }

  @override
  void dispose() {
    _lifecycle?.dispose();
    super.dispose();
  }
}
