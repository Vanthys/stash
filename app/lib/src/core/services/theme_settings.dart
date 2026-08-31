// Persisted appearance preferences — mode (system/light/dark/amoled) and
// accent color. Deliberately its own small `ChangeNotifier` rather than
// folded into `StashService`: it has to be readable before/independent of a
// stash even existing (onboarding screens should already respect it),
// whereas `StashService` only becomes meaningful once a stash is open.
import 'package:flutter/material.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// A small curated palette rather than a full color wheel — every option is
/// guaranteed to produce a good-looking, sufficiently-contrasting Material 3
/// scheme via `ColorScheme.fromSeed` in both light and dark, which an
/// arbitrary user-picked color isn't.
enum AccentColor {
  teal('Teal', Colors.teal),
  blue('Blue', Colors.blue),
  indigo('Indigo', Colors.indigo),
  purple('Purple', Colors.deepPurple),
  pink('Pink', Colors.pink),
  red('Red', Colors.red),
  orange('Orange', Colors.deepOrange),
  green('Green', Colors.green);

  final String label;
  final Color seed;
  const AccentColor(this.label, this.seed);
}

/// The four appearance choices shown in Settings. `dark` and `amoled` both
/// resolve to Flutter's `ThemeMode.dark` (see `flutterThemeMode`) — they
/// only differ in which `ThemeData` `stashTheme` builds for it (see
/// `theme.dart`'s `amoled` parameter). Amoled isn't its own `ThemeMode`
/// because Flutter's `MaterialApp` only has one; that distinction lives
/// entirely on this app's side.
enum AppThemeMode {
  system('System', Icons.brightness_auto),
  light('Light', Icons.light_mode),
  dark('Dark', Icons.dark_mode),
  amoled('Amoled', Icons.mode_night);

  final String label;
  final IconData icon;
  const AppThemeMode(this.label, this.icon);
}

class ThemeSettings extends ChangeNotifier {
  static const _appThemeModeKey = 'stash.app_theme_mode';
  static const _accentKey = 'stash.accent_color';

  // Superseded by `_appThemeModeKey`, kept only to migrate a value saved by
  // an older version of the app (which stored `ThemeMode.index` directly —
  // 0/1/2 for system/light/dark, matching `ThemeMode.values`' order).
  static const _legacyThemeModeKey = 'stash.theme_mode';

  AppThemeMode appThemeMode = AppThemeMode.system;
  AccentColor accent = AccentColor.teal;

  /// What actually gets passed to `MaterialApp.themeMode` — `amoled` isn't a
  /// real `ThemeMode`, it's still just "dark" as far as Flutter's concerned.
  ThemeMode get flutterThemeMode => switch (appThemeMode) {
    AppThemeMode.system => ThemeMode.system,
    AppThemeMode.light => ThemeMode.light,
    AppThemeMode.dark || AppThemeMode.amoled => ThemeMode.dark,
  };

  bool get isAmoled => appThemeMode == AppThemeMode.amoled;

  Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    final modeName = prefs.getString(_appThemeModeKey);
    if (modeName != null) {
      appThemeMode = AppThemeMode.values.firstWhere((m) => m.name == modeName, orElse: () => AppThemeMode.system);
    } else {
      final legacyIndex = prefs.getInt(_legacyThemeModeKey);
      if (legacyIndex != null && legacyIndex >= 0 && legacyIndex < ThemeMode.values.length) {
        appThemeMode = AppThemeMode.values[legacyIndex]; // system/light/dark share the same 0/1/2 order
      }
    }
    final accentName = prefs.getString(_accentKey);
    if (accentName != null) {
      accent = AccentColor.values.firstWhere((a) => a.name == accentName, orElse: () => AccentColor.teal);
    }
    notifyListeners();
  }

  Future<void> setAppThemeMode(AppThemeMode mode) async {
    if (mode == appThemeMode) return;
    appThemeMode = mode;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_appThemeModeKey, mode.name);
    await prefs.remove(_legacyThemeModeKey);
  }

  Future<void> setAccent(AccentColor accent) async {
    if (accent == this.accent) return;
    this.accent = accent;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_accentKey, accent.name);
  }
}
