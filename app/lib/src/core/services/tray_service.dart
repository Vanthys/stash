import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart' show Colors, Icons, IconData;
import 'package:flutter/services.dart' show rootBundle;
import 'package:flutter/widgets.dart'
    show WidgetsBinding, WidgetsBindingObserver;
import 'package:shared_preferences/shared_preferences.dart';

import '../../rust/api/tray.dart' as rust;
import '../icon/render.dart';
import 'app_log.dart';
import 'theme_settings.dart';
import 'window_chrome.dart';

export '../../rust/api/tray.dart' show TrayAction;

/// The tray icon, in `desktop/tray` behind the bridge. Only for tests to
/// replace.
class TrayBackend {
  const TrayBackend();

  bool available() => rust.trayAvailable();
  Stream<rust.TrayAction> actions() => rust.trayActions();
  void start(
    Uint8List png, {
    required bool template,
    required rust.TrayMenuIcons menuIcons,
    required bool showCopy,
  }) => rust.trayStart(
    png: png,
    template: template,
    tooltip: 'Stash',
    menuIcons: menuIcons,
    showCopy: showCopy,
  );
  void setIcon(Uint8List png, {required bool template}) =>
      rust.traySetIcon(png: png, template: template);
  void setMenuIcons(rust.TrayMenuIcons icons) =>
      rust.traySetMenuIcons(menuIcons: icons);
  void setLatest(String? text) => rust.traySetLatest(text: text);
  void setShowCopy(bool show) => rust.traySetShowCopy(show_: show);
  void stop() => rust.trayStop();
}

enum TrayIconColor {
  /// White on dark trays, black on light ones; the menu bar's own tint on
  /// macOS.
  auto('Automatic'),
  white('White'),
  black('Black'),
  accent('Accent');

  final String label;
  const TrayIconColor(this.label);
}

/// Tray menu entries that act on the stash, for the home page to carry out.
enum TrayRequest {
  /// Opens compose. The window is shown first.
  newNote,

  /// Opens compose with the clipboard's text. The window is shown first.
  paste,

  /// The newest note or link to the clipboard, without showing the window.
  copyLatest,
}

/// The tray icon, and keeping stash running in it when the window is closed,
/// so sync keeps going. Desktop only.
class TrayService extends ChangeNotifier with WidgetsBindingObserver {
  TrayService(this._window, this._theme, [this._backend = const TrayBackend()]);

  final WindowChrome _window;
  final ThemeSettings _theme;
  final TrayBackend _backend;

  static const _enabledKey = 'stash.tray_enabled';
  static const _closeKey = 'stash.close_to_tray';
  static const _colorKey = 'stash.tray_icon_color';
  static const _copyKey = 'stash.tray_copy_latest';

  /// The pixel sizes in assets/icon/tray/.
  static const _sizes = [16, 20, 24, 32, 48];

  static bool get platformHasTray =>
      !kIsWeb &&
      (defaultTargetPlatform == TargetPlatform.windows ||
          defaultTargetPlatform == TargetPlatform.linux ||
          defaultTargetPlatform == TargetPlatform.macOS);

  /// Show the tray icon.
  bool enabled = false;

  /// Closing the window only hides it while the icon shows.
  bool closeToTray = true;

  TrayIconColor iconColor = TrayIconColor.auto;

  /// "Copy latest" in the menu, which previews the newest note's text.
  bool showCopyLatest = true;

  /// Whether the desktop shows tray icons. Linux needs a StatusNotifier host,
  /// which GNOME only has with the AppIndicator extension.
  bool available = false;

  /// The icon is showing.
  bool get running => _running;

  bool _running = false;
  String? _iconKey;
  String? _latest;
  StreamSubscription<rust.TrayAction>? _actions;
  final _requests = StreamController<TrayRequest>.broadcast();

  /// Dropped while nothing listens, e.g. during onboarding.
  Stream<TrayRequest> get requests => _requests.stream;

