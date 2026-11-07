import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/theme_settings.dart';
import 'package:stash/src/core/services/tray_service.dart';
import 'package:stash/src/core/services/window_chrome.dart';
import 'package:stash/src/rust/api/tray.dart' show TrayMenuIcons;

class _FakeTray extends TrayBackend {
  bool hasHost = true;
  bool running = false;
  final icons = <String>[];
  final latest = <String?>[];
  int menuIconSets = 0;
  bool? showCopy;
  final actionsOut = StreamController<TrayAction>.broadcast();

  @override
  bool available() => hasHost;
  @override
  Stream<TrayAction> actions() => actionsOut.stream;
  @override
  void start(
    Uint8List png, {
    required bool template,
    required TrayMenuIcons menuIcons,
    required bool showCopy,
  }) {
    this.showCopy = showCopy;
    running = true;
    menuIconSets++;
    icons.add('start');
  }

  @override
  void setIcon(Uint8List png, {required bool template}) => icons.add('set');
  @override
  void setMenuIcons(TrayMenuIcons icons) => menuIconSets++;
  @override
  void setLatest(String? text) => latest.add(text);
  @override
  void setShowCopy(bool show) => showCopy = show;
  @override
  void stop() => running = false;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const channel = MethodChannel('stash/window');
  late List<MethodCall> calls;
  late _FakeTray tray;
  late WindowChrome window;

  Future<void> windowState(Map<String, Object?> state) =>
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .handlePlatformMessage(
            'stash/window',
            const StandardMethodCodec().encodeMethodCall(
              MethodCall('stateChanged', state),
            ),
            (_) {},
          );

