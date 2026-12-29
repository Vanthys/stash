import 'package:material_ui/material_ui.dart';

import 'ui/corners.dart';
import 'ui/fonts.dart';
import 'ui/menu.dart';
import 'ui/platform.dart';
import 'widgets/title_bar.dart' show titleBarHeight;

extension InsetColor on ColorScheme {
  /// What is set into a card. On the page's side of the card's color, so it
  /// stands out more, not less, as hovering tints the card.
  Color get inset => surfaceContainerLow;
}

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
  final desktop = isDesktop;
  final iconSize = desktop ? 20.0 : null;
  const control = RoundedRectangleBorder(borderRadius: Corners.control);
  const surface = RoundedRectangleBorder(borderRadius: Corners.surface);
  return ThemeData(
    brightness: brightness,
    colorScheme: scheme,
    useMaterial3: true,
    fontFamily: uiFont,
    scaffoldBackgroundColor: scheme.surface,
    appBarTheme: AppBarTheme(
      backgroundColor: scheme.surface,
      foregroundColor: scheme.onSurface,
      surfaceTintColor: scheme.surfaceTint,
      centerTitle: false,
      toolbarHeight: desktop ? titleBarHeight : null,
      // Colors as in the Material 3 defaults, which these replace whole.
      iconTheme: desktop
          ? IconThemeData(size: iconSize, color: scheme.onSurface)
          : null,
      actionsIconTheme: desktop
          ? IconThemeData(size: iconSize, color: scheme.onSurfaceVariant)
          : null,
    ),
    cardTheme: CardThemeData(
      elevation: 0,
      color: scheme.surfaceContainerHigh,
      shape: surface,
      clipBehavior: Clip.antiAlias,
    ),
    inputDecorationTheme: InputDecorationTheme(
      border: const OutlineInputBorder(borderRadius: Corners.control),
      filled: true,
      fillColor: scheme.surfaceContainerHighest.withValues(alpha: 0.4),
    ),
    chipTheme: ChipThemeData(side: BorderSide.none, shape: control),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(shape: control),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(shape: control),
    ),
    textButtonTheme: TextButtonThemeData(
      style: TextButton.styleFrom(shape: control),
    ),
    iconButtonTheme: IconButtonThemeData(
      style: IconButton.styleFrom(shape: control, iconSize: iconSize),
    ),
    segmentedButtonTheme: SegmentedButtonThemeData(
      style: SegmentedButton.styleFrom(shape: control),
    ),
    // As the icon buttons, which it stands next to.
    popupMenuTheme: PopupMenuThemeData(
      shape: surface,
      iconSize: iconSize,
      iconColor: scheme.onSurfaceVariant,
    ),
    menuButtonTheme: MenuButtonThemeData(
      style: MenuItemButton.styleFrom(
        padding: const EdgeInsets.symmetric(horizontal: 12),
        minimumSize: Size(64, menuItemHeight),
        visualDensity: VisualDensity.standard,
      ),
    ),
    menuTheme: const MenuThemeData(
      style: MenuStyle(shape: WidgetStatePropertyAll(surface)),
    ),
    snackBarTheme: const SnackBarThemeData(
      behavior: SnackBarBehavior.floating,
      shape: surface,
    ),
    dialogTheme: const DialogThemeData(
      shape: RoundedRectangleBorder(borderRadius: Corners.window),
    ),
    bottomSheetTheme: BottomSheetThemeData(
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Corners.window.topLeft),
      ),
    ),
  );
}
