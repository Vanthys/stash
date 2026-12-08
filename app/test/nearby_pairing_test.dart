import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/stash_providers.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/features/pairing/nearby_pairing.dart';
import 'package:stash/src/rust_api.dart';

Future<StashService> _open(
  WidgetTester tester, {
  required bool lanSyncOn,
}) async {
  final service = StashService();
  service.sync.lanSyncOn = lanSyncOn;
  await tester.pumpWidget(
    MultiProvider(
      providers: stashProviders(() => service),
      child: MaterialApp(
        home: Scaffold(body: NearbyInviteSection(onAdmitted: (_) {})),
      ),
    ),
  );
  return service;
}

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  testWidgets('with LAN sync off, searching waits to be asked', (tester) async {
    await _open(tester, lanSyncOn: false);
    expect(find.text('Find nearby devices'), findsOneWidget);
    expect(find.byType(CircularProgressIndicator), findsNothing);
  });

  testWidgets('with LAN sync on, it searches right away', (tester) async {
    await _open(tester, lanSyncOn: true);
    expect(find.text('Find nearby devices'), findsNothing);
    expect(find.byType(CircularProgressIndicator), findsOneWidget);
  });

  testWidgets('a pairing by code shows its code elsewhere, not here', (
    tester,
  ) async {
    final service = await _open(tester, lanSyncOn: false);
    service.nearby.onCode(123456, 'Phone', byCode: true);
    await tester.pump();
    expect(find.text('123 456'), findsNothing);

    service.nearby.onFailed(NearbyFailure.cancelled, null);
    await tester.pump();
    expect(service.nearby.failedByCode, isTrue);
    expect(find.text('The other device cancelled.'), findsNothing);
  });

  testWidgets('a nearby pairing shows its code here', (tester) async {
    final service = await _open(tester, lanSyncOn: true);
    service.nearby.onCode(123456, 'Phone', byCode: false);
    await tester.pump();
    expect(find.text('123 456'), findsOneWidget);

    service.nearby.onFailed(NearbyFailure.cancelled, null);
    await tester.pump();
    expect(find.text('The other device cancelled.'), findsOneWidget);
  });
}
