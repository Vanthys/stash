import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/motion.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/corners.dart';
import 'group_moves.dart';

/// Drags an item onto a group or another item: at once with a mouse, after a
/// long press with a finger, which otherwise scrolls.
class DraggableItem extends StatelessWidget {
  final ItemView item;
  final Widget child;

  const DraggableItem({super.key, required this.item, required this.child});

  @override
  Widget build(BuildContext context) {
    final feedback = Opacity(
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
    );
    final left = Opacity(opacity: 0.3, child: child);
    return _MouseDraggable(
      data: item,
      feedback: feedback,
      childWhenDragging: left,
      child: _TouchDraggable(
        data: item,
        feedback: feedback,
        childWhenDragging: left,
        child: child,
      ),
    );
  }
}

/// Not for a mouse, or holding a click for long would drag the card in place.
class _TouchDraggable extends LongPressDraggable<ItemView> {
  const _TouchDraggable({
    required super.data,
    required super.feedback,
    required super.childWhenDragging,
    required super.child,
  });

  @override
  DelayedMultiDragGestureRecognizer createRecognizer(
    GestureMultiDragStartCallback onStart,
  ) => super.createRecognizer(onStart)
    ..supportedDevices = {
      for (final kind in PointerDeviceKind.values)
        if (kind != PointerDeviceKind.mouse) kind,
    };
}

class _MouseDraggable extends Draggable<ItemView> {
  const _MouseDraggable({
    required super.data,
    required super.feedback,
    required super.childWhenDragging,
    required super.child,
  });

  @override
  MultiDragGestureRecognizer createRecognizer(
    GestureMultiDragStartCallback onStart,
  ) => _MouseDragRecognizer()..onStart = onStart;
}

class _MouseDragRecognizer extends MultiDragGestureRecognizer {
  _MouseDragRecognizer()
    : super(debugOwner: null, supportedDevices: {PointerDeviceKind.mouse});

  @override
  MultiDragPointerState createNewPointerState(PointerDownEvent event) =>
      _MouseDragState(event.position, event.kind, gestureSettings);

  @override
  String get debugDescription => 'mouse drag';
}

class _MouseDragState extends MultiDragPointerState {
  _MouseDragState(super.initialPosition, super.kind, super.gestureSettings);

  /// Flutter's own is a single pixel, so a shaky click would drag the card
  /// instead of opening it.
  static const _slop = 6.0;

  @override
  void checkForResolutionAfterMove() {
    if (pendingDelta!.distance > _slop) resolve(GestureDisposition.accepted);
  }

  @override
  void accepted(GestureMultiDragStartCallback starter) =>
      starter(initialPosition);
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
      onAcceptWithDetails: (details) =>
          groupItems(context, details.data, target),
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
                    width: 2,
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
          groupItems(context, details.data, member);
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
      onAcceptWithDetails: (details) => ungroupItem(context, details.data),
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
