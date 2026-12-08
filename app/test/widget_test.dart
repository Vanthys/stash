// `StashService` is never bootstrapped, so no FFI or platform plugins are touched.
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';

import 'package:stash/src/core/services/stash_providers.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/core/services/theme_settings.dart';
import 'package:stash/src/features/onboarding/onboarding_page.dart';

void main() {
  testWidgets('onboarding starts with how the stash will be used', (
    tester,
  ) async {
    await tester.pumpWidget(
      MultiProvider(
        providers: [
          ...stashProviders(StashService.new),
          ChangeNotifierProvider(create: (_) => ThemeSettings()),
        ],
        child: const MaterialApp(home: OnboardingPage()),
      ),
    );

    expect(find.text('Just this device'), findsOneWidget);
    expect(find.text('Sync with my devices'), findsOneWidget);
  });
}
