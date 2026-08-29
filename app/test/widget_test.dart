// A widget test that doesn't touch the Rust bridge — `StashService` here is
// never `bootstrap()`-ed, so nothing calls into `RustLib`/native FFI or a
// platform-channel-backed plugin (secure storage, path_provider), none of
// which are available under `flutter test`. This just renders the real
// onboarding page and checks its two real entry points are there.
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';

import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/features/onboarding/onboarding_page.dart';

void main() {
  testWidgets('onboarding page shows both entry actions', (tester) async {
    await tester.pumpWidget(
      ChangeNotifierProvider(
        create: (_) => StashService(),
        child: const MaterialApp(home: OnboardingPage()),
      ),
    );

    expect(find.text('Start a new stash'), findsOneWidget);
    expect(find.text('Join an existing stash'), findsOneWidget);
  });
}
