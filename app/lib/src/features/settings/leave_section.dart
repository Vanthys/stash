import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/app_log.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/confirm.dart';
import '../../core/utils/describe_error.dart';

/// Takes this device out of its stash, once confirmed.
class LeaveTile extends StatefulWidget {
  const LeaveTile({super.key});

  @override
  State<LeaveTile> createState() => _LeaveTileState();
}

class _LeaveTileState extends State<LeaveTile> {
  bool _busy = false;

  Future<void> _confirmAndLeave() async {
    final service = context.read<StashService>();
    // The app's, not the one inside the settings modal.
    final navigator = Navigator.of(context, rootNavigator: true);
    final confirmed = await confirm(
      context,
      icon: Icons.logout_outlined,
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
    final color = Theme.of(context).colorScheme.error;
    return ListTile(
      leading: _busy
          ? const SizedBox.square(
              dimension: 24,
              child: CircularProgressIndicator(strokeWidth: 2),
            )
          : Icon(Icons.logout_outlined, color: color),
      title: Text('Leave stash', style: TextStyle(color: color)),
      subtitle: const Text(
        'Removes this device from its stash and deletes the items on it',
      ),
      onTap: _busy ? null : _confirmAndLeave,
    );
  }
}
