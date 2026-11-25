import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/relay_health.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/format_bytes.dart';
import '../../core/utils/relative_time.dart';
import 'relay_page.dart';

class SyncRelayBody extends StatelessWidget {
  const SyncRelayBody({super.key});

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
