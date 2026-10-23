import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/app_log.dart';
import '../../core/services/link_preview.dart';
import '../../core/services/stash_service.dart';
import '../../core/services/theme_settings.dart';
import '../../core/utils/describe_error.dart';
import '../../core/utils/looks_like_url.dart';
import '../../core/utils/relative_time.dart';
import '../../rust_api.dart';
import '../devices/nodes.dart';
import 'about_section.dart';
import 'appearance_section.dart';
import 'debug_section.dart';
import 'logs_section.dart';

enum _Group {
  appearance('Appearance', Icons.palette_outlined),
  sync('Sync & relay', Icons.sync),
  devices('Devices', Icons.devices_other),
  links('Link previews', Icons.link),
  logs('Logs', Icons.receipt_long_outlined),
  debug('Debug', Icons.bug_report_outlined),
  about('About', Icons.info_outline),
  leave('Leave stash', Icons.logout);

  final String title;
  final IconData icon;
  const _Group(this.title, this.icon);

  bool get startsSection => this == logs || this == about || this == leave;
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

  String _summary(_Group group, StashService service, ThemeSettings theme, LinkPreviewService links) {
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
        if (!service.hasRelay) return 'No relay · items stay on this device';
        if (service.sync.syncError != null) return 'Relay problem · tap for details';
        return 'Relay configured · background sync ${service.sync.backgroundSyncOn ? 'on' : 'off'}';
      case _Group.devices:
        final count = service.devices.members.length;
        final pending = service.devices.members.where((m) => !m.isSelf && service.devices.isPendingMember(m.deviceId)).length;
        return '$count device${count == 1 ? '' : 's'}${pending > 0 ? ' · $pending waiting to connect' : ''}';
      case _Group.links:
        return links.enabled ? 'On' : 'Off';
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
    final warn = group == _Group.sync && service.hasRelay && service.sync.syncError != null;
    final color = danger || warn ? scheme.error : null;
    return ListTile(
      leading: Icon(group.icon, color: color),
      title: Text(group.title, style: color == null ? null : TextStyle(color: color)),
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
        child: Text(group.title, style: Theme.of(context).textTheme.headlineSmall),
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
                      constraints: const BoxConstraints(maxWidth: _paneContentMaxWidth),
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
          for (final group in _Group.values) ...[
            if (group.startsSection) const Divider(indent: 16, endIndent: 16),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 2),
              child: _tile(
                group,
                service,
                theme,
                links,
                selected: wide && group == _selected,
                onTap: wide ? () => setState(() => _selected = group) : () => _push(group),
              ),
            ),
          ],
        ];
        if (!wide) {
          return Scaffold(
            appBar: AppBar(title: const Text('Settings')),
            body: ListView(padding: const EdgeInsets.symmetric(vertical: 8), children: list),
          );
        }
        return Scaffold(
          appBar: AppBar(title: const Text('Settings')),
          body: Row(
            children: [
              SizedBox(
                width: 340,
                child: ListView(padding: const EdgeInsets.symmetric(vertical: 8), children: list),
              ),
              Expanded(
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(0, 8, 16, 16),
                  child: Material(
                    color: Theme.of(context).colorScheme.surfaceContainerLow,
                    borderRadius: BorderRadius.circular(28),
                    clipBehavior: Clip.antiAlias,
                    child: KeyedSubtree(key: ValueKey(_selected), child: _widePane(_selected)),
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
      appBar: AppBar(title: Text(title)),
      body: SingleChildScrollView(child: child),
    );
  }
}

class _SyncRelayBody extends StatelessWidget {
  const _SyncRelayBody();

  @override
  Widget build(BuildContext context) {
    return const Column(children: [_RelayStatus(), _SyncSection(), Divider(), _RelaySection()]);
  }
}

class _RelayStatus extends StatefulWidget {
  const _RelayStatus();

  @override
  State<_RelayStatus> createState() => _RelayStatusState();
}

class _RelayStatusState extends State<_RelayStatus> {
  String? _url;
  bool? _loadedFor; // the `hasRelay` value `_url` was read for

  void _load(StashService service) {
    _loadedFor = service.hasRelay;
    service.relayUrl().then((url) {
      if (mounted) setState(() => _url = url);
    });
  }

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    context.watch<SyncModel>();
    if (_loadedFor != service.hasRelay) _load(service);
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
      detail = 'Items stay on this device and nothing syncs. Add a relay below.';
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
      final host = _url == null ? null : Uri.tryParse(_url!)?.host;
      title = host == null || host.isEmpty ? 'Relay configured' : 'Relay: $host';
      detail = lastSync == null ? 'Not synced yet' : 'Last synced ${formatRelative(lastSync)}';
      background = scheme.secondaryContainer;
      foreground = scheme.onSecondaryContainer;
    }
    return Padding(
      padding: const EdgeInsets.all(16),
      child: Container(
        padding: const EdgeInsets.all(16),
        decoration: BoxDecoration(color: background, borderRadius: BorderRadius.circular(16)),
        child: Row(
          children: [
            Icon(icon, color: foreground),
            const SizedBox(width: 16),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(title, style: TextStyle(color: foreground, fontWeight: FontWeight.w600)),
                  if (detail != null) Text(detail, style: TextStyle(color: foreground)),
                ],
              ),
            ),
          ],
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
          title: const Text('Background sync'),
          subtitle: const Text('Poll the relay + control channel automatically while the app is open'),
          value: service.backgroundSyncOn,
          onChanged: (on) async {
            try {
              await service.setBackgroundSync(on);
            } catch (e) {
              if (context.mounted) {
                ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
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
                  '${(summary?.incompatible.toInt() ?? 0) > 0 ? '\n${summary!.incompatible} from a device on another version, update the apps to match' : ''}',
                ),
          trailing: service.syncing ? const CircularProgressIndicator() : const Icon(Icons.chevron_right),
          onTap: service.syncing
              ? null
              : () async {
                  try {
                    await service.syncNow();
                  } on ApiError catch (e) {
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Sync failed: ${e.message}')));
                    }
                  }
                },
        ),
      ],
    );
  }
}

