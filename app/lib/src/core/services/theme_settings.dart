import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../icon/design.dart' show IconTint;
import 'app_icon.dart';
import 'system_colors.dart';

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

  /// The accent whose icon looks most like [color]: the nearest hue, or
  /// neutral for greys.
  static AccentColor closestTo(Color color) {
    final tint = IconTint.of(color.toARGB32());
    if (tint.saturation < 8) return neutral;
    double distance(AccentColor a) {
      final d = (IconTint.of(a.seed.toARGB32()).hue - tint.hue).abs() % 360;
      return d > 180 ? 360 - d : d;
    }

    return values
        .where((a) => a != neutral)
        .reduce((a, b) => distance(a) <= distance(b) ? a : b);
  }
}

class ThemeSettings extends ChangeNotifier {
  ThemeSettings([SystemColors? system]) : system = system ?? SystemColors() {
    this.system.addListener(_onSystemColors);
  }

  /// The platform's palette, used while [useSystemColors] is on.
  final SystemColors system;

  static const _themeModeKey = 'stash.app_theme_mode';
  static const _amoledKey = 'stash.amoled';
  static const _accentKey = 'stash.accent_color';
  static const _systemColorsKey = 'stash.system_colors';
  static const _iconKey = 'stash.app_icon';
  static const _noteTextScaleKey = 'stash.note_text_scale';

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

  /// How much larger notes show than the rest of the app, when viewed and
  /// edited. One of [noteTextScales].
  double noteTextScale = 1;

  /// The sizes Ctrl+plus and Ctrl+minus step through.
  static const noteTextScales = [
    0.8,
    0.9,
    1.0,
    1.1,
    1.25,
    1.5,
    1.75,
    2.0,
    2.5,
    3.0,
  ];

  ThemeMode get effectiveThemeMode => amoled ? ThemeMode.dark : themeMode;

  /// Whether the theme comes from [system] rather than [accent].
  bool get systemColorsActive => useSystemColors && system.accent != null;

  /// The accent the theme is built from: the system's while it sets the
  /// theme, else the chosen one.
  Color get accentColor => systemColorsActive ? system.accent! : accent.seed;

  /// The pre-made icon to show. System colors have none of their own, so
  /// they get the closest one.
  AccentColor get effectiveIcon =>
      icon ??
      (systemColorsActive ? AccentColor.closestTo(system.accent!) : accent);

  /// The colour to draw the icon in instead of [effectiveIcon], where the
  /// platform can show any icon: the system accent, while it sets the theme.
  Color? get iconColor =>
      icon == null && systemColorsActive && AppIcon.supportsColor
      ? system.accent
      : null;

  /// What [_applyIcon] last sent, to skip repeats.
  Object? _appliedIcon;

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
    final scale = prefs.getDouble(_noteTextScaleKey);
    if (scale != null && noteTextScales.contains(scale)) noteTextScale = scale;
    notifyListeners();
    await system.load();
    await _applyIcon();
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

  /// Makes notes [steps] sizes larger, or smaller for negative steps; 0
  /// goes back to the normal size.
  Future<void> stepNoteTextScale(int steps) async {
    final current = noteTextScales.indexOf(noteTextScale);
    final next = steps == 0
        ? 1.0
        : noteTextScales[(current + steps).clamp(0, noteTextScales.length - 1)];
    if (next == noteTextScale) return;
    noteTextScale = next;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setDouble(_noteTextScaleKey, next);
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
    change();
    notifyListeners();
    await _applyIcon();
  }

  void _onSystemColors() {
    notifyListeners();
    _applyIcon();
  }

  Future<void> _applyIcon() async {
    final color = iconColor;
    final wanted = color ?? effectiveIcon;
    if (wanted == _appliedIcon) return;
    _appliedIcon = wanted;
    await (color != null
        ? AppIcon.setColor(color)
        : AppIcon.set(effectiveIcon.name));
  }

  @override
  void dispose() {
    system.removeListener(_onSystemColors);
    super.dispose();
  }
}
