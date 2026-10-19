import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../rust_api.dart';
import 'attachment_thumbnail.dart';
import 'grid_layout.dart';

/// A group's name if it has one, else taken from its first item: the first
/// line of its text, or its first attachment's name.
String groupTitle(List<ItemView> members) {
  final first = members.first;
  final name = first.groupName;
  if (name != null) return name;
  final line = first.text.trim().split('\n').first.trim();
  if (line.isNotEmpty) return line;
  if (first.attachments.isNotEmpty) return first.attachments.first.name;
  return 'Group';
}

/// Items that share a group id, collapsed into one stacked card. Tapping expands it in place.
class GroupCard extends StatelessWidget {
  /// Oldest first.
  final List<ItemView> members;
  final VoidCallback onExpand;

  const GroupCard({super.key, required this.members, required this.onExpand});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final cover = members.first;
    // The two offset cards behind make it read as a stack.
    return Stack(
      children: [
        Positioned.fill(left: 8, right: 8, child: Card(color: scheme.surfaceContainerHighest)),
        Positioned.fill(top: 4, left: 4, right: 4, child: Card(color: scheme.surfaceContainerHigh)),
        Positioned.fill(
          top: 8,
          child: Card(
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              onTap: onExpand,
              child: Padding(
                padding: const EdgeInsets.all(12),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Expanded(
                      child: cover.attachments.isNotEmpty
                          ? AttachmentThumbnail(itemId: cover.id, attachment: cover.attachments.first)
                          : Align(alignment: Alignment.topLeft, child: Icon(kindIcon(cover.kind), size: 28)),
                    ),
                    const SizedBox(height: 6),
                    Text(groupTitle(members), maxLines: 2, overflow: TextOverflow.ellipsis),
                    Row(
                      children: [
                        Icon(Icons.layers_outlined, size: 14, color: scheme.onSurfaceVariant),
                        const SizedBox(width: 4),
                        Expanded(child: Text('${members.length} items', style: Theme.of(context).textTheme.bodySmall)),
                        _GroupMenu(members: members),
                      ],
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }
}

/// An expanded group: a tinted panel with a title bar around its items, so
/// where it starts and ends is clear. Tapping the bar collapses it.
///
/// Its items sit on the outer grid's columns: the panel spans [span] of
/// them, and its tint bleeds into the gutters around it.
class ExpandedGroupPanel extends StatelessWidget {
  final List<ItemView> members;
  final VoidCallback onCollapse;
  final GridMetrics metrics;
  final int span;
  final Widget Function(ItemView item) itemBuilder;

  const ExpandedGroupPanel({
    super.key,
    required this.members,
    required this.onCollapse,
    required this.metrics,
    required this.span,
    required this.itemBuilder,
  });

  static const _bleed = GridMetrics.gap / 2;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final onColor = scheme.onSecondaryContainer;
    final rows = packRows(members, span, (_) => 1);
    return Stack(
      clipBehavior: Clip.none,
      children: [
        Positioned(
          left: -_bleed,
          right: -_bleed,
          top: -_bleed,
          bottom: -_bleed,
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: scheme.secondaryContainer.withValues(alpha: 0.45),
              borderRadius: BorderRadius.circular(16),
              border: Border.all(color: scheme.secondaryContainer, width: 2),
            ),
          ),
        ),
        Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _header(context, onColor),
            for (final (index, row) in rows.indexed) ...[
              if (index > 0) const SizedBox(height: GridMetrics.gap),
              GridRowView(cells: row, metrics: metrics, cellBuilder: (item, _) => itemBuilder(item)),
            ],
          ],
        ),
      ],
    );
  }

  Widget _header(BuildContext context, Color onColor) {
    return InkWell(
      onTap: onCollapse,
      borderRadius: BorderRadius.circular(12),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(6, 0, 0, 6),
        child: Row(
          children: [
            Icon(Icons.layers_outlined, size: 20, color: onColor),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                '${groupTitle(members)} · ${members.length}',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.titleSmall?.copyWith(color: onColor),
              ),
            ),
            _GroupMenu(members: members),
            IconButton(
              icon: Icon(Icons.unfold_less, color: onColor),
              tooltip: 'Collapse',
              onPressed: onCollapse,
            ),
          ],
        ),
      ),
    );
  }
}

class _GroupMenu extends StatelessWidget {
  final List<ItemView> members;

  const _GroupMenu({required this.members});

  Future<void> _rename(BuildContext context) async {
    final service = context.read<ItemsModel>();
    final controller = TextEditingController(text: members.first.groupName ?? '');
    final name = await showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Rename group'),
        content: TextField(
          controller: controller,
          autofocus: true,
          decoration: InputDecoration(hintText: groupTitle(members), helperText: 'Leave empty to use the first item'),
          onSubmitted: (value) => Navigator.pop(context, value),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          TextButton(onPressed: () => Navigator.pop(context, controller.text), child: const Text('Rename')),
        ],
      ),
    );
    controller.dispose();
    if (name != null) await service.renameGroup(members.first.groupId!, name);
  }

  Future<void> _confirmRemove(BuildContext context) async {
    final service = context.read<ItemsModel>();
    final groupId = members.first.groupId!;
    final count = service.itemsInGroup(groupId).length;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Remove group?'),
        content: Text('All $count items in this group are removed on every device.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          TextButton(onPressed: () => Navigator.pop(context, true), child: const Text('Remove all')),
        ],
      ),
    );
    if (confirmed == true) await service.removeGroup(groupId);
  }

  @override
  Widget build(BuildContext context) {
    final error = Theme.of(context).colorScheme.error;
    return PopupMenuButton<VoidCallback>(
      icon: const Icon(Icons.more_vert, size: 18),
      padding: EdgeInsets.zero,
      tooltip: 'More',
      onSelected: (action) => action(),
      itemBuilder: (context) => [
        PopupMenuItem(
          value: () => _rename(context),
          child: const ListTile(
            leading: Icon(Icons.drive_file_rename_outline),
            title: Text('Rename group'),
            contentPadding: EdgeInsets.zero,
          ),
        ),
        PopupMenuItem(
          value: () => _confirmRemove(context),
          child: ListTile(
            leading: Icon(Icons.delete_sweep_outlined, color: error),
            title: Text('Delete group', style: TextStyle(color: error)),
            contentPadding: EdgeInsets.zero,
          ),
        ),
      ],
    );
  }
}
