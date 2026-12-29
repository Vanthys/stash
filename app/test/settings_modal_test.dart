import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:package_info_plus/package_info_plus.dart';
import 'package:provider/provider.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/link_preview.dart';
import 'package:stash/src/core/services/stash_providers.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/core/services/theme_settings.dart';
import 'package:stash/src/core/services/tray_service.dart';
import 'package:stash/src/core/services/update_checker.dart';
import 'package:stash/src/core/services/window_chrome.dart';
import 'package:stash/src/core/theme.dart';
import 'package:stash/src/core/widgets/sidebar_tile.dart';
import 'package:stash/src/features/pairing/pairing_page.dart';
import 'package:stash/src/features/settings/relay_page.dart';
import 'package:stash/src/features/settings/settings_modal.dart';
import 'package:stash/src/features/settings/whats_new.dart';

class _FakeStash extends StashService {
  /// Holds up saving the relay until it completes.
  final saving = Completer<void>();
  bool left = false;

  @override
  Future<void> setRelay({required String? url, required String? passphrase}) =>
      saving.future;

  @override
  Future<void> announceLeave() async => left = true;

  @override
  Future<void> resetLocalData() async {}
}

late _FakeStash _stash;

Future<void> _open(
  WidgetTester tester, {
  Size size = const Size(1280, 800),
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final chrome = WindowChrome();
  final theme = ThemeSettings();
  await tester.pumpWidget(
    MultiProvider(
      providers: [
        ...stashProviders(() => _stash = _FakeStash()),
        ChangeNotifierProvider.value(value: chrome),
        ChangeNotifierProvider.value(value: theme),
        ChangeNotifierProvider(create: (_) => LinkPreviewService()),
        ChangeNotifierProvider(create: (_) => UpdateChecker(baseUrl: '')),
        ChangeNotifierProvider(create: (_) => TrayService(chrome, theme)),
      ],
      child: MaterialApp(
        theme: stashTheme(Brightness.light, Colors.green),
        home: Scaffold(
          body: Builder(
            builder: (context) => TextButton(
              onPressed: () => showSettingsModal(context),
              child: const Text('Open'),
            ),
          ),
        ),
      ),
    ),
  );
  await tester.tap(find.text('Open'));
  await tester.pumpAndSettle();
}

Finder _group(String label) => find.widgetWithText(SidebarTile, label);
final _modal = find.byType(SettingsModal);

Future<void> _tap(WidgetTester tester, Finder finder) async {
  await tester.tap(finder);
  await tester.pumpAndSettle();
}

Future<void> _escape(WidgetTester tester) async {
  await tester.sendKeyEvent(LogicalKeyboardKey.escape);
  await tester.pumpAndSettle();
}

Future<void> _editRelay(WidgetTester tester) async {
  await _tap(tester, _group('Sync & relay'));
  await _tap(tester, find.text('No relay configured'));
  await _tap(tester, find.text('Add relay'));
  expect(find.byType(RelayEditPage), findsOneWidget);
}

void main() {
  setUp(() {
    SharedPreferences.setMockInitialValues({});
    PackageInfo.setMockInitialValues(
      appName: 'Stash',
      packageName: 'com.vanthys.stash',
      version: '1.0.0',
      buildNumber: '1',
      buildSignature: '',
    );
  });

  final onLinux = TargetPlatformVariant.only(TargetPlatform.linux);

  testWidgets('the groups switch, and Esc, X or a click outside closes it', (
    tester,
  ) async {
    await _open(tester);
    expect(find.text('Pure black'), findsOneWidget);
    await _tap(tester, _group('About'));
    expect(find.text('Pure black'), findsNothing);
    expect(find.text('Source code'), findsOneWidget);
    expect(find.byType(BackButton), findsNothing);
    await _escape(tester);
    expect(_modal, findsNothing);

    await _tap(tester, find.text('Open'));
    await _tap(tester, find.byTooltip('Close'));
    expect(_modal, findsNothing);

    await _tap(tester, find.text('Open'));
    await tester.tapAt(const Offset(20, 400));
    await tester.pumpAndSettle();
    expect(_modal, findsNothing);
    expect(find.text('Open'), findsOneWidget);
  }, variant: onLinux);

  testWidgets('closing it twice at once leaves the page behind it', (
    tester,
  ) async {
    await _open(tester);
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pumpAndSettle();
    expect(_modal, findsNothing);
    expect(find.text('Open'), findsOneWidget);
  }, variant: onLinux);

  testWidgets('what a group opens stays inside, with a way back', (
    tester,
  ) async {
    await _open(tester);
    final box = tester.getRect(
      find.descendant(of: _modal, matching: find.byType(Navigator)),
    );
    Future<void> check(Type page) async {
      expect(find.byType(page), findsOneWidget);
      expect(tester.getRect(find.byType(page)), box);
      expect(_group('About'), findsOneWidget);
    }

    await _tap(tester, _group('About'));
    await _tap(tester, find.text("What's new"));
    await check(ReleaseNotesPage);
    await _escape(tester);
    expect(find.byType(ReleaseNotesPage), findsNothing);
    expect(_modal, findsOneWidget);

    await _tap(tester, _group('Devices'));
    await tester.tap(find.text('Invite device'));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    await check(PairingPage);
    // Its group leads back too.
    await tester.tap(_group('Devices'));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    expect(find.byType(PairingPage), findsNothing);
    expect(find.text('Invite device'), findsOneWidget);
  }, variant: onLinux);

  testWidgets('leaving a changed relay form asks first', (tester) async {
    await _open(tester);
    await _editRelay(tester);
    await _escape(tester);
    expect(find.byType(RelayEditPage), findsNothing, reason: 'unchanged');
    await _tap(tester, find.text('Add relay'));
    await tester.enterText(find.byType(TextField).first, 'https://r.example');
    await tester.pump();

    for (final leave in <Future<void> Function()>[
      () => _escape(tester),
      () => _tap(tester, find.byType(BackButton)),
      () => _tap(tester, find.byTooltip('Close')),
      () => _tap(tester, _group('About')),
      () async {
        await tester.tapAt(const Offset(20, 400));
        await tester.pumpAndSettle();
      },
    ]) {
      await leave();
      expect(find.text('Discard changes?'), findsOneWidget);
      await _tap(tester, find.text('Cancel'));
      expect(find.text('https://r.example'), findsOneWidget);
    }

    await _escape(tester);
    await _tap(tester, find.text('Discard'));
    expect(find.byType(RelayEditPage), findsNothing);
    expect(find.byType(RelayPage), findsOneWidget);

    await _tap(tester, find.text('Add relay'));
    await tester.enterText(find.byType(TextField).first, 'https://r.example');
    await _tap(tester, find.byTooltip('Close'));
    await _tap(tester, find.text('Discard'));
    expect(_modal, findsNothing);
  }, variant: onLinux);

  testWidgets('the relay form stays until it is saved', (tester) async {
    await _open(tester);
    await _editRelay(tester);
    await tester.enterText(find.byType(TextField).first, 'https://r.example');
    await tester.pump();
    await tester.tap(find.text('Save'));
    await tester.pump();
    await tester.tap(_group('About'));
    await tester.pump();
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pump(const Duration(seconds: 1));
    expect(find.byType(RelayEditPage), findsOneWidget);

    _stash.saving.complete();
    await tester.pumpAndSettle();
    expect(find.byType(RelayEditPage), findsNothing);
    expect(find.byType(RelayPage), findsOneWidget);
  }, variant: onLinux);

  testWidgets('leaving the stash closes it', (tester) async {
    await _open(tester);
    await _tap(tester, _group('Leave stash'));
    await _tap(tester, find.text('Leave stash and start over'));
    await _tap(tester, find.text('Leave stash').last);
    expect(_stash.left, isTrue);
    expect(_modal, findsNothing);
    expect(find.text('Open'), findsOneWidget);
  }, variant: onLinux);

  testWidgets('a window made narrow keeps it, with icons for the groups', (
    tester,
  ) async {
    await _open(tester);
    await _editRelay(tester);
    await tester.enterText(find.byType(TextField).first, 'https://r.example');
    tester.view.physicalSize = const Size(400, 600);
    await tester.pumpAndSettle();
    expect(find.text('https://r.example'), findsOneWidget);
    expect(find.byTooltip('About'), findsOneWidget);
    expect(find.text('About'), findsNothing);
  }, variant: onLinux);

  testWidgets('the licenses open inside it too', (tester) async {
    await _open(tester);
    await _tap(tester, _group('About'));
    await tester.tap(find.text('Open source licenses'));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    expect(find.byType(LicensePage), findsOneWidget);
    expect(_group('About'), findsOneWidget);
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    expect(find.byType(LicensePage), findsNothing);
    expect(_modal, findsOneWidget);
  }, variant: onLinux);
}
