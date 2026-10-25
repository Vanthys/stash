import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:package_info_plus/package_info_plus.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';

/// Never shows the relay passphrase or key material.
class DebugBody extends StatefulWidget {
  const DebugBody({super.key});

  @override
  State<DebugBody> createState() => _DebugBodyState();
}

class _DebugBodyState extends State<DebugBody> {
  String? _version;
  String? _dataDir;
  String? _relayUrl;

  @override
  void initState() {
    super.initState();
    final service = context.read<StashService>();
    PackageInfo.fromPlatform().then((info) {
      if (mounted) {
        setState(() => _version = '${info.version}+${info.buildNumber}');
      }
    }, onError: (_) {});
    service.dataDirPath().then((dir) {
      if (mounted) setState(() => _dataDir = dir);
    }, onError: (_) {});
    service.relayUrl().then((url) {
      if (mounted) setState(() => _relayUrl = url);
    }, onError: (_) {});
  }

  List<(String, String)> _rows(StashService service) {
    final id = service.ownDeviceId;
    final pending = service.devices.members
        .where((m) => !m.isSelf && service.devices.isPendingMember(m.deviceId))
        .length;
    final lastSync = service.sync.lastSyncAt;
    return [
      ('App version', _version ?? '…'),
      (
        'Platform',
        '${Platform.operatingSystem} ${Platform.operatingSystemVersion}',
      ),
      (
        'Device ID',
        id == null ? '—' : base64Url.encode(id).replaceAll('=', ''),
      ),
      ('Stash state', service.lifecycle.name),
      ('Relay', _relayUrl ?? (service.hasRelay ? 'configured' : 'none')),
      ('Background sync', service.sync.backgroundSyncOn ? 'on' : 'off'),
      ('Last sync', lastSync == null ? 'never' : lastSync.toIso8601String()),
      ('Sync error', service.sync.syncError ?? 'none'),
      ('Items', '${service.items.items.length}'),
      (
        'Devices',
        '${service.devices.members.length}${pending > 0 ? ' ($pending pending)' : ''}',
      ),
      ('Data folder', _dataDir ?? '…'),
    ];
  }

  Future<void> _run(String what, Future<String> Function() action) async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      messenger.showSnackBar(SnackBar(content: Text(await action())));
    } catch (e) {
      messenger.showSnackBar(
        SnackBar(content: Text('$what failed: ${describeError(e)}')),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    context.watch<ItemsModel>();
    context.watch<SyncModel>();
    context.watch<DevicesModel>();
    final rows = _rows(service);
    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final (label, value) in rows)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 6),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(label, style: Theme.of(context).textTheme.labelMedium),
                  SelectableText(
                    value,
                    style: const TextStyle(
                      fontFamily: 'monospace',
                      fontSize: 13,
                    ),
                  ),
                ],
              ),
            ),
          const SizedBox(height: 16),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              FilledButton.tonalIcon(
                onPressed: () async {
                  final text = rows.map((r) => '${r.$1}: ${r.$2}').join('\n');
                  await Clipboard.setData(ClipboardData(text: text));
                  if (context.mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      const SnackBar(content: Text('Diagnostics copied')),
                    );
                  }
                },
                icon: const Icon(Icons.copy),
                label: const Text('Copy diagnostics'),
              ),
              OutlinedButton.icon(
                onPressed: service.sync.syncing
                    ? null
                    : () => _run('Sync', () async {
                        await service.sync.syncNow();
                        return 'Sync finished';
                      }),
                icon: const Icon(Icons.sync),
                label: const Text('Sync now'),
              ),
              OutlinedButton.icon(
                onPressed: () => _run('Resend', () async {
                  final n = await service.sync.resyncAll();
                  return 'Resent $n item${n == 1 ? '' : 's'}';
                }),
                icon: const Icon(Icons.upload),
                label: const Text('Resend all items'),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
