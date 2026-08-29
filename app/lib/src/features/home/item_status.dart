// Sync-status indicator: "Uploading/Downloading NN%" while a transfer is
// live (see `StashService.transferProgress`), otherwise "Local" / "Synced"
// — see `ItemView.synced`'s doc comment for exactly what that does and
// doesn't promise (a broadcast succeeded, not a delivery receipt from every
// other device). Tapping it while `!synced` retries — see `onRetry`.
import 'package:flutter/material.dart';

import '../../core/services/stash_service.dart';
import '../../rust/api.dart';

class ItemStatusChip extends StatelessWidget {
  final ItemView item;
  final TransferProgressInfo? progress;
  final VoidCallback? onRetry;

  const ItemStatusChip({super.key, required this.item, this.progress, this.onRetry});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final progress = this.progress;

    if (progress != null) {
      final verb = progress.direction == TransferDirection.upload ? 'Uploading' : 'Downloading';
      final pct = progress.fraction;
      return Tooltip(
        message: pct != null ? '$verb — ${(pct * 100).round()}%' : verb,
        child: Chip(
          visualDensity: VisualDensity.compact,
          materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
          avatar: SizedBox(
            width: 16,
            height: 16,
            child: CircularProgressIndicator(strokeWidth: 2, value: pct),
          ),
          label: Text(pct != null ? '$verb ${(pct * 100).round()}%' : verb),
          padding: EdgeInsets.zero,
        ),
      );
    }

    final synced = item.synced;
    final chip = Chip(
      visualDensity: VisualDensity.compact,
      materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
      avatar: Icon(synced ? Icons.cloud_done_outlined : Icons.cloud_off_outlined, size: 16),
      label: Text(synced ? 'Synced' : 'Local'),
      backgroundColor: synced ? scheme.secondaryContainer : scheme.surfaceContainerHighest,
      padding: EdgeInsets.zero,
    );

    if (synced || onRetry == null) {
      return Tooltip(
        message: synced ? 'Sent to the group (direct or via relay)' : "Not sent yet — only on this device so far",
        child: chip,
      );
    }
    return Tooltip(
      message: "Not sent yet — tap to retry",
      child: InkWell(borderRadius: BorderRadius.circular(16), onTap: onRetry, child: chip),
    );
  }
}