class _RelaySection extends StatefulWidget {
  const _RelaySection();

  @override
  State<_RelaySection> createState() => _RelaySectionState();
}

class _RelaySectionState extends State<_RelaySection> {
  final _urlController = TextEditingController();
  final _passphraseController = TextEditingController();
  bool _obscurePassphrase = true;
  bool _loaded = false;
  bool _saving = false;

  @override
  void initState() {
    super.initState();
    final service = context.read<StashService>();
    Future.wait([service.relayUrl(), service.relayPassphrase()]).then((results) {
      if (mounted) {
        setState(() {
          _urlController.text = results[0] ?? '';
          _passphraseController.text = results[1] ?? '';
          _loaded = true;
        });
      }
    });
  }

  @override
  void dispose() {
    _urlController.dispose();
    _passphraseController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Padding(
          padding: EdgeInsets.fromLTRB(16, 0, 16, 8),
          child: Text(
            'All devices in a stash must use the same relay and passphrase. '
            'Devices joining later get these settings from the pairing code.',
            style: TextStyle(fontSize: 12),
          ),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: TextField(
            controller: _urlController,
            enabled: _loaded,
            decoration: const InputDecoration(
              labelText: 'Relay URL (leave blank for purely local use)',
              border: OutlineInputBorder(),
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
          child: TextField(
            controller: _passphraseController,
            enabled: _loaded,
            obscureText: _obscurePassphrase,
            decoration: InputDecoration(
              labelText: 'Passphrase (leave blank for a public relay)',
              border: const OutlineInputBorder(),
              suffixIcon: IconButton(
                icon: Icon(_obscurePassphrase ? Icons.visibility_off : Icons.visibility),
                onPressed: () => setState(() => _obscurePassphrase = !_obscurePassphrase),
              ),
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 16),
          child: Align(
            alignment: Alignment.centerRight,
            child: TextButton(
              onPressed: !_loaded || _saving
                  ? null
                  : () async {
                      final url = normalizeRelayUrl(_urlController.text);
                      if (url != null && !looksLikeUrl(url)) {
                        ScaffoldMessenger.of(context).showSnackBar(
                          const SnackBar(content: Text('Enter a full http(s):// relay URL, or leave it blank')),
                        );
                        return;
                      }
                      setState(() => _saving = true);
                      final messenger = ScaffoldMessenger.of(context);
                      try {
                        await service.setRelay(
                          url: url,
                          passphrase: normalizeRelayPassphrase(_passphraseController.text),
                        );
                        _urlController.text = url ?? '';
                        messenger.showSnackBar(const SnackBar(content: Text('Relay settings saved and applied')));
                      } catch (e) {
                        messenger.showSnackBar(
                          SnackBar(content: Text('Could not apply relay settings: ${describeError(e)}')),
                        );
                      } finally {
                        if (mounted) setState(() => _saving = false);
                      }
                    },
              child: Text(_saving ? 'Saving...' : 'Save'),
            ),
          ),
        ),
      ],
    );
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
            'This device is removed from the stash and its identity, keys, relay settings and local items '
            'are deleted. Items that exist only on this device are lost; your other devices keep theirs.',
          ),
          actions: [
            TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
            FilledButton(
              style: FilledButton.styleFrom(backgroundColor: scheme.error, foregroundColor: scheme.onError),
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Leave stash'),
            ),
          ],
        );
      },
    );
    if (confirmed != true) return;
    setState(() => _busy = true);
    await service.resetLocalData();
    navigator.popUntil((route) => route.isFirst);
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
