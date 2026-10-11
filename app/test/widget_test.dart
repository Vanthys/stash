// `StashService` is never bootstrapped, so no FFI or platform plugins are touched.
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';

import 'package:stash/src/core/services/stash_providers.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/features/onboarding/onboarding_page.dart';

void main() {
  testWidgets('onboarding page shows both entry actions', (tester) async {
    await tester.pumpWidget(
      MultiProvider(
        providers: stashProviders(StashService.new),
        child: const MaterialApp(home: OnboardingPage()),
      ),
    );

    expect(find.text('Start a new stash'), findsOneWidget);
    expect(find.text('Join an existing stash'), findsOneWidget);
  });
}