  Future<void> load() async {
    if (!platformHasTray) return;
    final prefs = await SharedPreferences.getInstance();
    enabled = prefs.getBool(_enabledKey) ?? false;
    closeToTray = prefs.getBool(_closeKey) ?? true;
    showCopyLatest = prefs.getBool(_copyKey) ?? true;
    iconColor =
        TrayIconColor.values.asNameMap()[prefs.getString(_colorKey)] ??
        TrayIconColor.auto;
    available = _checkAvailable();
    _window.addListener(_onWindowChanged);
    WidgetsBinding.instance.addObserver(this);
    _theme.addListener(_onIconInputsChanged);
    if (enabled && available) await _start();
    notifyListeners();
  }

  /// The desktop can gain a tray host while stash runs, e.g. once the GNOME
  /// extension is turned on.
  Future<void> refreshAvailable() async {
    if (!platformHasTray) return;
    final now = _checkAvailable();
    if (now == available) return;
    available = now;
    if (enabled) await (available ? _start() : _stop());
    notifyListeners();
  }

  Future<void> setEnabled(bool on) async {
    if (on == enabled) return;
    enabled = on;
    notifyListeners();
    await (on && available ? _start() : _stop());
    await (await SharedPreferences.getInstance()).setBool(_enabledKey, on);
  }

  Future<void> setCloseToTray(bool on) async {
    if (on == closeToTray) return;
    closeToTray = on;
    notifyListeners();
    await _applyHideOnClose();
    await (await SharedPreferences.getInstance()).setBool(_closeKey, on);
  }

  Future<void> setIconColor(TrayIconColor color) async {
    if (color == iconColor) return;
    iconColor = color;
    notifyListeners();
    _onIconInputsChanged();
    await (await SharedPreferences.getInstance()).setString(
      _colorKey,
      color.name,
    );
  }

  Future<void> setShowCopyLatest(bool on) async {
    if (on == showCopyLatest) return;
    showCopyLatest = on;
    notifyListeners();
    if (_running) {
      try {
        _backend.setShowCopy(on);
      } catch (e) {
        AppLog.instance.warning('tray menu: $e');
      }
    }
    await (await SharedPreferences.getInstance()).setBool(_copyKey, on);
  }

  bool _checkAvailable() {
    try {
      return _backend.available();
    } catch (e) {
      AppLog.instance.warning('tray: $e');
      return false;
    }
  }

  Future<void> _start() async {
    if (_running) return;
    try {
      final (key, render) = _icon();
      _iconKey = key;
      _backend.start(
        await render(),
        template: _template,
        menuIcons: await _menuIcons(),
        showCopy: showCopyLatest,
      );
    } catch (e) {
      AppLog.instance.warning('tray failed to start: $e');
      return;
    }
    _running = true;
    _backend.setLatest(_latest);
    _actions ??= _backend.actions().listen(_onAction);
    await _applyHideOnClose();
  }

  Future<void> _stop() async {
    if (!_running) return;
    _running = false;
    _backend.stop();
    await _applyHideOnClose();
    // Nothing left to bring a hidden window back.
    if (!_window.visible) await _window.show();
  }

  Future<void> _applyHideOnClose() =>
      _window.setHideOnClose(_running && closeToTray);

  Future<void> _request(TrayRequest request) async {
    if (request != TrayRequest.copyLatest) await _window.show();
    _requests.add(request);
  }

  void _onAction(rust.TrayAction action) {
    switch (action) {
      case rust.TrayAction.newNote:
        unawaited(_request(TrayRequest.newNote));
      case rust.TrayAction.paste:
        unawaited(_request(TrayRequest.paste));
      case rust.TrayAction.copyLatest:
        unawaited(_request(TrayRequest.copyLatest));
      case rust.TrayAction.toggleWindow:
        unawaited(_window.toggle());
      case rust.TrayAction.showWindow:
        unawaited(_window.show());
      case rust.TrayAction.quit:
        unawaited(_window.quit());
    }
  }

  /// The taskbar theme picks the automatic colour on Windows.
  void _onWindowChanged() => _onIconInputsChanged();

  /// What "Copy latest" would copy, shown in the menu. Null disables it.
  void setLatest(String? text) {
    if (text == _latest) return;
    _latest = text;
    if (_running) _backend.setLatest(text);
  }

