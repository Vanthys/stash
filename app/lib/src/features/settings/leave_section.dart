import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/app_log.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/confirm.dart';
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
    // The app's, not the one inside the settings modal.
    final navigator = Navigator.of(context, rootNavigator: true);
    final confirmed = await confirm(
      context,
      icon: Icons.logout,
      title: 'Leave this stash?',
      content:
          'Your other devices are told that this device left, and its identity, keys, relay settings and '
          'local items are deleted. Items that exist only on this device are lost; your other devices keep theirs.',
      confirmLabel: 'Leave stash',
      destructive: true,
    );
    if (!confirmed || !mounted) return;
    setState(() => _busy = true);
    try {
      await service.announceLeave();
    } catch (e) {
      AppLog.instance.warning('leave not announced: $e');
      if (!mounted) return;
      if (!await _confirmLeaveUnannounced(e)) {
        if (mounted) setState(() => _busy = false);
        return;
      }
    }
    await service.resetLocalData();
    navigator.popUntil((route) => route.isFirst);
  }

  Future<bool> _confirmLeaveUnannounced(Object error) => confirm(
    context,
    icon: Icons.cloud_off_outlined,
    title: "Couldn't tell your other devices",
    content:
        '${describeError(error)}\n\n'
        'If you leave anyway, they keep listing this device until you remove it from one of them.',
    confirmLabel: 'Leave anyway',
  );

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
