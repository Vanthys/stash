import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/ui/corners.dart';
import '../../core/widgets/title_bar.dart';
import '../../core/services/app_log.dart';
import '../../core/services/link_preview.dart';
import '../../core/services/stash_service.dart';
import '../../core/services/theme_settings.dart';
import '../../core/services/tray_service.dart';
import '../../core/services/update_checker.dart';
import '../devices/nodes.dart';
import 'about_section.dart';
import 'appearance_section.dart';
import 'debug_section.dart';
import 'logs_section.dart';
import 'desktop_section.dart';
import 'leave_section.dart';
import 'sync_section.dart';
import 'updates_section.dart';

enum _Group {
  appearance('Appearance', Icons.palette_outlined),
  sync('Sync & relay', Icons.sync),
  devices('Devices', Icons.devices_other),
  links('Link previews', Icons.link),
  desktop('Desktop', Icons.desktop_windows_outlined),
  logs('Logs', Icons.receipt_long_outlined),
  debug('Debug', Icons.bug_report_outlined),
  updates('Updates', Icons.system_update_outlined),
  about('About', Icons.info_outline),
  leave('Leave stash', Icons.logout);

  final String title;
  final IconData icon;
  const _Group(this.title, this.icon);

  bool get startsSection => this == logs || this == updates || this == leave;

  /// Groups this platform has.
  static List<_Group> get shown => [
    for (final group in values)
      if (group != desktop || TrayService.platformHasTray) group,
  ];
}

/// Material 3's "expanded" window class.
const _twoPaneBreakpoint = 840.0;
const _paneContentMaxWidth = 640.0;

class SettingsPage extends StatefulWidget {
  final bool focusRelay;

  const SettingsPage({super.key, this.focusRelay = false});

  @override
  State<SettingsPage> createState() => _SettingsPageState();
}

class _SettingsPageState extends State<SettingsPage> {
  late _Group _selected = widget.focusRelay ? _Group.sync : _Group.appearance;
  bool _openedFocus = false;

  Widget _body(_Group group, {required bool embedded}) => switch (group) {
    _Group.appearance => const AppearanceBody(),
    _Group.sync => const SyncRelayBody(),
    _Group.devices => DevicesPage(embedded: embedded),
    _Group.links => const _LinkPreviewsSection(),
    _Group.desktop => const DesktopBody(),
    _Group.logs => const LogsBody(),
    _Group.debug => const DebugBody(),
    _Group.updates => const UpdatesBody(),
    _Group.about => const AboutBody(),
    _Group.leave => const LeaveSection(),
  };

  void _push(_Group group) {
    final page = group == _Group.devices
        ? const DevicesPage()
        : _SubPage(title: group.title, child: _body(group, embedded: false));
    Navigator.of(context).push(MaterialPageRoute(builder: (_) => page));
  }

  String _summary(
    _Group group,
    StashService service,
    ThemeSettings theme,
    LinkPreviewService links,
  ) {
    switch (group) {
      case _Group.appearance:
        final mode = theme.amoled
            ? 'Pure black'
            : switch (theme.themeMode) {
                ThemeMode.system => 'System',
                ThemeMode.light => 'Light',
                ThemeMode.dark => 'Dark',
              };
        return '$mode · ${theme.useSystemColors ? 'system colors' : '${theme.accent.label} accent'}';
      case _Group.sync:
        if (!service.hasRelay) {
          return service.sync.lanSyncOn
              ? 'No relay · syncs on this network'
              : 'No relay · items stay on this device';
        }
        if (service.sync.syncError != null) {
          return 'Relay problem · tap for details';
        }
        return 'Relay configured · background sync ${service.sync.backgroundSyncOn ? 'on' : 'off'}';
      case _Group.devices:
        final count = service.devices.members.length;
        final pending = service.devices.members
            .where(
              (m) => !m.isSelf && service.devices.isPendingMember(m.deviceId),
            )
            .length;
        return '$count device${count == 1 ? '' : 's'}${pending > 0 ? ' · $pending waiting to connect' : ''}';
      case _Group.links:
        return links.enabled ? 'On' : 'Off';
      case _Group.desktop:
        final tray = context.read<TrayService>();
        final name = defaultTargetPlatform == TargetPlatform.macOS
            ? 'Menu bar'
            : 'Tray';
        if (!tray.available || !tray.enabled) return 'Window and $name';
        return tray.closeToTray ? '$name on · keeps running' : '$name on';
      case _Group.logs:
        final n = AppLog.instance.entries.length;
        return n == 0 ? 'Nothing logged yet' : '$n entries';
      case _Group.debug:
        return 'Diagnostics and maintenance';
      case _Group.updates:
        return updatesSummary(context.read<UpdateChecker>());
      case _Group.about:
        return 'Version, source and licenses';
      case _Group.leave:
        return 'Remove this device from its stash and start over';
    }
  }

