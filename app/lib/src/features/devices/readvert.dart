// A button that readvertises (re-broadcasts) all stored items — the manual
// fix for a device that joins the group *after* items already existed (the
// relay's mailbox is a short-lived ring buffer, not a durable backlog; see
// `StashHandle::resync_all`'s doc comment on the Rust side for the full
// story). Surfaced from the devices page since it's naturally something you
// reach for right after inviting someone new.
import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../rust/api.dart';

class ResyncAllButton extends StatefulWidget {
  const ResyncAllButton({super.key});

  @override
  State<ResyncAllButton> createState() => _ResyncAllButtonState();
}

class _ResyncAllButtonState extends State<ResyncAllButton> {
  bool _busy = false;

  Future<void> _run() async {
    final service = context.read<StashService>();
    setState(() => _busy = true);
    try {
      final count = await service.resyncAll();
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Re-sent $count item${count == 1 ? '' : 's'} to the group')));
      }
    } on ApiError catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Resync failed: ${e.message}')));
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListTile(
      leading: _busy
          ? const SizedBox(width: 24, height: 24, child: CircularProgressIndicator(strokeWidth: 2))
          : const Icon(Icons.campaign_outlined),
      title: const Text('Resync all items'),
      subtitle: const Text('Re-announce every stored item — useful right after a new device joins'),
      onTap: _busy ? null : _run,
    );
  }
}
