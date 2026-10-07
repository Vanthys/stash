// Persisted appearance preferences — light/dark/system, an independent
// "pure black" switch, and the accent (a curated seed color, or the system's
// own palette where the platform has one). Deliberately its own small
// `ChangeNotifier` rather than folded into `StashService`: it has to be
// readable before/independent of a stash even existing (onboarding screens
// should already respect it), whereas `StashService` only becomes meaningful
// once a stash is open.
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

class ThemeSettings extends ChangeNotifier {
  static const _themeModeKey = 'stash.app_theme_mode';
  static const _amoledKey = 'stash.amoled';
  static const _accentKey = 'stash.accent_color';
  static const _systemColorsKey = 'stash.system_colors';

  // Superseded by `_themeModeKey`, kept only to migrate a value saved by an
  // older version of the app (which stored `ThemeMode.index` directly —
  // 0/1/2 for system/light/dark, matching `ThemeMode.values`' order).
  static const _legacyThemeModeKey = 'stash.theme_mode';

  /// The user's light/dark/system choice. Ignored while [amoled] is on.
  ThemeMode themeMode = ThemeMode.system;

  /// True-black surfaces for OLED screens. Implies the dark theme.
  bool amoled = false;

  AccentColor accent = AccentColor.teal;

  /// Prefer the platform's own palette (Material You on Android 12+, the
  /// accent color on some desktops) over [accent]. Only has an effect where
  /// the platform provides one; the Settings UI offers it only there.
  bool useSystemColors = false;

  /// What actually gets passed to `MaterialApp.themeMode`.
  ThemeMode get effectiveThemeMode => amoled ? ThemeMode.dark : themeMode;

  Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    final modeName = prefs.getString(_themeModeKey);
    if (modeName == 'amoled') {
      // Older versions had "amoled" as a fourth mode instead of a switch.
      themeMode = ThemeMode.dark;
      amoled = true;
    } else if (modeName != null) {
      themeMode = ThemeMode.values.firstWhere((m) => m.name == modeName, orElse: () => ThemeMode.system);
    } else {
      final legacyIndex = prefs.getInt(_legacyThemeModeKey);
      if (legacyIndex != null && legacyIndex >= 0 && legacyIndex < ThemeMode.values.length) {
        themeMode = ThemeMode.values[legacyIndex];
      }
    }
    amoled = prefs.getBool(_amoledKey) ?? amoled;
    useSystemColors = prefs.getBool(_systemColorsKey) ?? false;
    final accentName = prefs.getString(_accentKey);
    if (accentName != null) {
      accent = AccentColor.values.firstWhere((a) => a.name == accentName, orElse: () => AccentColor.teal);
    }
    notifyListeners();
  }

  Future<void> setThemeMode(ThemeMode mode) async {
    if (mode == themeMode) return;
    themeMode = mode;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_themeModeKey, mode.name);
    await prefs.remove(_legacyThemeModeKey);
  }

  Future<void> setAmoled(bool on) async {
    if (on == amoled) return;
    amoled = on;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_amoledKey, on);
    // An old "amoled" mode value must not resurrect the switch after it's
    // been turned off.
    if (prefs.getString(_themeModeKey) == 'amoled') await prefs.setString(_themeModeKey, ThemeMode.dark.name);
  }

  Future<void> setAccent(AccentColor accent) async {
    if (accent == this.accent && !useSystemColors) return;
    this.accent = accent;
    useSystemColors = false;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_accentKey, accent.name);
    await prefs.setBool(_systemColorsKey, false);
  }

  Future<void> setUseSystemColors(bool on) async {
    if (on == useSystemColors) return;
    useSystemColors = on;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_systemColorsKey, on);
  }
}
