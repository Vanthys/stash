import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../ui/platform.dart';

/// Whether a window this wide gets the desktop layout.
bool usesDesktopLayout(double width) =>
    isDesktop && width >= DesktopLayout.minWidth;

/// Where the desktop layout shows an open item.
enum ItemPlace { modal, side, fullscreen }

/// The parts of the sidebar's groups that fold away.
enum SidebarSection { pinned, named, unnamed }

/// How the desktop layout is arranged on this device. Kept between launches.
class DesktopLayout extends ChangeNotifier {
  static const minWidth = 1000.0;

  static const _sidebarKey = 'stash.sidebar_collapsed';
  static const _foldedKey = 'stash.sidebar_folded';
  static const _placeKey = 'stash.item_place';
  static const _windowedKey = 'stash.item_place_windowed';
  static const _sideWidthKey = 'stash.side_width';

  static const _minSideWidth = 360.0;
  static const _minCardsWidth = 360.0;

  /// Shows only the sidebar's icons.
  bool sidebarCollapsed = false;

  Set<SidebarSection> _folded = {};

  bool isFolded(SidebarSection section) => _folded.contains(section);

  ItemPlace itemPlace = ItemPlace.modal;

  /// Where an item goes when it leaves fullscreen.
  ItemPlace _windowedPlace = ItemPlace.modal;

  double _sideWidth = 500;

  /// The side pane's width where it shares [available] with the cards.
  double sideWidthIn(double available) =>
      _sideWidth.clamp(_minSideWidth, available - _minCardsWidth);

  Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    sidebarCollapsed = prefs.getBool(_sidebarKey) ?? false;
    final folded = prefs.getStringList(_foldedKey) ?? const [];
    _folded = {
      for (final section in SidebarSection.values)
        if (folded.contains(section.name)) section,
    };
    itemPlace =
        ItemPlace.values.asNameMap()[prefs.getString(_placeKey)] ??
        ItemPlace.modal;
    if (itemPlace != ItemPlace.fullscreen) {
      _windowedPlace = itemPlace;
    } else if (prefs.getString(_windowedKey) == ItemPlace.side.name) {
      _windowedPlace = ItemPlace.side;
    }
    _sideWidth = prefs.getDouble(_sideWidthKey) ?? _sideWidth;
    notifyListeners();
  }

  Future<void> toggleSidebar() async {
    sidebarCollapsed = !sidebarCollapsed;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_sidebarKey, sidebarCollapsed);
  }

  Future<void> toggleSection(SidebarSection section) async {
    if (!_folded.remove(section)) _folded.add(section);
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setStringList(_foldedKey, [for (final s in _folded) s.name]);
  }

  Future<void> setItemPlace(ItemPlace place) async {
    itemPlace = place;
    if (place != ItemPlace.fullscreen) _windowedPlace = place;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_placeKey, place.name);
    await prefs.setString(_windowedKey, _windowedPlace.name);
  }

  Future<void> exitFullscreen() => setItemPlace(_windowedPlace);

  /// Not kept until [saveSideWidth], so a drag doesn't write on every move.
  void setSideWidth(double width) {
    _sideWidth = width;
    notifyListeners();
  }

  Future<void> saveSideWidth() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setDouble(_sideWidthKey, _sideWidth);
  }
}
