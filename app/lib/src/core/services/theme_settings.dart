import 'package:flutter/material.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'app_icon.dart';

/// Curated seeds that give good contrast in both light and dark. Each has an
/// app icon of the same name, made by app/tool/icons/generate.dart.
enum AccentColor {
  neutral('Neutral', Color(0xFF808080), DynamicSchemeVariant.neutral),
  // The deep end of the icon's forest green. Fidelity keeps its muted chroma,
  // where the default variant would brighten it.
  green('Green', Color(0xFF387133), DynamicSchemeVariant.fidelity),
  teal('Teal', Colors.teal),
  blue('Blue', Colors.blue),
  indigo('Indigo', Colors.indigo),
  purple('Purple', Colors.deepPurple),
  pink('Pink', Colors.pink),
  red('Red', Colors.red),
  orange('Orange', Colors.deepOrange);

  final String label;
  final Color seed;
  final DynamicSchemeVariant variant;
  const AccentColor(
    this.label,
    this.seed, [
    this.variant = DynamicSchemeVariant.tonalSpot,
  ]);

  /// Matches the generated icon's name.
  String get iconAsset => 'assets/icon/app/$name.png';
}

class ThemeSettings extends ChangeNotifier {
  static const _themeModeKey = 'stash.app_theme_mode';
  static const _amoledKey = 'stash.amoled';
  static const _accentKey = 'stash.accent_color';
  static const _systemColorsKey = 'stash.system_colors';
  static const _iconKey = 'stash.app_icon';

  // Legacy: stored `ThemeMode.index`. Read only for migration.
  static const _legacyThemeModeKey = 'stash.theme_mode';

  /// Ignored while [amoled] is on.
  ThemeMode themeMode = ThemeMode.system;

  /// Implies the dark theme.
  bool amoled = false;

  AccentColor accent = AccentColor.green;

  /// Only has an effect where the platform provides a palette.
  bool useSystemColors = false;

  /// The app icon, or null to follow the accent.
  AccentColor? icon;

  ThemeMode get effectiveThemeMode => amoled ? ThemeMode.dark : themeMode;

  /// The icon to show. System colors have no icon of their own, so they get
  /// the neutral one.
  AccentColor get effectiveIcon =>
      icon ?? (useSystemColors ? AccentColor.neutral : accent);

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
      accent = AccentColor.values.asNameMap()[accentName] ?? AccentColor.green;
    }
    icon = AccentColor.values.asNameMap()[prefs.getString(_iconKey)];
    notifyListeners();
    await AppIcon.set(effectiveIcon.name);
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
    await _changeIcon(() {
      this.accent = accent;
      useSystemColors = false;
    });
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_accentKey, accent.name);
    await prefs.setBool(_systemColorsKey, false);
  }

  Future<void> setUseSystemColors(bool on) async {
    if (on == useSystemColors) return;
    await _changeIcon(() => useSystemColors = on);
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_systemColorsKey, on);
  }

  /// Null follows the accent.
  Future<void> setIcon(AccentColor? icon) async {
    if (icon == this.icon) return;
    await _changeIcon(() => this.icon = icon);
    final prefs = await SharedPreferences.getInstance();
    if (icon == null) {
      await prefs.remove(_iconKey);
    } else {
      await prefs.setString(_iconKey, icon.name);
    }
  }

  /// Applies [change], and switches the app icon if that changed it.
  Future<void> _changeIcon(void Function() change) async {
    final before = effectiveIcon;
    change();
    notifyListeners();
    if (effectiveIcon != before) await AppIcon.set(effectiveIcon.name);
  }
}
