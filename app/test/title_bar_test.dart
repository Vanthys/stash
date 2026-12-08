import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/theme_settings.dart';
import 'package:stash/src/core/services/window_chrome.dart';
import 'package:stash/src/core/widgets/title_bar.dart';
import 'package:stash/src/features/settings/desktop_section.dart';

const _channel = MethodChannel('stash/window');

/// Mocks the runner's side of `stash/window` and records the calls.
List<MethodCall> _mockRunner({
  String? buttonLayout,
  double? systemButtonsWidth,
  bool portable = false,
}) {
  final calls = <MethodCall>[];
  TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
      .setMockMethodCallHandler(_channel, (call) async {
        calls.add(call);
        if (call.method == 'getInfo') {
          return {
            'supported': true,
            'resizeEdges': ['top'],
            'buttonLayout': ?buttonLayout,
            'systemButtonsWidth': ?systemButtonsWidth,
          };
        }
        if (call.method == 'setStartMenuShortcut') return portable;
        return null;
      });
  addTearDown(
    () => TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(_channel, null),
  );
  return calls;
}

Future<void> _fromRunner(
  WidgetTester tester,
  String method,
  Map<String, Object?> args,
) async {
  await tester.binding.defaultBinaryMessenger.handlePlatformMessage(
    _channel.name,
    _channel.codec.encodeMethodCall(MethodCall(method, args)),
    (_) {},
  );
  await tester.pump();
}

var _actionTaps = 0;

Widget _page() => Scaffold(
  appBar: StashAppBar(
    title: const Text('Stash'),
    actions: [
      IconButton(
        icon: const Icon(Icons.settings),
        onPressed: () => _actionTaps++,
      ),
    ],
  ),
  body: const Text('page'),
);

Future<WindowChrome> _pump(
  WidgetTester tester, {
  Widget? home,
  ThemeData? theme,
}) async {
  final chrome = WindowChrome();
  await chrome.load();
  await tester.pumpWidget(
    MultiProvider(
      providers: [
        ChangeNotifierProvider.value(value: chrome),
        ChangeNotifierProvider(create: (_) => ThemeSettings()),
      ],
      child: MaterialApp(
        theme: theme,
        builder: (context, child) => WindowFrame(child: child!),
        home: home ?? _page(),
      ),
    ),
  );
  return chrome;
}

/// Windows buttons draw font glyphs, not icons, so they're found by their label.
Finder _windowButton(String label) => find.byWidgetPredicate(
  (w) => w is Semantics && w.properties.label == label,
);

Iterable<String> _methods(List<MethodCall> calls) => calls.map((c) => c.method);

