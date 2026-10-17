import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../rust_api.dart';
import 'attachment_thumbnail.dart';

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
                        Expanded(
                          child: Text('${members.length} items', style: Theme.of(context).textTheme.bodySmall),
                        ),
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

/// Leads an expanded group's items, and collapses it again.
class GroupHeaderCard extends StatelessWidget {
  final List<ItemView> members;
  final VoidCallback onCollapse;

  const GroupHeaderCard({super.key, required this.members, required this.onCollapse});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Card(
      color: scheme.secondaryContainer,
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onCollapse,
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(Icons.layers_outlined, size: 28, color: scheme.onSecondaryContainer),
              const SizedBox(height: 8),
              Expanded(
                child: Text(
                  groupTitle(members),
                  maxLines: 4,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(color: scheme.onSecondaryContainer),
                ),
              ),
              Row(
                children: [
                  Icon(Icons.unfold_less, size: 14, color: scheme.onSecondaryContainer),
                  const SizedBox(width: 4),
                  Expanded(
                    child: Text(
                      'Collapse ${members.length} items',
                      style: Theme.of(context).textTheme.bodySmall?.copyWith(color: scheme.onSecondaryContainer),
                    ),
                  ),
                  _GroupMenu(members: members),
                ],
              ),
            ],
          ),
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
