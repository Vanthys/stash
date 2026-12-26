import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../ui/platform.dart';

/// Whether a window this wide gets the desktop layout.
bool usesDesktopLayout(double width) =>
    isDesktop && width >= DesktopLayout.minWidth;

/// How the desktop layout is arranged on this device. Kept between launches.
class DesktopLayout extends ChangeNotifier {
  static const minWidth = 1000.0;

  static const _sidebarKey = 'stash.sidebar_collapsed';

  /// Shows only the sidebar's icons.
  bool sidebarCollapsed = false;

  Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    sidebarCollapsed = prefs.getBool(_sidebarKey) ?? false;
    notifyListeners();
  }

  Future<void> toggleSidebar() async {
    sidebarCollapsed = !sidebarCollapsed;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_sidebarKey, sidebarCollapsed);
  }
}
