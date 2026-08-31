import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import 'src/core/services/share_intent_service.dart';
import 'src/core/services/stash_service.dart';
import 'src/core/services/theme_settings.dart';
import 'src/core/theme.dart';
import 'src/features/home/home_page.dart';
import 'src/features/onboarding/onboarding_page.dart';
import 'src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  runApp(const StashApp());
}

class StashApp extends StatelessWidget {
  const StashApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MultiProvider(
      providers: [
        ChangeNotifierProvider(create: (_) => StashService()..bootstrap()),
        ChangeNotifierProvider(create: (_) => ThemeSettings()..load()),
      ],
      child: Builder(
        builder: (context) {
          final themeSettings = context.watch<ThemeSettings>();
          return MaterialApp(
            title: 'Stash',
            theme: stashTheme(Brightness.light, themeSettings.accent.seed),
            darkTheme: stashTheme(Brightness.dark, themeSettings.accent.seed),
            themeMode: themeSettings.themeMode,
            home: const _Root(),
          );
        },
      ),
    );
  }
}

/// Picks which top-level screen to show based on `StashService.lifecycle`.
/// Also starts `ShareIntentService` the moment the stash first becomes
/// ready — there's nowhere to put a shared item before then.
class _Root extends StatefulWidget {
  const _Root();

  @override
  State<_Root> createState() => _RootState();
}

class _RootState extends State<_Root> {
  ShareIntentService? _shareIntents;

  @override
  void dispose() {
    _shareIntents?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    if (service.lifecycle == StashLifecycle.ready && _shareIntents == null) {
      _shareIntents = ShareIntentService(service)..start();
    }
    switch (service.lifecycle) {
      case StashLifecycle.loading:
        return const Scaffold(body: Center(child: CircularProgressIndicator()));
      case StashLifecycle.needsOnboarding:
        return const OnboardingPage();
      case StashLifecycle.ready:
        return const HomePage();
    }
  }
}
