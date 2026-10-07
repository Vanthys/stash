// The group's device list — every device currently able to decrypt this
// stash's items. Lets you invite a new one (pairing) or remove one (which
// rotates the group's epoch — see `StashHandle::member_remove`'s doc
// comment on the Rust side).
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../../rust/api.dart';
import '../pairing/pairing_page.dart';
import 'readvert.dart';

class DevicesPage extends StatelessWidget {
  /// True when shown as a pane inside the wide Settings layout, which
  /// already provides the title.
  final bool embedded;

  const DevicesPage({super.key, this.embedded = false});

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    return Scaffold(
      appBar: embedded ? null : AppBar(title: const Text('Devices')),
      backgroundColor: embedded ? Colors.transparent : null,
      body: ListView(
        children: [
          for (final member in service.members) _DeviceTile(member: member),
          const Divider(),
          const ResyncAllButton(),
        ],
      ),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: () => Navigator.of(context).push(MaterialPageRoute(builder: (_) => const PairingPage())),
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
    final hex = base64Encode(member.deviceId).replaceAll(RegExp('[^A-Za-z0-9]'), '');
    return hex.substring(0, hex.length < 12 ? hex.length : 12);
  }

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    final nickname = member.isSelf ? null : service.nicknameFor(member.deviceId);
    final pending = !member.isSelf && service.isPendingMember(member.deviceId);
    final scheme = Theme.of(context).colorScheme;
    return ListTile(
      leading: Icon(pending ? Icons.hourglass_empty : Icons.devices_other, color: pending ? scheme.tertiary : null),
      title: Text(member.isSelf ? 'This device' : (nickname ?? 'Device $_fingerprint')),
      subtitle: Text(pending ? 'Waiting to connect · $_fingerprint' : _fingerprint),
      onTap: member.isSelf ? null : () => _editNickname(context),
      trailing: member.isSelf
          ? null
          : IconButton(
              icon: const Icon(Icons.person_remove_outlined),
              tooltip: 'Remove device',
              onPressed: () => _confirmRemove(context),
            ),
    );
  }

  /// Sets this device's own, purely local label for `member` — never
  /// broadcast to the group, see `StashService.setNickname`'s doc.
  Future<void> _editNickname(BuildContext context) async {
    final service = context.read<StashService>();
    final controller = TextEditingController(text: service.nicknameFor(member.deviceId));
    final result = await showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Nickname this device'),
        content: TextField(
          controller: controller,
          autofocus: true,
          decoration: InputDecoration(hintText: 'Device $_fingerprint'),
          onSubmitted: (value) => Navigator.pop(context, value),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          TextButton(onPressed: () => Navigator.pop(context, controller.text), child: const Text('Save')),
        ],
      ),
    );
    controller.dispose();
    if (result != null) {
      await service.setNickname(member.deviceId, result);
    }
  }

  Future<void> _confirmRemove(BuildContext context) async {
    final service = context.read<StashService>();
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
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          TextButton(onPressed: () => Navigator.pop(context, true), child: const Text('Remove')),
        ],
      ),
    );
    if (confirmed == true) {
      try {
        await service.removeMember(member.deviceId);
      } catch (e) {
        if (context.mounted) {
          ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Failed to remove device: ${describeError(e)}')));
        }
      }
    }
  }
}
