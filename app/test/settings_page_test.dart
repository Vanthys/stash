import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:package_info_plus/package_info_plus.dart';
import 'package:provider/provider.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/link_preview.dart';
import 'package:stash/src/core/services/stash_providers.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/core/services/theme_settings.dart';
import 'package:stash/src/core/services/update_checker.dart';
import 'package:stash/src/features/settings/settings_page.dart';

Widget _app() => MultiProvider(
  providers: [
    ...stashProviders(StashService.new),
    ChangeNotifierProvider(create: (_) => ThemeSettings()),
    ChangeNotifierProvider(create: (_) => LinkPreviewService()),
    ChangeNotifierProvider(create: (_) => UpdateChecker(baseUrl: '')),
  ],
  child: const MaterialApp(home: SettingsPage()),
);

Future<void> _size(WidgetTester tester, Size size) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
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

  testWidgets('narrow: groups list, tapping one opens its page', (
    tester,
  ) async {
    await _size(tester, const Size(400, 900));
    await tester.pumpWidget(_app());
    for (final title in [
      'Appearance',
      'Sync & relay',
      'Devices',
      'Troubleshooting',
      'About',
    ]) {
      expect(find.text(title), findsOneWidget, reason: title);
    }
    expect(find.byType(ListTile), findsNWidgets(5));
    await tester.tap(find.text('Appearance'));
    await tester.pumpAndSettle();
    expect(find.text('Pure black'), findsOneWidget);
    expect(find.text('Accent color'), findsOneWidget);
    expect(find.text('Link previews'), findsOneWidget);
  });

  testWidgets(
    'wide: list and detail side by side, selection switches the pane',
    (tester) async {
      await _size(tester, const Size(1400, 900));
      await tester.pumpWidget(_app());
      expect(find.text('Pure black'), findsOneWidget);
      await tester.tap(find.text('About'));
      await tester.pumpAndSettle();
      expect(find.text('Open source licenses'), findsOneWidget);
      expect(find.text('Pure black'), findsNothing);
      expect(find.text("This build doesn't check for updates"), findsOneWidget);
      await tester.tap(find.text('Troubleshooting'));
      await tester.pumpAndSettle();
      expect(find.text('Copy diagnostics'), findsOneWidget);
      expect(find.text('Logs'), findsOneWidget);
      await tester.tap(find.text('Devices').first);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Leave stash'));
      await tester.pumpAndSettle();
      expect(find.text('Leave this stash?'), findsOneWidget);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(find.text('Leave this stash?'), findsNothing);
    },
  );

  testWidgets('pure black disables the theme mode choice', (tester) async {
    await _size(tester, const Size(1400, 900));
    await tester.pumpWidget(_app());
    final modes = find.byType(SegmentedButton<ThemeMode>);
    expect(
      tester.widget<SegmentedButton<ThemeMode>>(modes).onSelectionChanged,
      isNotNull,
    );
    await tester.tap(find.byType(Switch).first);
    await tester.pumpAndSettle();
    expect(
      tester.widget<SegmentedButton<ThemeMode>>(modes).onSelectionChanged,
      isNull,
    );
    expect(tester.widget<SegmentedButton<ThemeMode>>(modes).selected, {
      ThemeMode.dark,
    });
  });
}
