import 'dart:async';
import 'dart:io';

import 'package:dynamic_color/dynamic_color.dart';
import 'package:flutter/material.dart';
import 'package:provider/provider.dart';
import 'package:receive_sharing_intent/receive_sharing_intent.dart';

import 'src/core/services/app_log.dart';
import 'src/core/services/link_preview.dart';
import 'src/core/services/share_intent_service.dart';
import 'src/core/services/stash_service.dart';
import 'src/core/services/theme_settings.dart';
import 'src/core/theme.dart';
import 'src/core/utils/looks_like_url.dart';
import 'src/features/home/home_page.dart';
import 'src/features/onboarding/onboarding_page.dart';
import 'src/features/pairing/pairing_page.dart';
import 'src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  AppLog.install();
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
        ChangeNotifierProvider(create: (_) => LinkPreviewService()..load()),
      ],
      child: Builder(
        builder: (context) {
          final themeSettings = context.watch<ThemeSettings>();
          return DynamicColorBuilder(
            builder: (lightDynamic, darkDynamic) {
              // Null on platforms with no system palette, in which case the
              // chosen accent applies regardless of the preference.
              final system = themeSettings.useSystemColors;
              return MaterialApp(
                title: 'Stash',
                theme: stashTheme(
                  Brightness.light,
                  themeSettings.accent.seed,
                  systemScheme: system ? lightDynamic : null,
                ),
                darkTheme: stashTheme(
                  Brightness.dark,
                  themeSettings.accent.seed,
                  amoled: themeSettings.amoled,
                  systemScheme: system ? darkDynamic : null,
                ),
                themeMode: themeSettings.effectiveThemeMode,
                home: const _Root(),
              );
            },
          );
        },
      ),
    );
  }
}

/// Picks which top-level screen to show based on `StashService.lifecycle`.
/// Also owns `ShareIntentService`: it's constructed immediately (not gated
/// on the stash being ready — `peekInitial()` doesn't need it) so a
/// share-triggered cold start can show what was shared right away, even
/// while `StashService.bootstrap()` is still working through opening the
/// stash underneath. `start()` — which actually adds the shared item and
/// needs `_stash` — still waits for `lifecycle == ready`.
class _Root extends StatefulWidget {
  const _Root();

  @override
  State<_Root> createState() => _RootState();
}

class _RootState extends State<_Root> {
  ShareIntentService? _shareIntents;
  Future<List<SharedMediaFile>>? _pendingShare;
  bool _startedShareIntents = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_shareIntents == null) {
      _shareIntents = ShareIntentService(context.read<StashService>());
      _pendingShare = _shareIntents!.peekInitial();
    }
  }

  @override
  void dispose() {
    _shareIntents?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    if (service.lifecycle == StashLifecycle.ready && !_startedShareIntents) {
      _startedShareIntents = true;
      unawaited(_shareIntents!.start());
    }
    switch (service.lifecycle) {
      case StashLifecycle.loading:
        return FutureBuilder<List<SharedMediaFile>>(
          future: _pendingShare,
          builder: (context, snapshot) {
            final pending = snapshot.data;
            if (pending != null && pending.isNotEmpty) {
              return _PendingShareScreen(files: pending);
            }
            return const Scaffold(body: Center(child: CircularProgressIndicator()));
          },
        );
      case StashLifecycle.needsOnboarding:
        return const OnboardingPage();
      case StashLifecycle.joining:
        return const PairingPage(joiningFresh: true);
      case StashLifecycle.ready:
        return const HomePage();
    }
  }
}

/// Shown instead of a bare spinner while the stash is still opening, when
/// the cold start was triggered by a share — renders the OS-provided
/// content directly (it needs no stash access at all) so the user sees
/// their shared item immediately instead of a blank wait, even though it
/// isn't actually saved yet.
class _PendingShareScreen extends StatelessWidget {
  final List<SharedMediaFile> files;

  const _PendingShareScreen({required this.files});

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      body: Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              _preview(files.first),
              if (files.length > 1) ...[
                const SizedBox(height: 8),
                Text('+ ${files.length - 1} more', style: Theme.of(context).textTheme.bodySmall),
              ],
              const SizedBox(height: 28),
              const SizedBox(width: 28, height: 28, child: CircularProgressIndicator(strokeWidth: 2.5)),
              const SizedBox(height: 16),
              const Text('Saving to Stash...'),
            ],
          ),
        ),
      ),
    );
  }

  Widget _preview(SharedMediaFile file) {
    switch (file.type) {
      case SharedMediaType.image:
        return ClipRRect(
          borderRadius: BorderRadius.circular(12),
          child: Image.file(File(file.path), width: 200, height: 200, fit: BoxFit.cover),
        );
      case SharedMediaType.text:
      case SharedMediaType.url:
        final isLink = file.type == SharedMediaType.url || looksLikeUrl(file.path);
        return _labeledIcon(isLink ? Icons.link : Icons.notes, file.path);
      case SharedMediaType.video:
        return _labeledIcon(Icons.videocam_outlined, _fileName(file.path));
      case SharedMediaType.file:
        return _labeledIcon(Icons.attach_file, _fileName(file.path));
    }
  }

  String _fileName(String path) => path.split(Platform.pathSeparator).last;

  Widget _labeledIcon(IconData icon, String label) {
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(icon, size: 40),
        const SizedBox(height: 12),
        Text(label, maxLines: 4, overflow: TextOverflow.ellipsis, textAlign: TextAlign.center),
      ],
    );
  }
}
