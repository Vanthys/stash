import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';
import 'package:stash/src/core/services/update_checker.dart';
import 'package:stash/src/core/utils/format_bytes.dart';
import 'package:stash/src/features/settings/updates_section.dart';

void main() {
  testWidgets('the download progress stays in view under long notes', (
    tester,
  ) async {
    final updates = UpdateChecker(baseUrl: '');
    final update = UpdateInfo(
      version: '0.3.0',
      build: 20,
      protocol: 6,
      notes:
          '### Features\n\n${[for (var i = 0; i < 80; i++) '* change $i'].join('\n')}',
      url: Uri.parse('https://updates.example.com/files/stash.zip'),
      sha256: 'ab',
      size: 30 * 1000 * 1000,
    );
    await tester.pumpWidget(
      ChangeNotifierProvider.value(
        value: updates,
        child: MaterialApp(
          home: Builder(
            builder: (context) => TextButton(
              onPressed: () => showUpdateDialog(context, update),
              child: const Text('open'),
            ),
          ),
        ),
      ),
    );
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    expect(find.text("What's new"), findsOneWidget);
    expect(find.text('80 changes'), findsOneWidget);
    expect(find.text('Change 0'), findsOneWidget);

    updates
      ..installing = true
      ..installProgress = 0.4
      ..notifyListeners();
    await tester.pump();

    final screen =
        Offset.zero & tester.view.physicalSize / tester.view.devicePixelRatio;
    final bar = tester.getRect(find.byType(LinearProgressIndicator));
    expect(
      screen.contains(bar.topLeft) && screen.contains(bar.bottomRight),
      isTrue,
    );
    expect(find.textContaining('Downloading…'), findsOneWidget);
    // The notes close once the install starts.
    await tester.pumpAndSettle();
    expect(find.text('Change 0'), findsNothing);
    expect(
      find.textContaining('of ${formatBytes(update.size)}'),
      findsOneWidget,
    );

    updates
      ..installProgress = null
      ..notifyListeners();
    await tester.pump();
    expect(find.text('Installing…'), findsOneWidget);
  });
}
