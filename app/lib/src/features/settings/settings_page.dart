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
import 'settings_group.dart';
import 'updates_section.dart';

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
  late SettingsGroup _selected = widget.focusRelay
      ? SettingsGroup.sync
      : SettingsGroup.appearance;
  bool _openedFocus = false;

  void _push(SettingsGroup group) =>
      Navigator.of(context).push(MaterialPageRoute(builder: (_) => group.page));

  String _summary(
    SettingsGroup group,
    StashService service,
    ThemeSettings theme,
    LinkPreviewService links,
  ) {
    switch (group) {
      case SettingsGroup.appearance:
        final mode = theme.amoled
            ? 'Pure black'
            : switch (theme.themeMode) {
                ThemeMode.system => 'System',
                ThemeMode.light => 'Light',
                ThemeMode.dark => 'Dark',
              };
        return '$mode · ${theme.useSystemColors ? 'system colors' : '${theme.accent.label} accent'}';
      case SettingsGroup.sync:
        if (!service.hasRelay) {
          return service.sync.lanSyncOn
              ? 'No relay · syncs on this network'
              : 'No relay · items stay on this device';
        }
        if (service.sync.syncError != null) {
          return 'Relay problem · tap for details';
        }
        return 'Relay configured · background sync ${service.sync.backgroundSyncOn ? 'on' : 'off'}';
      case SettingsGroup.devices:
        final count = service.devices.members.length;
        final pending = service.devices.members
            .where(
              (m) => !m.isSelf && service.devices.isPendingMember(m.deviceId),
            )
            .length;
        return '$count device${count == 1 ? '' : 's'}${pending > 0 ? ' · $pending waiting to connect' : ''}';
      case SettingsGroup.links:
        return links.enabled ? 'On' : 'Off';
      case SettingsGroup.desktop:
        final tray = context.read<TrayService>();
        final name = defaultTargetPlatform == TargetPlatform.macOS
            ? 'Menu bar'
            : 'Tray';
        if (!tray.available || !tray.enabled) return 'Window and $name';
        return tray.closeToTray ? '$name on · keeps running' : '$name on';
      case SettingsGroup.logs:
        final n = AppLog.instance.entries.length;
        return n == 0 ? 'Nothing logged yet' : '$n entries';
      case SettingsGroup.debug:
        return 'Diagnostics and maintenance';
      case SettingsGroup.updates:
        return updatesSummary(context.read<UpdateChecker>());
      case SettingsGroup.about:
        return 'Version, source and licenses';
      case SettingsGroup.leave:
        return 'Remove this device from its stash and start over';
    }
  }

  Widget _tile(
    SettingsGroup group,
    StashService service,
    ThemeSettings theme,
    LinkPreviewService links, {
    required bool selected,
    required VoidCallback onTap,
  }) {
    final scheme = Theme.of(context).colorScheme;
    final danger = group == SettingsGroup.leave;
    final warn =
        group == SettingsGroup.sync &&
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

  Widget _widePane(SettingsGroup group) {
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
    final body = group.body;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        header,
        Expanded(
          child: group == SettingsGroup.devices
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
            if (mounted) _push(SettingsGroup.sync);
          });
        }
        final list = <Widget>[
          for (final group in SettingsGroup.shown) ...[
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
