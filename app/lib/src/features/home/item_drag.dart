import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/item_ids.dart';
import '../../rust_api.dart';

/// Long-press an item to drag it onto a group or another item.
class DraggableItem extends StatelessWidget {
  final ItemView item;
  final VoidCallback onDragStarted;
  final VoidCallback onDragEnded;
  final Widget child;

  const DraggableItem({
    super.key,
    required this.item,
    required this.onDragStarted,
    required this.onDragEnded,
    required this.child,
  });

  @override
  Widget build(BuildContext context) {
    return LongPressDraggable<ItemView>(
      data: item,
      onDragStarted: onDragStarted,
      onDragEnd: (_) => onDragEnded(),
      feedback: Opacity(
        opacity: 0.85,
        child: SizedBox.fromSize(
          size: (context.findRenderObject() as RenderBox?)?.size ?? const Size(160, 180),
          child: Material(elevation: 6, borderRadius: BorderRadius.circular(12), child: child),
        ),
      ),
      childWhenDragging: Opacity(opacity: 0.3, child: child),
      child: child,
    );
  }
}

/// Highlights while an item hovers over it, and groups the dropped item
/// with [target], or with the group [target] stands for.
class ItemDropTarget extends StatelessWidget {
  /// A member of the group, or the item dropped onto.
  final ItemView target;
  final Widget child;

  const ItemDropTarget({super.key, required this.target, required this.child});

  bool _accepts(ItemView? dragged) {
    if (dragged == null || bytesEqual(dragged.id, target.id)) return false;
    final group = target.groupId;
    return group == null || dragged.groupId == null || !bytesEqual(dragged.groupId!, group);
  }

  @override
  Widget build(BuildContext context) {
    return DragTarget<ItemView>(
      onWillAcceptWithDetails: (details) => _accepts(details.data),
      onAcceptWithDetails: (details) => context.read<ItemsModel>().groupWith(details.data, target),
      builder: (context, candidates, _) => DecoratedBox(
        position: DecorationPosition.foreground,
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(12),
          border: candidates.isEmpty ? null : Border.all(color: Theme.of(context).colorScheme.primary, width: 3),
        ),
        child: child,
      ),
    );
  }
}

/// Appears while a grouped item is dragged. Dropping on it takes the item out of its group.
class UngroupDropZone extends StatelessWidget {
  const UngroupDropZone({super.key});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return DragTarget<ItemView>(
      onWillAcceptWithDetails: (details) => details.data.groupId != null,
      onAcceptWithDetails: (details) => context.read<ItemsModel>().setItemGroup(details.data.id, null),
      builder: (context, candidates, _) {
        final hovering = candidates.isNotEmpty;
        return SafeArea(
          child: Container(
            margin: const EdgeInsets.all(16),
            padding: const EdgeInsets.symmetric(vertical: 16),
            decoration: BoxDecoration(
              color: hovering ? scheme.primaryContainer : scheme.surfaceContainerHigh,
              borderRadius: BorderRadius.circular(16),
              border: Border.all(color: scheme.primary, width: hovering ? 3 : 1),
            ),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                const Icon(Icons.output),
                const SizedBox(width: 8),
                Text(hovering ? 'Release to remove from group' : 'Drop here to remove from group'),
              ],
            ),
          ),
        );
      },
    );
  }
}
