import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/stash_providers.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/features/pairing/invite_panel.dart';
import 'package:stash/src/rust_api.dart';

const _fallback = 'Show a code for the new device to scan instead';

Future<StashService> _open(WidgetTester tester) async {
  final service = StashService();
  service.sync.lanSyncOn = false;
  await tester.pumpWidget(
    MultiProvider(
      providers: stashProviders(() => service),
      child: MaterialApp(
        home: Scaffold(body: InvitePanel(onJoined: (_) {})),
      ),
    ),
  );
  return service;
}

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  testWidgets('while a code pairing connects, a response code is offered', (
    tester,
  ) async {
    final service = await _open(tester);
    service.nearby
      ..pairing = true
      ..byCode = true
      ..notifyListeners();
    await tester.pump();
    expect(find.text(_fallback), findsOneWidget);
  });

  testWidgets('once both show a code, the fallback goes', (tester) async {
    final service = await _open(tester);
    service.nearby.onCode(123456, 'Phone', byCode: true);
    await tester.pump();
    expect(find.text('123 456'), findsOneWidget);
    expect(find.text(_fallback), findsNothing);
  });

  testWidgets('a failed nearby pairing offers no response code', (
    tester,
  ) async {
    final service = await _open(tester);
    service.nearby.onCode(123456, 'Phone', byCode: false);
    service.nearby.onFailed(NearbyFailure.timedOut, null);
    await tester.pump();
    expect(find.text(_fallback), findsNothing);
  });
}