  /// Menu icons follow the system's dark or light mode, as the menu does.
  @override
  void didChangePlatformBrightness() {
    if (!_running) return;
    unawaited(() async {
      try {
        _backend.setMenuIcons(await _menuIcons());
      } catch (e) {
        AppLog.instance.warning('tray menu icons: $e');
      }
    }());
  }

  static const _menuGlyphs = (
    open: Icons.open_in_new,
    newNote: Icons.add,
    paste: Icons.content_paste,
    copy: Icons.content_copy,
    quit: Icons.power_settings_new,
  );

  /// Material icons for the menu entries: black templates that macOS tints,
  /// white or black to match a Windows menu. Linux uses its icon theme.
  Future<rust.TrayMenuIcons> _menuIcons() async {
    if (defaultTargetPlatform == TargetPlatform.linux) {
      final none = Uint8List(0);
      return rust.TrayMenuIcons(
        open: none,
        newNote: none,
        paste: none,
        copy: none,
        quit: none,
      );
    }
    final macOS = defaultTargetPlatform == TargetPlatform.macOS;
    final dark =
        PlatformDispatcher.instance.platformBrightness == Brightness.dark;
    final color = macOS || !dark ? Colors.black : Colors.white;
    // macOS shows them at 16pt, so 32px stays sharp on Retina screens.
    final size = macOS ? 32 : (16 * _ratio).round();
    Future<Uint8List> draw(IconData icon) => renderGlyphPng(icon, color, size);
    return rust.TrayMenuIcons(
      open: await draw(_menuGlyphs.open),
      newNote: await draw(_menuGlyphs.newNote),
      paste: await draw(_menuGlyphs.paste),
      copy: await draw(_menuGlyphs.copy),
      quit: await draw(_menuGlyphs.quit),
    );
  }

  void _onIconInputsChanged() {
    if (!_running) return;
    final (key, render) = _icon();
    if (key == _iconKey) return;
    _iconKey = key;
    unawaited(_setIcon(render));
  }

  Future<void> _setIcon(Future<Uint8List> Function() render) async {
    try {
      _backend.setIcon(await render(), template: _template);
    } catch (e) {
      AppLog.instance.warning('tray icon: $e');
    }
  }

  /// macOS tints a template icon to the menu bar itself.
  bool get _template =>
      defaultTargetPlatform == TargetPlatform.macOS &&
      iconColor == TrayIconColor.auto;

  /// The icon to show, and a key that changes with it.
  (String, Future<Uint8List> Function()) _icon() {
    final size = _pixelSize();
    if (iconColor == TrayIconColor.accent) {
      final color = _theme.accentColor;
      return (
        'accent ${color.toARGB32()} $size',
        () => renderSilhouettePng(color, size),
      );
    }
    final black = switch (iconColor) {
      TrayIconColor.white => false,
      TrayIconColor.black => true,
      // Black is the template on macOS. Linux trays give no hint, and are
      // dark on most desktops.
      _ => switch (defaultTargetPlatform) {
        TargetPlatform.macOS => true,
        TargetPlatform.windows => _window.taskbarLight,
        _ => false,
      },
    };
    final asset =
        'assets/icon/tray/tray_${black ? 'black' : 'white'}_$size.png';
    return (
      asset,
      () async => (await rootBundle.load(asset)).buffer.asUint8List(),
    );
  }

  /// Tray icons are 16 logical pixels on Windows and macOS, and about 22 on
  /// Linux panels.
  int _pixelSize() {
    final logical = defaultTargetPlatform == TargetPlatform.linux ? 22 : 16;
    return _sizes.firstWhere(
      (s) => s >= logical * _ratio,
      orElse: () => _sizes.last,
    );
  }

  static double get _ratio {
    final views = PlatformDispatcher.instance.views;
    return views.isEmpty ? 1.0 : views.first.devicePixelRatio;
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _window.removeListener(_onWindowChanged);
    _theme.removeListener(_onIconInputsChanged);
    unawaited(_actions?.cancel());
    unawaited(_requests.close());
    if (_running) _backend.stop();
    super.dispose();
  }
}
