import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/tray_service.dart';
import '../../core/services/window_chrome.dart';

/// Desktop-only settings: the window and the tray.
class DesktopBody extends StatelessWidget {
  const DesktopBody({super.key});

  @override
  Widget build(BuildContext context) {
    final label = Theme.of(context).textTheme.labelLarge;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (WindowChrome.platformHasChrome) ...[
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
            child: Text('Window', style: label),
          ),
          const TitleBarSwitch(),
          const _StartMenuSwitch(),
        ],
        if (TrayService.platformHasTray) ...[
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 24, 16, 0),
            child: Text(_trayTitle, style: label),
          ),
          const _TraySettings(),
        ],
        const SizedBox(height: 16),
      ],
    );
  }
}

/// macOS calls it the menu bar.
bool get _menuBar => defaultTargetPlatform == TargetPlatform.macOS;
String get _trayTitle => _menuBar ? 'Menu bar' : 'Tray';
String get _trayName => _menuBar ? 'menu bar' : 'tray';

/// Only for the portable Windows build, which has no installer to add one.
class _StartMenuSwitch extends StatelessWidget {
  const _StartMenuSwitch();

  @override
  Widget build(BuildContext context) {
    final chrome = context.watch<WindowChrome>();
    final on = chrome.startMenuShortcut;
    if (on == null) return const SizedBox.shrink();
    return SwitchListTile(
      title: const Text('Show in Start menu'),
      subtitle: const Text(
        'To remove Stash, turn this off, then delete its folder.',
      ),
      value: on,
      onChanged: chrome.setStartMenuShortcut,
    );
  }
}

class TitleBarSwitch extends StatelessWidget {
  const TitleBarSwitch({super.key});

  @override
  Widget build(BuildContext context) {
    final chrome = context.watch<WindowChrome>();
    return SwitchListTile(
      title: const Text('App title bar'),
      subtitle: Text(
        chrome.supported
            ? 'Off uses the system title bar.'
            : 'Not available on this system.',
      ),
      value: chrome.supported && chrome.enabled,
      onChanged: chrome.supported ? chrome.setEnabled : null,
    );
  }
}

class _TraySettings extends StatefulWidget {
  const _TraySettings();

  @override
  State<_TraySettings> createState() => _TraySettingsState();
}

class _TraySettingsState extends State<_TraySettings> {
  @override
  void initState() {
    super.initState();
    // A tray host may have appeared since start, e.g. the GNOME extension.
    context.read<TrayService>().refreshAvailable();
  }

  @override
  Widget build(BuildContext context) {
    final tray = context.watch<TrayService>();
    final on = tray.available && tray.enabled;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SwitchListTile(
          title: Text('Show in the $_trayName'),
          subtitle: Text(
            tray.available
                ? 'Show, hide or quit Stash, add a note or paste from the '
                      '$_trayName.'
                : "Your desktop doesn't show tray icons. On GNOME, install "
                      'the AppIndicator extension.',
          ),
          value: on,
          onChanged: tray.available ? tray.setEnabled : null,
        ),
        if (on) ...[
          SwitchListTile(
            title: const Text('Keep running when closed'),
            subtitle: Text(
              'Closing the window hides it to the $_trayName, so sync keeps '
              'going.',
            ),
            value: tray.closeToTray,
            onChanged: tray.setCloseToTray,
          ),
          SwitchListTile(
            title: const Text('Copy latest in the menu'),
            subtitle: Text(
              'Shows the start of your newest note or link in the '
              '$_trayName menu, to copy it.',
            ),
            value: tray.showCopyLatest,
            onChanged: tray.setShowCopyLatest,
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 12),
            child: Text(
              '$_trayTitle icon color',
              style: Theme.of(context).textTheme.bodyLarge,
            ),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16),
            child: SegmentedButton<TrayIconColor>(
              showSelectedIcon: false,
              segments: [
                for (final color in TrayIconColor.values)
                  ButtonSegment(
                    value: color,
                    label: Text(color.label),
                    tooltip: color == TrayIconColor.auto ? _autoNote : null,
                  ),
              ],
              selected: {tray.iconColor},
              onSelectionChanged: (selected) =>
                  tray.setIconColor(selected.single),
            ),
          ),
        ],
      ],
    );
  }
}

String get _autoNote => switch (defaultTargetPlatform) {
  TargetPlatform.macOS => 'Follows the menu bar',
  TargetPlatform.windows => 'Follows the taskbar theme',
  _ => 'White, which suits most panels',
};