  Widget _tile(
    _Group group,
    StashService service,
    ThemeSettings theme,
    LinkPreviewService links, {
    required bool selected,
    required VoidCallback onTap,
  }) {
    final scheme = Theme.of(context).colorScheme;
    final danger = group == _Group.leave;
    final warn =
        group == _Group.sync &&
        service.hasRelay &&
        service.sync.syncError != null;
    final color = danger || warn ? scheme.error : null;
    return ListTile(
      leading: Icon(group.icon, color: color),
      title: Text(
        group.title,
        style: color == null ? null : TextStyle(color: color),
      ),
      subtitle: Text(_summary(group, service, theme, links)),
      selected: selected,
      selectedTileColor: scheme.secondaryContainer,
      selectedColor: scheme.onSecondaryContainer,
      shape: const RoundedRectangleBorder(borderRadius: Corners.control),
      contentPadding: const EdgeInsets.symmetric(horizontal: 16),
      onTap: onTap,
    );
  }

  Widget _widePane(_Group group) {
    final header = Padding(
      padding: const EdgeInsets.fromLTRB(32, 28, 32, 8),
      child: Align(
        alignment: Alignment.centerLeft,
        child: Text(
          group.title,
          style: Theme.of(context).textTheme.headlineSmall,
        ),
      ),
    );
    final body = _body(group, embedded: true);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        header,
        Expanded(
          child: group == _Group.devices
              ? body
              : SingleChildScrollView(
                  padding: const EdgeInsets.fromLTRB(16, 0, 16, 24),
                  child: Align(
                    alignment: Alignment.topCenter,
                    child: ConstrainedBox(
                      constraints: const BoxConstraints(
                        maxWidth: _paneContentMaxWidth,
                      ),
                      child: body,
                    ),
                  ),
                ),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    context.watch<SyncModel>();
    context.watch<DevicesModel>();
    final theme = context.watch<ThemeSettings>();
    final links = context.watch<LinkPreviewService>();
    // For the updates summary.
    context.watch<UpdateChecker>();
    // For the tray summary.
    if (TrayService.platformHasTray) context.watch<TrayService>();
    return LayoutBuilder(
      builder: (context, constraints) {
        final wide = constraints.maxWidth >= _twoPaneBreakpoint;
        if (!wide && widget.focusRelay && !_openedFocus) {
          _openedFocus = true;
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (mounted) _push(_Group.sync);
          });
        }
        final list = <Widget>[
          for (final group in _Group.shown) ...[
            if (group.startsSection) const Divider(indent: 16, endIndent: 16),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 2),
              child: _tile(
                group,
                service,
                theme,
                links,
                selected: wide && group == _selected,
                onTap: wide
                    ? () => setState(() => _selected = group)
                    : () => _push(group),
              ),
            ),
          ],
        ];
        if (!wide) {
          return Scaffold(
            appBar: StashAppBar(title: const Text('Settings')),
            body: ListView(
              padding: const EdgeInsets.symmetric(vertical: 8),
              children: list,
            ),
          );
        }
        return Scaffold(
          appBar: StashAppBar(title: const Text('Settings')),
          body: Row(
            children: [
              SizedBox(
                width: 340,
                child: ListView(
                  padding: const EdgeInsets.symmetric(vertical: 8),
                  children: list,
                ),
              ),
              Expanded(
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(0, 8, 16, 16),
                  child: Material(
                    color: Theme.of(context).colorScheme.surfaceContainerLow,
                    borderRadius: Corners.window,
                    clipBehavior: Clip.antiAlias,
                    child: KeyedSubtree(
                      key: ValueKey(_selected),
                      child: _widePane(_selected),
                    ),
                  ),
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

class _SubPage extends StatelessWidget {
  final String title;
  final Widget child;

  const _SubPage({required this.title, required this.child});

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: StashAppBar(title: Text(title)),
      body: SingleChildScrollView(child: child),
    );
  }
}

class _LinkPreviewsSection extends StatelessWidget {
  const _LinkPreviewsSection();

  @override
  Widget build(BuildContext context) {
    final settings = context.watch<LinkPreviewService>();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SwitchListTile(
          title: const Text('Show link previews'),
          subtitle: const Text(
            'Fetches a title/image for link items directly from this device — '
            'the linked site sees a request from you as soon as the item is '
            'shown, whether or not you open it.',
          ),
          value: settings.enabled,
          onChanged: (on) => settings.setEnabled(on),
        ),
      ],
    );
  }
}
