import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/widgets/text_prompt_dialog.dart';
import '../../core/widgets/title_bar.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../../core/utils/relative_time.dart';
import '../pairing/pairing_page.dart';
import 'readvert.dart';

class DevicesPage extends StatelessWidget {
  /// Shown inside the wide Settings layout
  final bool embedded;

  const DevicesPage({super.key, this.embedded = false});

  @override
  Widget build(BuildContext context) {
    final service = context.watch<DevicesModel>();
    return Scaffold(
      appBar: embedded ? null : StashAppBar(title: const Text('Devices')),
      backgroundColor: embedded ? Colors.transparent : null,
      body: ListView(
        children: [
          for (final member in service.members) _DeviceTile(member: member),
          const Divider(),
          const ResyncAllButton(),
        ],
      ),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: () =>
            Navigator.of(context)
                .push(MaterialPageRoute(builder: (_) => const PairingPage())),
        icon: const Icon(Icons.add),
        label: const Text('Invite device'),
      ),
    );
  }
}

class _DeviceTile extends StatelessWidget {
  final DeviceView member;

  const _DeviceTile({required this.member});

  String get _fingerprint {
    final hex = member.deviceId.replaceAll(RegExp('[^A-Za-z0-9]'), '');
    return hex.substring(0, hex.length < 12 ? hex.length : 12);
  }

  @override
  Widget build(BuildContext context) {
    final service = context.watch<DevicesModel>();
    final nickname = member.isSelf
        ? null
        : service.nicknameFor(member.deviceId);
    final pending = !member.isSelf && service.isPendingMember(member.deviceId);
    final retryRequest = pending
        ? service.pendingRequestFor(member.deviceId)
        : null;
    final scheme = Theme.of(context).colorScheme;
    return ListTile(
      leading: Icon(
        pending ? Icons.hourglass_empty : Icons.devices_other,
        color: pending ? scheme.tertiary : null,
      ),
      title: Text(
        member.isSelf ? 'This device' : (nickname ?? 'Device $_fingerprint'),
      ),
      subtitle: Text(
        pending
            ? (service.isWatchingPending
                  ? 'Waiting to connect · $_fingerprint'
                  : 'Not connected yet · $_fingerprint')
            : member.isSelf
            ? _fingerprint
            : '${_reach(context)} · $_fingerprint',
      ),
      onTap: member.isSelf ? null : () => _editNickname(context),
      trailing: member.isSelf
          ? null
          : Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (retryRequest != null)
                  IconButton(
                    icon: const Icon(Icons.qr_code),
                    tooltip: 'Show pairing code again',
                    onPressed: () => Navigator.of(context).push(
                      MaterialPageRoute(
                        builder: (_) => PairingPage(retryRequest: retryRequest),
                      ),
                    ),
                  ),
                IconButton(
                  icon: const Icon(Icons.person_remove_outlined),
                  tooltip: 'Remove device',
                  onPressed: () => _confirmRemove(context),
                ),
              ],
            ),
    );
  }

  /// How this device is reached: on the network, or else through the relay.
  String _reach(BuildContext context) {
    if (member.nearby) return 'On this network';
    final seen = member.lastSeenMs;
    final hasRelay = context.read<StashService>().hasRelay;
    final via = hasRelay ? 'Via relay' : 'Not on this network';
    if (seen == null) return via;
    final when = formatRelative(DateTime.fromMillisecondsSinceEpoch(seen));
    return '$via · on this network $when';
  }

  /// Nicknames are local only and never broadcast.
  Future<void> _editNickname(BuildContext context) async {
    final service = context.read<DevicesModel>();
    final result = await showTextPrompt(
      context,
      title: 'Nickname this device',
      confirmLabel: 'Save',
      initial: service.nicknameFor(member.deviceId),
      hint: 'Device $_fingerprint',
    );
    if (result != null) {
      await service.setNickname(member.deviceId, result);
    }
  }

  Future<void> _confirmRemove(BuildContext context) async {
    final service = context.read<DevicesModel>();
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Remove device?'),
        content: Text(
          service.isPendingMember(member.deviceId)
              ? 'This device never finished joining. Removing it also rotates the group\'s encryption key.'
              : 'This device will lose access to the group. The group\'s encryption key rotates immediately.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          TextButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Remove'),
          ),
        ],
      ),
    );
    if (confirmed != true || !context.mounted) return;
    // The removal drops this tile from the list before it returns.
    final messenger = ScaffoldMessenger.of(context);
    try {
      final told = await service.removeMember(member.deviceId);
      if (!told) {
        messenger.showSnackBar(
          const SnackBar(
            content: Text(
              "Removed. Your other devices couldn't be told yet; "
              'they will be with the next sync.',
            ),
          ),
        );
      }
    } catch (e) {
      messenger.showSnackBar(
        SnackBar(content: Text('Failed to remove device: ${describeError(e)}')),
      );
    }
  }
}
