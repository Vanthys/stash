// Re-broadcasts all items for devices that joined after they were sent.
// The relay mailbox is a short-lived ring buffer, not a backlog.
import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../rust_api.dart';

class ResyncAllButton extends StatefulWidget {
  const ResyncAllButton({super.key});

  @override
  State<ResyncAllButton> createState() => _ResyncAllButtonState();
}

class _ResyncAllButtonState extends State<ResyncAllButton> {
  bool _busy = false;

  Future<void> _run() async {
    final service = context.read<SyncModel>();
    setState(() => _busy = true);
    try {
      final count = await service.resyncAll();
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              'Re-sent $count item${count == 1 ? '' : 's'} to the group',
            ),
          ),
        );
      }
    } on ApiError catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Resync failed: ${e.message}')));
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListTile(
      leading: _busy
          ? const SizedBox(
              width: 24,
              height: 24,
              child: CircularProgressIndicator(strokeWidth: 2),
            )
          : const Icon(Icons.campaign_outlined),
      title: const Text('Resync all items'),
      subtitle: const Text(
        'Re-announce every stored item — useful right after a new device joins',
      ),
      onTap: _busy ? null : _run,
    );
  }
}
