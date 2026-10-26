import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

/// `amoled` makes the dark background pure black, with containers slightly
/// lifted so they stay distinguishable. `systemScheme` overrides `seedColor`
/// and `variant`.
ThemeData stashTheme(
  Brightness brightness,
  Color seedColor, {
  DynamicSchemeVariant variant = DynamicSchemeVariant.tonalSpot,
  bool amoled = false,
  ColorScheme? systemScheme,
}) {
  var scheme =
      systemScheme ??
      ColorScheme.fromSeed(
        seedColor: seedColor,
        brightness: brightness,
        dynamicSchemeVariant: variant,
      );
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
  // Mobile sizes look oversized with a mouse, so desktop app bars are denser.
  final desktop = switch (defaultTargetPlatform) {
    TargetPlatform.windows ||
    TargetPlatform.linux ||
    TargetPlatform.macOS => !kIsWeb,
    _ => false,
  };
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
      toolbarHeight: desktop ? 48 : null,
      // Colors as in the Material 3 defaults, which these replace whole.
      iconTheme: desktop
          ? IconThemeData(size: 20, color: scheme.onSurface)
          : null,
      actionsIconTheme: desktop
          ? IconThemeData(size: 20, color: scheme.onSurfaceVariant)
          : null,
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
