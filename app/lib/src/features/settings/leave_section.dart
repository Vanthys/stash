import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/app_log.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';

class LeaveSection extends StatefulWidget {
  const LeaveSection({super.key});

  @override
  State<LeaveSection> createState() => _LeaveSectionState();
}

class _LeaveSectionState extends State<LeaveSection> {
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
