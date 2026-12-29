import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/motion.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/corners.dart';

/// Long-press an item to drag it onto a group or another item.
class DraggableItem extends StatelessWidget {
  final ItemView item;
  final Widget child;

  const DraggableItem({super.key, required this.item, required this.child});

  @override
  Widget build(BuildContext context) {
    return LongPressDraggable<ItemView>(
      data: item,
      feedback: Opacity(
        opacity: 0.85,
        child: SizedBox.fromSize(
          size:
              (context.findRenderObject() as RenderBox?)?.size ??
              const Size(160, 180),
          child: Material(
            elevation: 6,
            borderRadius: Corners.surface,
            child: child,
          ),
        ),
      ),
      childWhenDragging: Opacity(opacity: 0.3, child: child),
      child: child,
    );
  }
}

/// Whether [a] and [b] are in the same group, by [ItemsModel.groupOf].
bool sameGroup(ItemsModel model, ItemView a, ItemView b) {
  final (ga, gb) = (model.groupOf(a), model.groupOf(b));
  return ga != null && gb != null && ga == gb;
}

/// A plain item or a collapsed group. Highlights while an item hovers over
/// it, and groups the dropped item with [target], or with the group [target]
/// stands for.
class ItemDropTarget extends StatelessWidget {
  /// A member of the group, or the item dropped onto.
  final ItemView target;
  final Widget child;

  const ItemDropTarget({super.key, required this.target, required this.child});

  @override
  Widget build(BuildContext context) {
    final model = context.read<ItemsModel>();
    return DragTarget<ItemView>(
      onWillAcceptWithDetails: (details) =>
          details.data.id != target.id &&
          !sameGroup(model, details.data, target),
      onAcceptWithDetails: (details) => model.groupWith(details.data, target),
      builder: (context, candidates, _) => AnimatedScale(
        scale: candidates.isEmpty ? 1 : 1.04,
        duration: Motion.short,
        curve: Motion.curve,
        child: DecoratedBox(
          position: DecorationPosition.foreground,
          decoration: BoxDecoration(
            borderRadius: Corners.aroundCard,
            border: candidates.isEmpty
                ? null
                : Border.all(
                    color: Theme.of(context).colorScheme.primary,
                    width: 3,
                  ),
          ),
          child: child,
        ),
      ),
    );
  }
}

/// What an item hovering over a group's panel would do there.
enum PanelDrop { none, add, stay }

/// An expanded group's panel or sidebar entry, as one drop target: an item from elsewhere
/// joins the group, one of its own stays put. Taking it in stops the drop
/// from reaching [UngroupDropArea] behind, which would remove it.
class GroupPanelDropTarget extends StatelessWidget {
  /// Any member of the group.
  final ItemView member;
  final Widget Function(PanelDrop drop) builder;

  const GroupPanelDropTarget({
    super.key,
    required this.member,
    required this.builder,
  });

  @override
  Widget build(BuildContext context) {
    final model = context.read<ItemsModel>();
    return DragTarget<ItemView>(
      onAcceptWithDetails: (details) {
        if (!sameGroup(model, details.data, member)) {
          model.groupWith(details.data, member);
        }
      },
      builder: (context, candidates, _) =>
          builder(switch (candidates.firstOrNull) {
            null => PanelDrop.none,
            final dragged when sameGroup(model, dragged, member) =>
              PanelDrop.stay,
            _ => PanelDrop.add,
          }),
    );
  }
}

/// Takes a grouped item out of its group when it's dropped here.
class LeaveGroupTarget extends StatelessWidget {
  final Widget Function(bool hovering) builder;

  const LeaveGroupTarget({super.key, required this.builder});

  @override
  Widget build(BuildContext context) {
    final model = context.read<ItemsModel>();
    return DragTarget<ItemView>(
      onWillAcceptWithDetails: (details) => model.groupOf(details.data) != null,
      onAcceptWithDetails: (details) =>
          model.setItemsGroup([details.data.id], null),
      builder: (context, candidates, _) => builder(candidates.isNotEmpty),
    );
  }
}

/// Behind the whole grid: a grouped item dropped anywhere no other target
/// takes it leaves its group.
class UngroupDropArea extends StatelessWidget {
  final Widget child;

  const UngroupDropArea({super.key, required this.child});

  @override
  Widget build(BuildContext context) {
    return LeaveGroupTarget(builder: (_) => child);
  }
}
