import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/widgets/title_bar.dart';
import '../../core/services/app_log.dart';
import '../../core/services/link_preview.dart';
import '../../core/services/relay_health.dart';
import '../../core/services/stash_service.dart';
import '../../core/services/theme_settings.dart';
import '../../core/services/tray_service.dart';
import '../../core/utils/describe_error.dart';
import '../../core/utils/format_bytes.dart';
import '../../core/utils/relative_time.dart';
import '../devices/nodes.dart';
import 'about_section.dart';
import 'appearance_section.dart';
import 'debug_section.dart';
import 'logs_section.dart';
import 'desktop_section.dart';
import 'relay_page.dart';

enum _Group {
  appearance('Appearance', Icons.palette_outlined),
  sync('Sync & relay', Icons.sync),
  devices('Devices', Icons.devices_other),
  links('Link previews', Icons.link),
  desktop('Desktop', Icons.desktop_windows_outlined),
  logs('Logs', Icons.receipt_long_outlined),
  debug('Debug', Icons.bug_report_outlined),
  about('About', Icons.info_outline),
  leave('Leave stash', Icons.logout);

  final String title;
  final IconData icon;
  const _Group(this.title, this.icon);

  bool get startsSection => this == logs || this == about || this == leave;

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
    _Group.sync => const _SyncRelayBody(),
    _Group.devices => DevicesPage(embedded: embedded),
    _Group.links => const _LinkPreviewsSection(),
    _Group.desktop => const DesktopBody(),
    _Group.logs => const LogsBody(),
    _Group.debug => const DebugBody(),
    _Group.about => const AboutBody(),
    _Group.leave => const _LeaveSection(),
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
      shape: const StadiumBorder(),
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
                    borderRadius: BorderRadius.circular(28),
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

class _SyncRelayBody extends StatelessWidget {
  const _SyncRelayBody();

  @override
  Widget build(BuildContext context) {
    return const Column(children: [_RelayStatus(), _SyncSection()]);
  }
}

class _RelayStatus extends StatelessWidget {
  const _RelayStatus();

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    context.watch<SyncModel>();
    final url = service.relayUrl;
    final scheme = Theme.of(context).colorScheme;
    final lastSync = service.sync.lastSyncAt;

    final IconData icon;
    final String title;
    String? detail;
    final Color background;
    final Color foreground;
    if (!service.hasRelay) {
      icon = Icons.cloud_off_outlined;
      title = 'No relay configured';
      detail = service.sync.lanSyncOn
          ? 'Devices sync when they share a network. Tap to add a relay for '
                'syncing from anywhere.'
          : 'Items stay on this device and nothing syncs. Tap to add a relay.';
      background = scheme.surfaceContainerHighest;
      foreground = scheme.onSurface;
    } else if (service.sync.syncError != null) {
      icon = Icons.sync_problem_outlined;
      title = "Can't reach the relay";
      detail = service.sync.syncError;
      background = scheme.errorContainer;
      foreground = scheme.onErrorContainer;
    } else {
      icon = Icons.cloud_done_outlined;
      title = url == null
          ? 'Relay configured'
          : 'Relay: ${relayDisplayName(url)}';
      detail = lastSync == null
          ? 'Not synced yet'
          : 'Last synced ${formatRelative(lastSync)}';
      background = scheme.secondaryContainer;
      foreground = scheme.onSecondaryContainer;
    }
    return Padding(
      padding: const EdgeInsets.all(16),
      child: Material(
        color: background,
        borderRadius: BorderRadius.circular(16),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: () => Navigator.of(context)
              .push(MaterialPageRoute<void>(builder: (_) => const RelayPage())),
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Row(
              children: [
                Icon(icon, color: foreground),
                const SizedBox(width: 16),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        title,
                        style: TextStyle(
                          color: foreground,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      if (detail != null)
                        Text(detail, style: TextStyle(color: foreground)),
                    ],
                  ),
                ),
                Icon(Icons.chevron_right, color: foreground),
              ],
            ),
          ),
        ),
      ),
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

class _SyncSection extends StatelessWidget {
  const _SyncSection();

