import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/theme_settings.dart';
import 'package:stash/src/core/services/window_chrome.dart';
import 'package:stash/src/core/widgets/title_bar.dart';
import 'package:stash/src/features/settings/appearance_section.dart';

const _channel = MethodChannel('stash/window');

/// Mocks the runner's side of `stash/window` and records the calls.
List<MethodCall> _mockRunner({String? buttonLayout}) {
  final calls = <MethodCall>[];
  TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(_channel, (call) async {
    calls.add(call);
    if (call.method == 'getInfo') {
      return {
        'supported': true,
        'resizeEdges': ['top'],
        'buttonLayout': ?buttonLayout,
      };
    }
    return null;
  });
  addTearDown(
    () => TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(_channel, null),
  );
  return calls;
}

Future<void> _fromRunner(WidgetTester tester, String method, Map<String, Object?> args) async {
  await tester.binding.defaultBinaryMessenger.handlePlatformMessage(
    _channel.name,
    _channel.codec.encodeMethodCall(MethodCall(method, args)),
    (_) {},
  );
  await tester.pump();
}

Future<WindowChrome> _pump(WidgetTester tester, {Widget home = const Scaffold(body: Text('page'))}) async {
  final chrome = WindowChrome();
  await chrome.load();
  await tester.pumpWidget(
    MultiProvider(
      providers: [
        ChangeNotifierProvider.value(value: chrome),
        ChangeNotifierProvider(create: (_) => ThemeSettings()),
      ],
      child: MaterialApp(
        builder: (context, child) => WindowFrame(child: child!),
        home: home,
      ),
    ),
  );
  return chrome;
}

Iterable<String> _methods(List<MethodCall> calls) => calls.map((c) => c.method);

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  // Each test clears debugDefaultTargetPlatformOverride at its end: the
  // framework checks it before tear-downs run.

  test('parses gtk-decoration-layout', () {
    final layout = WindowButtonLayout.parseGtk('close,menu:spacer,minimize,maximize');
    expect(layout.start, [WindowButton.close]);
    expect(layout.end, [WindowButton.minimize, WindowButton.maximize]);
    expect(WindowButtonLayout.parseGtk('appmenu').end, isEmpty);
  });

  testWidgets('applies the frame on load and the buttons call the runner', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final calls = _mockRunner();
    await _pump(tester);
    expect(calls.map((c) => (c.method, c.arguments)), contains(('setCustomFrame', true)));
    expect(find.text('Stash'), findsOneWidget);

    for (final (icon, method) in [
      (Icons.minimize, 'minimize'),
      (Icons.crop_square, 'toggleMaximize'),
      (Icons.close, 'close'),
    ]) {
      await tester.tap(find.byIcon(icon));
      await tester.pump();
      expect(calls.last.method, method);
    }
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
    expect(find.byIcon(Icons.filter_none), findsOneWidget);

    await _fromRunner(tester, 'stateChanged', {'fullscreen': true});
    expect(find.text('Stash'), findsNothing);
    expect(find.text('page'), findsOneWidget);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('Linux shows only the buttons in gtk-decoration-layout', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.linux;
    _mockRunner(buttonLayout: 'appmenu:close');
    await _pump(tester);
    expect(find.byIcon(Icons.close), findsOneWidget);
    expect(find.byIcon(Icons.minimize), findsNothing);
    expect(find.byIcon(Icons.crop_square), findsNothing);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('the settings switch turns the app title bar off', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final calls = _mockRunner();
    final chrome = await _pump(
      tester,
      home: const Scaffold(body: SingleChildScrollView(child: AppearanceBody())),
    );
    await tester.tap(find.text('App title bar'));
    await tester.pumpAndSettle();
    expect(chrome.enabled, isFalse);
    expect(calls.last.method, 'setCustomFrame');
    expect(calls.last.arguments, false);
    expect(find.text('Stash'), findsNothing);
    expect((await SharedPreferences.getInstance()).getBool('stash.custom_title_bar'), isFalse);
    debugDefaultTargetPlatformOverride = null;
  });
}
