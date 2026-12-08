import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/stash_providers.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/core/services/theme_settings.dart';
import 'package:stash/src/features/onboarding/onboarding_page.dart';

/// Records what onboarding asks for instead of opening a stash.
class _FakeService extends StashService {
  _FakeService() {
    lifecycle = StashLifecycle.needsOnboarding;
  }

  final calls = <String>[];

  @override
  Future<void> createNewStash({
    String? relayUrl,
    String? relayPassphrase,
    bool lanSync = true,
    bool addDevice = false,
  }) async {
    calls.add(
      'create relay=$relayUrl pass=$relayPassphrase lan=$lanSync '
      'add=$addDevice',
    );
  }

  @override
  Future<void> startUnpairedStash({
    String? relayUrl,
    String? relayPassphrase,
  }) async {
    calls.add('join');
  }
}

Future<_FakeService> _open(WidgetTester tester) async {
  final service = _FakeService();
  await tester.pumpWidget(
    MultiProvider(
      providers: [
        ...stashProviders(() => service),
        ChangeNotifierProvider(create: (_) => ThemeSettings()),
      ],
      child: const MaterialApp(home: OnboardingPage()),
    ),
  );
  return service;
}

Future<void> _tap(WidgetTester tester, String text) async {
  await tester.ensureVisible(find.text(text));
  await tester.pumpAndSettle();
  await tester.tap(find.text(text));
  await tester.pumpAndSettle();
}

Future<void> _back(WidgetTester tester) async {
  await tester.tap(find.byTooltip('Back'));
  await tester.pumpAndSettle();
}

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  testWidgets('just this device creates a stash with no relay', (tester) async {
    final service = await _open(tester);
    await _tap(tester, 'Just this device');
    expect(service.calls, ['create relay=null pass=null lan=false add=false']);
  });

  testWidgets('joining starts a join attempt', (tester) async {
    final service = await _open(tester);
    await _tap(tester, 'Sync with my devices');
    await _tap(tester, 'Join an existing stash');
    expect(service.calls, ['join']);
  });

  testWidgets('a new stash on the same network only, then add a device', (
    tester,
  ) async {
    final service = await _open(tester);
    await _tap(tester, 'Sync with my devices');
    await _tap(tester, 'Start a new stash');
    expect(find.text('On the same network'), findsOneWidget);
    await _tap(tester, 'Create stash');
    expect(service.calls, ['create relay=null pass=null lan=true add=true']);
  });

  testWidgets('a new stash with a relay passes it on', (tester) async {
    final service = await _open(tester);
    await _tap(tester, 'Sync with my devices');
    await _tap(tester, 'Start a new stash');
    await _tap(tester, 'Through a relay');
    final create = find.widgetWithText(FilledButton, 'Create stash');
    expect(tester.widget<FilledButton>(create).onPressed, isNull);

    await tester.enterText(
      find.widgetWithText(TextField, 'Relay URL'),
      'https://relay.example.com/',
    );
    await tester.enterText(
      find.widgetWithText(
        TextField,
        'Passphrase (leave blank for a public relay)',
      ),
      'secret',
    );
    await tester.pumpAndSettle();
    await _tap(tester, 'Create stash');
    expect(service.calls, [
      'create relay=https://relay.example.com pass=secret lan=true add=true',
    ]);
  });

  testWidgets('back works from every step', (tester) async {
    await _open(tester);
    await _tap(tester, 'Sync with my devices');
    await _tap(tester, 'Start a new stash');
    await _back(tester);
    expect(find.text('Join an existing stash'), findsOneWidget);
    await _back(tester);
    expect(find.text('Just this device'), findsOneWidget);
  });

  testWidgets('without the network or a relay, it warns and waits', (
    tester,
  ) async {
    await _open(tester);
    await _tap(tester, 'Sync with my devices');
    await _tap(tester, 'Start a new stash');
    await _tap(tester, 'On the same network');
    expect(
      find.text(
        "Pick at least one. With neither, this device can't sync with any "
        'other.',
      ),
      findsOneWidget,
    );
    final create = find.widgetWithText(FilledButton, 'Create stash');
    expect(tester.widget<FilledButton>(create).onPressed, isNull);
  });

  testWidgets('a relay only turns the network off', (tester) async {
    final service = await _open(tester);
    await _tap(tester, 'Sync with my devices');
    await _tap(tester, 'Start a new stash');
    await _tap(tester, 'On the same network');
    await _tap(tester, 'Through a relay');
    await tester.enterText(
      find.widgetWithText(TextField, 'Relay URL'),
      'https://relay.example.com',
    );
    await tester.pumpAndSettle();
    await _tap(tester, 'Create stash');
    expect(service.calls, [
      'create relay=https://relay.example.com pass=null lan=false add=true',
    ]);
  });

  testWidgets('system back leaves the app only from the first step', (
    tester,
  ) async {
    await _open(tester);
    bool canPop() => tester
        .widget<PopScope>(find.byWidgetPredicate((w) => w is PopScope))
        .canPop;
    expect(canPop(), isTrue);
    await _tap(tester, 'Sync with my devices');
    expect(canPop(), isFalse);
  });
}
