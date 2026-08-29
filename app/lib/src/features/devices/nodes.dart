// The group's device list — every device currently able to decrypt this
// stash's items. Lets you invite a new one (pairing) or remove one (which
// rotates the group's epoch — see `StashHandle::member_remove`'s doc
// comment on the Rust side).
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../rust/api.dart';
import '../pairing/pairing_page.dart';
import 'readvert.dart';

class DevicesPage extends StatelessWidget {
  const DevicesPage({super.key});

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    return Scaffold(
      appBar: AppBar(title: const Text('Devices')),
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
    return ListTile(
      leading: const Icon(Icons.devices_other),
      title: Text(member.isSelf ? 'This device' : 'Device $_fingerprint'),
      subtitle: Text(_fingerprint),
      trailing: member.isSelf
          ? null
          : IconButton(
              icon: const Icon(Icons.person_remove_outlined),
              tooltip: 'Remove device',
              onPressed: () => _confirmRemove(context),
            ),
    );
  }

  Future<void> _confirmRemove(BuildContext context) async {
    final service = context.read<StashService>();
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Remove device?'),
        content: const Text(
          'This device will lose access to the group. The group\'s encryption key rotates immediately.',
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
          ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Failed to remove device: $e')));
        }
      }
    }
  }
}
