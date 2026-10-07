import 'package:flutter/material.dart';

/// `amoled` flattens every surface to true black (`#000000`) instead of
/// Material 3's default tinted-dark-gray surfaces — the point of an "Amoled"
/// appearance mode is the OLED-off-pixel look (and associated battery
/// saving), which a tinted dark gray doesn't give you. Card/input surfaces
/// get a hair of lift off pure black (not literally 0x000000) so they're
/// still visually distinguishable from the background without needing a
/// border; ignored outside `Brightness.dark` — there's no such thing as an
/// "amoled light" theme.
///
/// `systemScheme`, when given (the platform's own palette — see
/// `dynamic_color`), is used instead of a scheme generated from `seedColor`.
ThemeData stashTheme(
  Brightness brightness,
  Color seedColor, {
  bool amoled = false,
  ColorScheme? systemScheme,
}) {
  var scheme = systemScheme ?? ColorScheme.fromSeed(seedColor: seedColor, brightness: brightness);
  if (amoled && brightness == Brightness.dark) {
    scheme = scheme.copyWith(
      surface: Colors.black,
      surfaceContainerLowest: Colors.black,
      surfaceContainerLow: const Color(0xFF050505),
      surfaceContainer: const Color(0xFF0A0A0A),
      surfaceContainerHigh: const Color(0xFF0F0F0F),
      surfaceContainerHighest: const Color(0xFF141414),
    );
  }
  return ThemeData(
    brightness: brightness,
    colorScheme: scheme,
    useMaterial3: true,
    scaffoldBackgroundColor: scheme.surface,
    appBarTheme: AppBarTheme(
      backgroundColor: scheme.surface,
      foregroundColor: scheme.onSurface,
      surfaceTintColor: scheme.surfaceTint,
      centerTitle: false,
    ),
    cardTheme: CardThemeData(
      elevation: 0,
      color: scheme.surfaceContainerHigh,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
      clipBehavior: Clip.antiAlias,
    ),
    inputDecorationTheme: InputDecorationTheme(
      border: OutlineInputBorder(borderRadius: BorderRadius.circular(8)),
      filled: true,
      fillColor: scheme.surfaceContainerHighest.withValues(alpha: 0.4),
    ),
    chipTheme: ChipThemeData(
      side: BorderSide.none,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)),
    ),
    snackBarTheme: SnackBarThemeData(behavior: SnackBarBehavior.floating),
  );
}
