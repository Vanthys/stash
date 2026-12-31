import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';
import 'package:video_player_media_kit/video_player_media_kit.dart';

import 'src/core/services/desktop_layout.dart';
import 'src/core/services/app_log.dart';
import 'src/core/services/link_preview.dart';
import 'src/core/services/rust_licenses.dart';
import 'src/core/services/share_intent_service.dart';
import 'src/core/services/stash_providers.dart';
import 'src/core/services/stash_service.dart';
import 'src/core/services/theme_settings.dart';
import 'src/core/services/tray_service.dart';
import 'src/core/services/update_checker.dart';
import 'src/core/services/window_chrome.dart';
import 'src/core/theme.dart';
import 'src/core/ui/fonts.dart';
import 'src/core/ui/platform.dart';
import 'src/core/utils/looks_like_url.dart';
import 'src/core/widgets/title_bar.dart';
import 'src/features/home/home_page.dart';
import 'src/features/onboarding/onboarding_page.dart';
import 'src/rust/frb_generated.dart';
import 'src/rust_api.dart' as rust;

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  AppLog.install();
  registerRustLicenses();
  registerFontLicenses();
  VideoPlayerMediaKit.ensureInitialized(windows: true, linux: true);
  await RustLib.init();
  final windowChrome = WindowChrome();
  await windowChrome.load();
  final themeSettings = ThemeSettings()..load();
  final desktopLayout = DesktopLayout();
  await desktopLayout.load();
  final tray = TrayService(windowChrome, themeSettings);
  unawaited(tray.load());
  if (isDesktop) _confirmStartedAfterUpdate();
  runApp(
    StashApp(
      windowChrome: windowChrome,
      themeSettings: themeSettings,
      desktopLayout: desktopLayout,
      tray: tray,
    ),
  );
}

class StashApp extends StatelessWidget {
  final WindowChrome windowChrome;
  final ThemeSettings themeSettings;
  final DesktopLayout desktopLayout;
  final TrayService tray;

  const StashApp({
    super.key,
    required this.windowChrome,
    required this.themeSettings,
    required this.desktopLayout,
    required this.tray,
  });

  @override
  Widget build(BuildContext context) {
    return MultiProvider(
      providers: [
        ...stashProviders(() => StashService()..bootstrap()),
        ChangeNotifierProvider.value(value: themeSettings),
        ChangeNotifierProvider(create: (_) => LinkPreviewService()..load()),
        ChangeNotifierProvider(create: (_) => UpdateChecker()..load()),
        ChangeNotifierProvider.value(value: windowChrome),
        ChangeNotifierProvider.value(value: desktopLayout),
        ChangeNotifierProvider.value(value: tray),
      ],
      child: Builder(
        builder: (context) {
          final themeSettings = context.watch<ThemeSettings>();
          // Dynamic schemes are null on platforms without a system palette.
          final system = themeSettings.useSystemColors
              ? themeSettings.system
              : null;
          return MaterialApp(
            title: 'Stash',
            debugShowCheckedModeBanner: false,
            theme: stashTheme(
              Brightness.light,
              themeSettings.accent.seed,
              variant: themeSettings.accent.variant,
              systemScheme: system?.light,
            ),
            darkTheme: stashTheme(
              Brightness.dark,
              themeSettings.accent.seed,
              variant: themeSettings.accent.variant,
              amoled: themeSettings.amoled,
              systemScheme: system?.dark,
            ),
            themeMode: themeSettings.effectiveThemeMode,
            builder: (context, child) => WindowFrame(child: child!),
            home: const _Root(),
          );
        },
      ),
    );
  }
}

/// Share intents are peeked before the stash is ready so a share-triggered
/// cold start can preview the content. Saving waits for `lifecycle == ready`.
class _Root extends StatefulWidget {
  const _Root();

  @override
  State<_Root> createState() => _RootState();
}

class _RootState extends State<_Root> {
  ShareIntentService? _shareIntents;
  Future<List<Share>>? _pendingShare;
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
        return FutureBuilder<List<Share>>(
          future: _pendingShare,
          builder: (context, snapshot) {
            final pending = snapshot.data;
            if (pending != null && pending.isNotEmpty) {
              return _PendingShareScreen(share: pending.first);
            }
            return Scaffold(
              appBar: StashAppBar.windowOnly(context),
              body: const Center(child: CircularProgressIndicator()),
            );
          },
        );
      // One page for all of onboarding, so its steps survive the lifecycle
      // changes in between.
      case StashLifecycle.needsOnboarding || StashLifecycle.joining:
        return const OnboardingPage();
      case StashLifecycle.ready:
        return service.addingFirstDevice
            ? const OnboardingPage()
            : const HomePage();
    }
  }
}

/// Previews shared content while the stash is still opening. Nothing is saved yet.
class _PendingShareScreen extends StatelessWidget {
  final Share share;

  const _PendingShareScreen({required this.share});

  @override
  Widget build(BuildContext context) {
    final text = share.text ?? '';
    final parts = share.files.length + (text.isEmpty ? 0 : 1);
    return Scaffold(
      appBar: StashAppBar.windowOnly(context),
      body: Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              share.files.isEmpty
                  ? _labeledIcon(
                      looksLikeUrl(text) ? Icons.link : Icons.notes,
                      text,
                    )
                  : _preview(share.files.first),
              if (parts > 1) ...[
                const SizedBox(height: 8),
                Text(
                  '+ ${parts - 1} more',
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ],
              const SizedBox(height: 28),
              const SizedBox(
                width: 28,
                height: 28,
                child: CircularProgressIndicator(strokeWidth: 2.5),
              ),
              const SizedBox(height: 16),
              const Text('Saving to Stash...'),
            ],
          ),
        ),
      ),
    );
  }

  Widget _preview(SharedFile file) {
    final type = file.mimeType ?? '';
    if (type.startsWith('image/')) {
      return ClipRRect(
        borderRadius: BorderRadius.circular(12),
        child: Image.file(
          File(file.path),
          width: 200,
          height: 200,
          fit: BoxFit.cover,
          errorBuilder: (_, _, _) =>
              _labeledIcon(Icons.image_outlined, file.name),
        ),
      );
    }
    return _labeledIcon(
      type.startsWith('video/')
          ? Icons.videocam_outlined
          : Icons.insert_drive_file_outlined,
      file.name,
    );
  }

  Widget _labeledIcon(IconData icon, String label) {
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(icon, size: 40),
        const SizedBox(height: 12),
        Text(
          label,
          maxLines: 4,
          overflow: TextOverflow.ellipsis,
          textAlign: TextAlign.center,
        ),
      ],
    );
  }
}

/// Tells the updater this version works once it has been up for a while, so
/// it may remove the version it replaced. Before that, the launcher can still
/// go back to the previous version.
void _confirmStartedAfterUpdate() {
  WidgetsBinding.instance.addPostFrameCallback((_) {
    Timer(const Duration(seconds: 10), () => rust.confirmUpdateStarted());
  });
}