void main() {
  setUp(() {
    SharedPreferences.setMockInitialValues({});
    _actionTaps = 0;
  });

  // Each test clears debugDefaultTargetPlatformOverride at its end: the
  // framework checks it before tear-downs run.

  test('parses gtk-decoration-layout', () {
    final layout = WindowButtonLayout.parseGtk(
      'close,menu:spacer,minimize,maximize',
    );
    expect(layout.start, [WindowButton.close]);
    expect(layout.end, [WindowButton.minimize, WindowButton.maximize]);
    expect(WindowButtonLayout.parseGtk('appmenu').end, isEmpty);
  });

  testWidgets('applies the frame on load and the buttons call the runner', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final calls = _mockRunner();
    await _pump(tester);
    expect(
      calls.map((c) => (c.method, c.arguments)),
      contains(('setCustomFrame', true)),
    );
    expect(find.text('Stash'), findsOneWidget);

    for (final (label, method) in [
      ('Minimize', 'minimize'),
      ('Maximize', 'toggleMaximize'),
      ('Close', 'close'),
    ]) {
      await tester.tap(_windowButton(label));
      await tester.pump();
      expect(calls.last.method, method);
    }
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets(
    'app bar actions stay clear of the window buttons and tap at once',
    (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.windows;
      _mockRunner();
      await _pump(tester);
      expect(
        tester.getRect(find.byIcon(Icons.settings)).right,
        lessThanOrEqualTo(tester.getRect(_windowButton('Minimize')).left),
      );
      await tester.tap(find.byIcon(Icons.settings));
      // No double-tap timeout to wait out.
      expect(_actionTaps, 1);
      debugDefaultTargetPlatformOverride = null;
    },
  );

  testWidgets('the portable build adds a Start menu entry, which can go', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final calls = _mockRunner(portable: true);
    final chrome = WindowChrome();
    await chrome.load();
    expect(chrome.startMenuShortcut, isTrue);
    expect(
      calls.where((c) => c.method == 'setStartMenuShortcut').single.arguments,
      isTrue,
    );

    await chrome.setStartMenuShortcut(false);
    expect(calls.last.method, 'setStartMenuShortcut');
    expect(calls.last.arguments, isFalse);
    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getBool('stash.start_menu_shortcut'), isFalse);

    // The next start keeps it off.
    final again = WindowChrome();
    await again.load();
    expect(again.startMenuShortcut, isFalse);
    expect(calls.last.arguments, isFalse);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('other builds have no Start menu entry to offer', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    _mockRunner();
    final chrome = WindowChrome();
    await chrome.load();
    expect(chrome.startMenuShortcut, isNull);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('pages without an app bar get one to drag by', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final calls = _mockRunner();
    final chrome = await _pump(
      tester,
      home: Builder(
        builder: (context) => Scaffold(
          appBar: StashAppBar.windowOnly(context),
          body: const Text('page'),
        ),
      ),
    );
    final top = Offset(tester.getCenter(find.byType(AppBar)).dx - 100, 20);
    await tester.tapAt(top);
    await tester.pump(kDoubleTapMinTime);
    await tester.tapAt(top);
    await tester.pumpAndSettle();
    expect(_methods(calls), contains('toggleMaximize'));

    await chrome.setEnabled(false);
    await tester.pump();
    expect(find.byType(AppBar), findsNothing);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('double-click and right-click on the drag area', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final calls = _mockRunner();
    await _pump(tester);
    await tester.tap(find.text('Stash'));
    await tester.pump(kDoubleTapMinTime);
    await tester.tap(find.text('Stash'));
    await tester.pumpAndSettle();
    expect(_methods(calls), contains('toggleMaximize'));

    await tester.tap(find.text('Stash'), buttons: kSecondaryButton);
    await tester.pumpAndSettle();
    expect(_methods(calls), contains('showWindowMenu'));
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('follows window state from the runner', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    _mockRunner();
    await _pump(tester);

    await _fromRunner(tester, 'stateChanged', {'maximized': true});
    expect(_windowButton('Restore'), findsOneWidget);

    await _fromRunner(tester, 'stateChanged', {'fullscreen': true});
    expect(_windowButton('Close'), findsNothing);
    expect(find.text('Stash'), findsOneWidget);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('Linux shows only the buttons in gtk-decoration-layout', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.linux;
    _mockRunner(buttonLayout: 'appmenu:close');
    await _pump(tester);
    expect(find.byIcon(Icons.close), findsOneWidget);
    expect(find.byIcon(Icons.minimize), findsNothing);
    expect(find.byIcon(Icons.crop_square), findsNothing);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('the bar takes no more room than its toolbar', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    _mockRunner();
    await _pump(
      tester,
      theme: ThemeData(appBarTheme: const AppBarTheme(toolbarHeight: 48)),
    );
    expect(tester.getRect(find.byType(AppBar)).height, 48);
    expect(tester.getTopLeft(find.text('page')).dy, 48);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('macOS leaves room for the system buttons', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.macOS;
    _mockRunner(buttonLayout: '', systemButtonsWidth: 74);
    await _pump(tester);
    expect(_windowButton('Close'), findsNothing);
    expect(tester.getRect(find.text('Stash')).left, greaterThan(74));
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('the settings switch turns the app title bar off', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final calls = _mockRunner();
    final chrome = await _pump(
      tester,
      home: const Scaffold(body: TitleBarSwitch()),
    );
    await tester.tap(find.text('App title bar'));
    await tester.pumpAndSettle();
    expect(chrome.enabled, isFalse);
    expect(calls.last.method, 'setCustomFrame');
    expect(calls.last.arguments, false);
    expect(_windowButton('Close'), findsNothing);
    expect(
      (await SharedPreferences.getInstance()).getBool('stash.custom_title_bar'),
      isFalse,
    );
    debugDefaultTargetPlatformOverride = null;
  });
}
