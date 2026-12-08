import 'package:dynamic_color/dynamic_color.dart';
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

/// The platform's palette: Material You on Android 12+, the accent colour on
/// Windows, macOS and Linux. Read as `DynamicColorBuilder` does, but again
/// whenever the app comes back to the front, so a changed wallpaper or accent
/// shows without a restart.
///
/// Linux reads the accent from its runner instead (see
/// `linux/runner/system_accent.cc`), which also says when it changes:
/// dynamic_color only knows the GTK theme, and doesn't check it has one.
class SystemColors extends ChangeNotifier {
  static const _linux = MethodChannel('stash/system_colors');

  /// Null where the platform has no palette.
  ColorScheme? light;
  ColorScheme? dark;

  /// The colour the palette comes from, for the app icon.
  Color? accent;

  AppLifecycleListener? _lifecycle;

  Future<void> load() async {
    if (_lifecycle == null) {
      _lifecycle = AppLifecycleListener(onResume: load);
      if (_isLinux) {
        _linux.setMethodCallHandler((call) async {
          if (call.method == 'accentChanged') {
            _apply(_fromAccent(_color(call.arguments)));
          }
        });
      }
    }
    _apply(await _read());
  }

  void _apply((ColorScheme?, ColorScheme?, Color?) palette) {
    final (light, dark, accent) = palette;
    if (accent == this.accent && light == this.light && dark == this.dark) {
      return;
    }
    this.light = light;
    this.dark = dark;
    this.accent = accent;
    notifyListeners();
  }

  static bool get _isLinux =>
      !kIsWeb && defaultTargetPlatform == TargetPlatform.linux;

  static Color? _color(Object? argb) => argb is int ? Color(argb) : null;

  static (ColorScheme?, ColorScheme?, Color?) _fromAccent(Color? accent) =>
      accent == null
      ? (null, null, null)
      : (
          ColorScheme.fromSeed(seedColor: accent),
          ColorScheme.fromSeed(seedColor: accent, brightness: Brightness.dark),
          accent,
        );

  static Future<(ColorScheme?, ColorScheme?, Color?)> _read() async {
    if (_isLinux) {
      try {
        return _fromAccent(
          _color(await _linux.invokeMethod<Object?>('getAccentColor')),
        );
      } on MissingPluginException {
        // Runners built before the channel existed: dynamic_color below.
      }
    }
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
      if (accent != null) return _fromAccent(accent);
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