  setUp(() async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    calls = [];
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (call) async {
          calls.add(call);
          return call.method == 'getInfo'
              ? {'supported': true, 'visible': true}
              : null;
        });
    SharedPreferences.setMockInitialValues({});
    window = WindowChrome();
    await window.load();
    calls.clear();
    tray = _FakeTray();
  });

  tearDown(() {
    debugDefaultTargetPlatformOverride = null;
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, null);
  });

  test('off by default: no tray, closing quits', () async {
    SharedPreferences.setMockInitialValues({});
    final service = TrayService(window, ThemeSettings(), tray);
    await service.load();
    expect(service.enabled, isFalse);
    expect(tray.running, isFalse);
    expect(calls, isEmpty);
  });

  test(
    'turning it on starts the tray and hides on close, and persists',
    () async {
      SharedPreferences.setMockInitialValues({});
      final service = TrayService(window, ThemeSettings(), tray);
      await service.load();
      await service.setEnabled(true);
      expect(tray.running, isTrue);
      expect(
        calls.map((c) => (c.method, c.arguments)),
        contains(('setHideOnClose', true)),
      );
      final prefs = await SharedPreferences.getInstance();
      expect(prefs.getBool('stash.tray_enabled'), isTrue);

      calls.clear();
      await service.setEnabled(false);
      expect(tray.running, isFalse);
      expect(
        calls.map((c) => (c.method, c.arguments)),
        contains(('setHideOnClose', false)),
      );
    },
  );

  test('starts on load when the setting is on', () async {
    SharedPreferences.setMockInitialValues({'stash.tray_enabled': true});
    final service = TrayService(window, ThemeSettings(), tray);
    await service.load();
    expect(tray.running, isTrue);
  });

  test('stays off without a tray host', () async {
    SharedPreferences.setMockInitialValues({'stash.tray_enabled': true});
    tray.hasHost = false;
    final service = TrayService(window, ThemeSettings(), tray);
    await service.load();
    expect(service.available, isFalse);
    expect(tray.running, isFalse);

    tray.hasHost = true;
    await service.refreshAvailable();
    expect(tray.running, isTrue);
  });

  test('turning it off shows a hidden window again', () async {
    SharedPreferences.setMockInitialValues({'stash.tray_enabled': true});
    final service = TrayService(window, ThemeSettings(), tray);
    await service.load();
    await windowState({'visible': false});
    calls.clear();
    await service.setEnabled(false);
    expect(calls.map((c) => c.method), contains('show'));
  });

  test('tray actions drive the window', () async {
    SharedPreferences.setMockInitialValues({'stash.tray_enabled': true});
    final service = TrayService(window, ThemeSettings(), tray);
    await service.load();
    calls.clear();

    tray.actionsOut.add(TrayAction.showWindow);
    await pumpEventQueue();
    expect(calls.last.method, 'show');

    tray.actionsOut.add(TrayAction.toggleWindow);
    await pumpEventQueue();
    expect(calls.last.method, 'toggle');

    tray.actionsOut.add(TrayAction.quit);
    await pumpEventQueue();
    expect(calls.last.method, 'quit');
  });

  test('switches to the dark icon on a light taskbar', () async {
    SharedPreferences.setMockInitialValues({'stash.tray_enabled': true});
    final service = TrayService(window, ThemeSettings(), tray);
    await service.load();
    expect(tray.icons, hasLength(1));
    await windowState({'taskbarLight': true});
    await pumpEventQueue();
    expect(tray.icons, hasLength(2));
    expect(tray.icons.last, 'set');
  });

  test('close to tray can be turned off with the icon on', () async {
    SharedPreferences.setMockInitialValues({'stash.tray_enabled': true});
    final service = TrayService(window, ThemeSettings(), tray);
    await service.load();
    calls.clear();
    await service.setCloseToTray(false);
    expect(tray.running, isTrue);
    expect(calls.map((c) => (c.method, c.arguments)), [
      ('setHideOnClose', false),
    ]);
    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getBool('stash.close_to_tray'), isFalse);
  });

  test('a chosen icon colour replaces the icon and persists', () async {
    SharedPreferences.setMockInitialValues({'stash.tray_enabled': true});
    final service = TrayService(window, ThemeSettings(), tray);
    await service.load();
    await service.setIconColor(TrayIconColor.black);
    await pumpEventQueue();
    expect(tray.icons, ['start', 'set']);
    // Black is already shown, so the light taskbar changes nothing.
    await windowState({'taskbarLight': true});
    await pumpEventQueue();
    expect(tray.icons, hasLength(2));
    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getString('stash.tray_icon_color'), 'black');
  });

  test(
    'menu entries become requests; only copy keeps the window hidden',
    () async {
      SharedPreferences.setMockInitialValues({'stash.tray_enabled': true});
      final service = TrayService(window, ThemeSettings(), tray);
      await service.load();
      final requests = <TrayRequest>[];
      service.requests.listen(requests.add);
      calls.clear();

      tray.actionsOut.add(TrayAction.copyLatest);
      await pumpEventQueue();
      expect(requests, [TrayRequest.copyLatest]);
      expect(calls.map((c) => c.method), isNot(contains('show')));

      tray.actionsOut.add(TrayAction.newNote);
      await pumpEventQueue();
      tray.actionsOut.add(TrayAction.paste);
      await pumpEventQueue();
      expect(requests, [
        TrayRequest.copyLatest,
        TrayRequest.newNote,
        TrayRequest.paste,
      ]);
      expect(calls.where((c) => c.method == 'show'), hasLength(2));
    },
  );

  test('the latest note reaches the menu, also once it starts', () async {
    SharedPreferences.setMockInitialValues({});
    final service = TrayService(window, ThemeSettings(), tray);
    await service.load();
    service.setLatest('milk');
    expect(tray.latest, isEmpty);

    await service.setEnabled(true);
    expect(tray.latest, ['milk']);
    service.setLatest('milk');
    service.setLatest(null);
    expect(tray.latest, ['milk', null]);
  });

  test('menu icons are drawn on start and redrawn on a theme change', () async {
    SharedPreferences.setMockInitialValues({'stash.tray_enabled': true});
    final service = TrayService(window, ThemeSettings(), tray);
    await service.load();
    expect(tray.menuIconSets, 1);
    service.didChangePlatformBrightness();
    await pumpEventQueue();
    expect(tray.menuIconSets, 2);
  });

  test('copy latest is on by default, can be hidden, and persists', () async {
    SharedPreferences.setMockInitialValues({'stash.tray_enabled': true});
    final service = TrayService(window, ThemeSettings(), tray);
    await service.load();
    expect(tray.showCopy, isTrue);

    await service.setShowCopyLatest(false);
    expect(tray.showCopy, isFalse);
    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getBool('stash.tray_copy_latest'), isFalse);

    // Starts without it next time.
    final next = _FakeTray();
    await TrayService(window, ThemeSettings(), next).load();
    expect(next.showCopy, isFalse);
  });
}
