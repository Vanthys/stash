// Persisted appearance preferences — mode (system/light/dark) and accent
// color. Deliberately its own small `ChangeNotifier` rather than folded
// into `StashService`: it has to be readable before/independent of a stash
// even existing (onboarding screens should already respect it), whereas
// `StashService` only becomes meaningful once a stash is open.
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
  static const _themeModeKey = 'stash.theme_mode';
  static const _accentKey = 'stash.accent_color';

  ThemeMode themeMode = ThemeMode.system;
  AccentColor accent = AccentColor.teal;

  Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    final modeIndex = prefs.getInt(_themeModeKey);
    if (modeIndex != null && modeIndex >= 0 && modeIndex < ThemeMode.values.length) {
      themeMode = ThemeMode.values[modeIndex];
    }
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
    await prefs.setInt(_themeModeKey, mode.index);
  }

  Future<void> setAccent(AccentColor accent) async {
    if (accent == this.accent) return;
    this.accent = accent;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_accentKey, accent.name);
  }
}
