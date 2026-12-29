// "Synced" means a broadcast succeeded, not that every device received it.
import 'package:material_ui/material_ui.dart';

import '../../core/ui/platform.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/corners.dart';

const syncedNote = 'Sent to your other devices, directly or through the relay';
const _notSyncedNote = 'Not synced yet, only on this device';
String get retrySyncNote => '$_notSyncedNote. $tapVerbCapital to retry.';

class ItemStatusChip extends StatelessWidget {
  final ItemView item;
  final TransferProgressInfo? progress;
  final VoidCallback? onRetry;

  /// Small text without a background.
  final bool quiet;

  const ItemStatusChip({
    super.key,
    required this.item,
    this.progress,
    this.onRetry,
    this.quiet = false,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final progress = this.progress;

    if (progress != null) {
      final verb = progress.direction == TransferDirection.upload
          ? 'Uploading'
          : 'Downloading';
      final pct = progress.fraction;
      return Tooltip(
        message: pct != null ? '$verb — ${(pct * 100).round()}%' : verb,
        child: _label(
          context,
          SizedBox(
            width: 16,
            height: 16,
            child: CircularProgressIndicator(strokeWidth: 2, value: pct),
          ),
          pct != null ? '$verb ${(pct * 100).round()}%' : verb,
        ),
      );
    }

    final synced = item.synced;
    final chip = _label(
      context,
      Icon(
        synced ? Icons.cloud_done_outlined : Icons.cloud_off_outlined,
        size: 16,
        // Stands out on a card as well.
        color: !synced
            ? scheme.error
            : quiet
            ? scheme.onSurfaceVariant
            : null,
      ),
      synced ? 'Synced' : 'Not synced',
      background: synced
          ? scheme.secondaryContainer
          : scheme.surfaceContainerHighest,
    );

    if (synced || onRetry == null) {
      return Tooltip(
        message: synced ? syncedNote : _notSyncedNote,
        child: chip,
      );
    }
    return Tooltip(
      message: retrySyncNote,
      child: InkWell(
        borderRadius: Corners.control,
        onTap: onRetry,
        child: chip,
      ),
    );
  }

  Widget _label(
    BuildContext context,
    Widget icon,
    String text, {
    Color? background,
  }) => quiet
      ? Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            icon,
            const SizedBox(width: 6),
            Text(text, style: Theme.of(context).textTheme.bodySmall),
          ],
        )
      : Chip(
          visualDensity: VisualDensity.compact,
          materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
          avatar: icon,
          label: Text(text),
          backgroundColor: background,
          padding: EdgeInsets.zero,
        );
}