  @override
  Widget build(BuildContext context) {
    final service = context.watch<SyncModel>();
    final lastSync = service.lastSyncAt;
    final summary = service.lastSyncSummary;
    final path = service.lastSyncPath;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SwitchListTile(
          title: const Text('Sync on this network'),
          subtitle: const Text(
            'Find your devices on the same Wi-Fi and sync with them directly, '
            'without the relay',
          ),
          value: service.lanSyncOn,
          onChanged: (on) async {
            try {
              await service.setLanSync(on);
            } catch (e) {
              if (context.mounted) {
                ScaffoldMessenger.of(context)
                    .showSnackBar(SnackBar(content: Text('$e')));
              }
            }
          },
        ),
        ListTile(
          leading: const Icon(Icons.sync),
          title: const Text('Sync now'),
          subtitle: lastSync == null
              ? const Text('Never synced yet')
              : Text(
                  'Last: ${path == SyncPathView.direct ? 'direct' : 'relay'} · '
                  '${summary?.applied ?? 0} applied, ${summary?.rejected ?? 0} rejected · '
                  '${formatRelative(lastSync)}'
                  '${(summary?.incompatible ?? 0) > 0 ? '\n${summary!.incompatible} from a device on another version, update the apps to match' : ''}',
                ),
          trailing: service.syncing
              ? const CircularProgressIndicator()
              : const Icon(Icons.chevron_right),
          onTap: service.syncing
              ? null
              : () async {
                  try {
                    await service.syncNow();
                  } on ApiError catch (e) {
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(content: Text('Sync failed: ${e.message}')),
                      );
                    }
                  }
                },
        ),
        if (context.watch<StashService>().hasRelay)
          ExpansionTile(
            title: const Text('Advanced'),
            initiallyExpanded: !service.backgroundSyncOn,
            children: [
              SwitchListTile(
                title: const Text('Background sync'),
                subtitle: const Text(
                  'Check the relay for changes automatically while the app is open',
                ),
                value: service.backgroundSyncOn,
                onChanged: (on) => _setBackgroundSync(context, service, on),
              ),
              ListTile(
                title: const Text('Upload attachments right away'),
                subtitle: const Text(
                  'Larger ones go to the relay only when another device '
                  'opens them, or directly on the same network',
                ),
                trailing: DropdownButton<int>(
                  value: service.uploadLimit ?? 0,
                  onChanged: (bytes) =>
                      service.setUploadLimit(bytes == 0 ? null : bytes),
                  items: [
                    for (final bytes in _uploadLimits(service.uploadLimit))
                      DropdownMenuItem(
                        value: bytes,
                        child: Text('Up to ${formatBytes(bytes)}'),
                      ),
                    const DropdownMenuItem(value: 0, child: Text('All')),
                  ],
                ),
              ),
            ],
          ),
      ],
    );
  }

  /// The choices, with the current one if it isn't among them.
  static List<int> _uploadLimits(int? current) => {
    5 * 1024 * 1024,
    SyncModel.defaultUploadLimit,
    100 * 1024 * 1024,
    ?current,
  }.toList()..sort();

  Future<void> _setBackgroundSync(
    BuildContext context,
    SyncModel service,
    bool on,
  ) async {
    if (!on) {
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: const Text('Turn off background sync?'),
          content: const Text(
            "Your other devices won't count on this one reading the relay. "
            'It gets their changes when you tap Sync now or when both are on '
            'the same network, so it can fall behind.',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context, false),
              child: const Text('Cancel'),
            ),
            TextButton(
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Turn off'),
            ),
          ],
        ),
      );
      if (confirmed != true) return;
    }
    try {
      await service.setBackgroundSync(on);
    } catch (e) {
      if (context.mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text('$e')));
      }
    }
  }
}

class _LeaveSection extends StatefulWidget {
  const _LeaveSection();

  @override
  State<_LeaveSection> createState() => _LeaveSectionState();
}

class _LeaveSectionState extends State<_LeaveSection> {
  bool _busy = false;

  Future<void> _confirmAndLeave() async {
    final service = context.read<StashService>();
    final navigator = Navigator.of(context);
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) {
        final scheme = Theme.of(context).colorScheme;
        return AlertDialog(
          icon: const Icon(Icons.logout),
          title: const Text('Leave this stash?'),
          content: const Text(
            'Your other devices are told that this device left, and its identity, keys, relay settings and '
            'local items are deleted. Items that exist only on this device are lost; your other devices keep theirs.',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context, false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: scheme.error,
                foregroundColor: scheme.onError,
              ),
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Leave stash'),
            ),
          ],
        );
      },
    );
    if (confirmed != true || !mounted) return;
    setState(() => _busy = true);
    try {
      await service.announceLeave();
    } catch (e) {
      AppLog.instance.warning('leave not announced: $e');
      if (!mounted) return;
      if (await _confirmLeaveUnannounced(e) != true) {
        if (mounted) setState(() => _busy = false);
        return;
      }
    }
    await service.resetLocalData();
    navigator.popUntil((route) => route.isFirst);
  }

  Future<bool?> _confirmLeaveUnannounced(Object error) {
    return showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        icon: const Icon(Icons.cloud_off_outlined),
        title: const Text("Couldn't tell your other devices"),
        content: Text(
          '${describeError(error)}\n\n'
          'If you leave anyway, they keep listing this device until you remove it from one of them.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          TextButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Leave anyway'),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text(
            'Removes this device from its stash and deletes its identity, keys, relay settings and local items. '
            'Afterwards you can create a new stash or join a different one.',
          ),
          const SizedBox(height: 16),
          FilledButton.tonalIcon(
            style: FilledButton.styleFrom(foregroundColor: scheme.error),
            onPressed: _busy ? null : _confirmAndLeave,
            icon: const Icon(Icons.logout),
            label: const Text('Leave stash and start over'),
          ),
        ],
      ),
    );
  }
}
