import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../ui/platform.dart';

enum ResizeEdge {
  top,
  bottom,
  left,
  right,
  topLeft,
  topRight,
  bottomLeft,
  bottomRight,
}

enum WindowButton { minimize, maximize, close }

/// Which window buttons sit on which side of the title bar.
class WindowButtonLayout {
  final List<WindowButton> start;
  final List<WindowButton> end;

  const WindowButtonLayout({this.start = const [], this.end = const []});

  static const windows = WindowButtonLayout(
    end: [WindowButton.minimize, WindowButton.maximize, WindowButton.close],
  );

  /// Parses GTK's `gtk-decoration-layout`, e.g. "icon:minimize,maximize,close".
  /// Entries other than the three buttons (icon, menu, appmenu, spacer) are dropped.
  factory WindowButtonLayout.parseGtk(String layout) {
    List<WindowButton> side(String names) => [
      for (final name in names.split(','))
        ?WindowButton.values.asNameMap()[name.trim()],
    ];
    final colon = layout.indexOf(':');
    if (colon < 0) return WindowButtonLayout(start: side(layout));
    return WindowButtonLayout(
      start: side(layout.substring(0, colon)),
      end: side(layout.substring(colon + 1)),
    );
  }
}

/// The app-drawn title bar on Windows, Linux and macOS, and showing or hiding
/// the window for the tray. Talks to the runners over `stash/window` (see `windows/runner/window_chrome.cpp`,
/// `linux/runner/window_chrome.cc`, `macos/Runner/MainFlutterWindow.swift`).
class WindowChrome extends ChangeNotifier {
  static const _channel = MethodChannel('stash/window');
  static const _enabledKey = 'stash.custom_title_bar';
  static const _startMenuKey = 'stash.start_menu_shortcut';

  /// Platforms whose runner implements the channel.
  static bool get platformHasChrome => isDesktop;

  /// The user setting. Off uses the system title bar.
  bool enabled = true;

  /// False when the runner doesn't implement the channel.
  bool supported = false;

  /// Edges the app draws resize handles for; the rest are handled natively.
  Set<ResizeEdge> resizeEdges = const {};

  /// Empty when the system draws the buttons itself (macOS).
  WindowButtonLayout buttonLayout = WindowButtonLayout.windows;

  /// Room the system's own buttons take at the start of the title bar.
  double systemButtonsWidth = 0;

  bool maximized = false;
  bool fullscreen = false;
  bool focused = true;
  bool visible = true;

  /// Windows: the taskbar uses the light theme, so tray icons should be dark.
  bool taskbarLight = false;

  /// The portable Windows build's Start menu entry, on by default; null
  /// where there is none to offer, like a build from `flutter run`.
  bool? startMenuShortcut;

  bool get isActive => supported && enabled && !fullscreen;

  /// Awaited before `runApp`, so the frame is set before the window first shows.
  Future<void> load() async {
    if (!platformHasChrome) return;
    final prefs = await SharedPreferences.getInstance();
    enabled = prefs.getBool(_enabledKey) ?? true;
    _channel.setMethodCallHandler(_onNativeCall);
    try {
      final info = await _channel.invokeMapMethod<String, Object?>('getInfo');
      if (info != null) _applyInfo(info);
      if (supported) {
        await _channel.invokeMethod<void>('setCustomFrame', enabled);
      }
      if (supported && defaultTargetPlatform == TargetPlatform.windows) {
        // Also moves the entry along with a moved folder.
        final on = prefs.getBool(_startMenuKey) ?? true;
        final available = await _channel.invokeMethod<bool>(
          'setStartMenuShortcut',
          on,
        );
        startMenuShortcut = available == true ? on : null;
      }
    } on MissingPluginException {
      supported = false;
    }
    notifyListeners();
  }

  Future<void> setEnabled(bool on) async {
    if (on == enabled) return;
    enabled = on;
    notifyListeners();
    if (supported) await _channel.invokeMethod<void>('setCustomFrame', on);
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_enabledKey, on);
  }

  Future<void> setStartMenuShortcut(bool on) async {
    if (startMenuShortcut == null || on == startMenuShortcut) return;
    startMenuShortcut = on;
    notifyListeners();
    await _channel.invokeMethod<bool>('setStartMenuShortcut', on);
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_startMenuKey, on);
  }

  Future<void> startDrag() => _channel.invokeMethod<void>('startDrag');

  Future<void> startResize(ResizeEdge edge) =>
      _channel.invokeMethod<void>('startResize', edge.name);

  Future<void> minimize() => _channel.invokeMethod<void>('minimize');

  Future<void> toggleMaximize() =>
      _channel.invokeMethod<void>('toggleMaximize');

  Future<void> close() => _channel.invokeMethod<void>('close');

  /// Whether closing the window only hides it, for running in the tray.
  Future<void> setHideOnClose(bool on) =>
      _channel.invokeMethod<void>('setHideOnClose', on);

  /// Shows the window, hidden or not, and brings it to the front.
  Future<void> show() => _channel.invokeMethod<void>('show');

  Future<void> hide() => _channel.invokeMethod<void>('hide');

  /// The tray icon's click: hides the window if it was in front, else shows
  /// it, also when it's open behind other windows.
  Future<void> toggle() => _channel.invokeMethod<void>('toggle');

  Color? _background;

  /// Painted before Flutter's first frame after the window shows, so
  /// reopening it from the tray doesn't flash white. Windows only; repeats
  /// are skipped.
  void setBackgroundColor(Color color) {
    if (!supported || defaultTargetPlatform != TargetPlatform.windows) return;
    if (color == _background) return;
    _background = color;
    unawaited(
      _channel.invokeMethod<void>('setBackgroundColor', color.toARGB32()),
    );
  }

  /// Ends the app, even while closing only hides the window.
  Future<void> quit() => _channel.invokeMethod<void>('quit');

  /// Opens the system window menu at the pointer.
  Future<void> showWindowMenu() =>
      _channel.invokeMethod<void>('showWindowMenu');

  Future<void> _onNativeCall(MethodCall call) async {
    final args = (call.arguments as Map?)?.cast<String, Object?>() ?? const {};
    switch (call.method) {
      case 'stateChanged':
        maximized = args['maximized'] as bool? ?? maximized;
        fullscreen = args['fullscreen'] as bool? ?? fullscreen;
        focused = args['focused'] as bool? ?? focused;
        visible = args['visible'] as bool? ?? visible;
        taskbarLight = args['taskbarLight'] as bool? ?? taskbarLight;
      case 'infoChanged':
        _applyInfo(args);
      default:
        return;
    }
    notifyListeners();
  }

  void _applyInfo(Map<String, Object?> info) {
    supported = info['supported'] as bool? ?? false;
    resizeEdges = {
      for (final name
          in (info['resizeEdges'] as List?)?.cast<String>() ?? const <String>[])
        ?ResizeEdge.values.asNameMap()[name],
    };
    final layout = info['buttonLayout'] as String?;
    buttonLayout = layout == null
        ? WindowButtonLayout.windows
        : WindowButtonLayout.parseGtk(layout);
    systemButtonsWidth = (info['systemButtonsWidth'] as num?)?.toDouble() ?? 0;
    maximized = info['maximized'] as bool? ?? maximized;
    fullscreen = info['fullscreen'] as bool? ?? fullscreen;
    visible = info['visible'] as bool? ?? visible;
    taskbarLight = info['taskbarLight'] as bool? ?? taskbarLight;
  }
}
