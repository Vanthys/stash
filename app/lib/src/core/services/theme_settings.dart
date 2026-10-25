import 'package:flutter/material.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Curated seeds that give good contrast in both light and dark.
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

  // Legacy: stored `ThemeMode.index`. Read only for migration.
  static const _legacyThemeModeKey = 'stash.theme_mode';

  /// Ignored while [amoled] is on.
  ThemeMode themeMode = ThemeMode.system;

  /// Implies the dark theme.
  bool amoled = false;

  AccentColor accent = AccentColor.teal;

  /// Only has an effect where the platform provides a palette.
  bool useSystemColors = false;

  ThemeMode get effectiveThemeMode => amoled ? ThemeMode.dark : themeMode;

  Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    final modeName = prefs.getString(_themeModeKey);
    if (modeName == 'amoled') {
      // Legacy: "amoled" used to be a theme mode.
      themeMode = ThemeMode.dark;
      amoled = true;
    } else if (modeName != null) {
      themeMode = ThemeMode.values.firstWhere(
        (m) => m.name == modeName,
        orElse: () => ThemeMode.system,
      );
    } else {
      final legacyIndex = prefs.getInt(_legacyThemeModeKey);
      if (legacyIndex != null &&
          legacyIndex >= 0 &&
          legacyIndex < ThemeMode.values.length) {
        themeMode = ThemeMode.values[legacyIndex];
      }
    }
    amoled = prefs.getBool(_amoledKey) ?? amoled;
    useSystemColors = prefs.getBool(_systemColorsKey) ?? false;
    final accentName = prefs.getString(_accentKey);
    if (accentName != null) {
      accent = AccentColor.values.firstWhere(
        (a) => a.name == accentName,
        orElse: () => AccentColor.teal,
      );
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
    // Otherwise a legacy "amoled" mode value would turn the switch back on.
    if (prefs.getString(_themeModeKey) == 'amoled') {
      await prefs.setString(_themeModeKey, ThemeMode.dark.name);
    }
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
