import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/widgets/title_bar.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../../rust_api.dart';
import '../pairing/pairing_page.dart';
import 'readvert.dart';

class DevicesPage extends StatelessWidget {
  /// Shown inside the wide Settings layout, which provides the title.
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
    final service = context.watch<DevicesModel>();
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

  /// Nicknames are local only and never broadcast.
  Future<void> _editNickname(BuildContext context) async {
    final service = context.read<DevicesModel>();
    final result = await showDialog<String>(
      context: context,
      builder: (_) => _NicknameDialog(initial: service.nicknameFor(member.deviceId), hint: 'Device $_fingerprint'),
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

/// Owns its controller so it outlives the dialog's exit animation.
class _NicknameDialog extends StatefulWidget {
  final String? initial;
  final String hint;

  const _NicknameDialog({required this.initial, required this.hint});

  @override
  State<_NicknameDialog> createState() => _NicknameDialogState();
}

class _NicknameDialogState extends State<_NicknameDialog> {
  late final _controller = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Nickname this device'),
      content: TextField(
        controller: _controller,
        autofocus: true,
        decoration: InputDecoration(hintText: widget.hint),
        onSubmitted: (value) => Navigator.pop(context, value),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        TextButton(onPressed: () => Navigator.pop(context, _controller.text), child: const Text('Save')),
      ],
    );
  }
}
