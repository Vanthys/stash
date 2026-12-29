import 'dart:ui' show lerpDouble;

import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/motion.dart';
import '../../core/services/desktop_layout.dart';
import '../../core/services/stash_service.dart';
import '../../core/theme.dart';
import '../../core/ui/confirm.dart';
import '../../core/ui/corners.dart';
import '../../core/ui/item_kind.dart';
import '../../core/ui/menu.dart';
import '../../core/ui/platform.dart';
import '../../core/ui/snack.dart';
import '../../core/utils/describe_error.dart';
import '../../core/widgets/text_prompt_dialog.dart';
import 'attachment_thumbnail.dart';
import 'grid_layout.dart';
import 'item_drag.dart';

/// A group's name if it has one, else taken from its first item.
String groupTitle(List<ItemView> members) =>
    members.first.groupName ?? firstItemTitle(members);

/// What a group without a name is called: the first line of its first item's
/// text, or its first attachment's name.
String firstItemTitle(List<ItemView> members) {
  final first = members.first;
  final line = first.text.trim().split('\n').first.trim();
  if (line.isNotEmpty) return line;
  if (first.attachments.isNotEmpty) return first.attachments.first.name;
  return 'Group';
}

/// Items that share a group id, collapsed into one stacked card.
class GroupCard extends StatelessWidget {
  /// Oldest first.
  final List<ItemView> members;
  final VoidCallback onOpen;

  /// Previews several of the items, not just the first.
  final bool showsContents;

  /// Where the card on top of the stack is.
  static const topCardInset = EdgeInsets.only(top: 8);

  const GroupCard({
    super.key,
    required this.members,
    required this.onOpen,
    this.showsContents = false,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final cover = members.first;
    // The two offset cards behind make it read as a stack, closer to the
    // page's color the further back they are.
    return Stack(
      children: [
        Positioned.fill(
          left: 8,
          right: 8,
          child: Card(color: scheme.surfaceContainer),
        ),
        Positioned.fill(
          top: 4,
          left: 4,
          right: 4,
          child: Card(
            color: Color.lerp(
              scheme.surfaceContainer,
              scheme.surfaceContainerHigh,
              0.5,
            ),
          ),
        ),
        Positioned.fill(
          top: 8,
          child: Card(
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              onTap: onOpen,
              onSecondaryTapUp: (details) =>
                  showGroupMenu(context, members, details.globalPosition),
              child: Padding(
                padding: const EdgeInsets.all(12),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Expanded(
                      child: showsContents
                          ? _GroupContents(members: members)
                          : cover.attachments.isNotEmpty
                          ? AttachmentThumbnail(
                              // The cover changes when the first member does.
                              key: ValueKey(cover.attachments.first.blobId),
                              itemId: cover.id,
                              attachment: cover.attachments.first,
                            )
                          : Align(
                              alignment: Alignment.topLeft,
                              child: Icon(cover.kind.icon, size: 28),
                            ),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      groupTitle(members),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                    Row(
                      children: [
                        Icon(
                          Icons.folder_outlined,
                          size: 14,
                          color: scheme.onSurfaceVariant,
                        ),
                        const SizedBox(width: 4),
                        Expanded(
                          child: Text(
                            '${members.length} items',
                            style: Theme.of(context).textTheme.bodySmall,
                          ),
                        ),
                        GroupMenu(
                          members: members,
                          iconSize: cardActionIconSize,
                          style: cardMenuStyle,
                        ),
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

/// A group's first items, two to a row.
class _GroupContents extends StatelessWidget {
  final List<ItemView> members;

  const _GroupContents({required this.members});

  @override
  Widget build(BuildContext context) {
    final shown = members.take(4).toList();
    final rows = [shown.take(2), if (shown.length > 2) shown.skip(2)];
    return Column(
      children: [
        for (final (index, row) in rows.indexed) ...[
          if (index > 0) const SizedBox(height: 4),
          Expanded(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final (index, item) in row.indexed) ...[
                  if (index > 0) const SizedBox(width: 4),
                  Expanded(child: _tile(context, item)),
                ],
              ],
            ),
          ),
        ],
      ],
    );
  }

  Widget _tile(BuildContext context, ItemView item) {
    if (item.attachments.firstOrNull case final attachment?) {
      return AttachmentThumbnail(
        key: ValueKey(attachment.blobId),
        itemId: item.id,
        attachment: attachment,
      );
    }
    final theme = Theme.of(context);
    final text = item.kind == ItemKind.link
        ? Uri.tryParse(item.text.trim())?.host ?? item.text
        : item.text.trim().replaceAll(_markers, '');
    return Container(
      padding: const EdgeInsets.all(6),
      clipBehavior: Clip.hardEdge,
      decoration: BoxDecoration(
        color: theme.colorScheme.inset,
        borderRadius: Corners.part,
      ),
      child: Text(
        text.length > 200 ? text.substring(0, 200) : text,
        overflow: TextOverflow.fade,
        style: theme.textTheme.bodySmall?.copyWith(fontSize: 11),
      ),
    );
  }

  /// Markdown for headings, lists, quotes, bold and code: noise at this size.
  static final _markers = RegExp(
    r'^\s*(#{1,6}|[-*+>])\s+|\*\*|`',
    multiLine: true,
  );
}

/// An expanded group: a tinted panel with a title bar around its items, so
/// where it starts and ends is clear. Tapping the bar collapses it.
///
/// Its items sit on the outer grid's columns: the panel spans [span] of
/// them, and its tint bleeds into the gutters around it. It grows out of a
/// card's size when shown, and shrinks back into it while [collapsing],
/// calling [onCollapsed] once it has.
class ExpandedGroupPanel extends StatefulWidget {
  final List<ItemView> members;
  final GridMetrics metrics;
  final int span;
  final Widget Function(ItemView item) itemBuilder;
  final VoidCallback onCollapse;
  final bool collapsing;
  final VoidCallback onCollapsed;

  /// What the item being dragged over it would do.
  final PanelDrop drop;

  const ExpandedGroupPanel({
    super.key,
    required this.members,
    required this.metrics,
    required this.span,
    required this.itemBuilder,
    this.drop = PanelDrop.none,
    required this.onCollapse,
    required this.collapsing,
    required this.onCollapsed,
  });

  static const headerHeight = 40.0;
  static const _bleed = GridMetrics.gap / 2;

  @override
  State<ExpandedGroupPanel> createState() => _ExpandedGroupPanelState();
}

class _ExpandedGroupPanelState extends State<ExpandedGroupPanel>
    with SingleTickerProviderStateMixin {
  late final _controller = AnimationController(
    vsync: this,
    duration: Motion.medium,
  )..forward();
  late final _size = CurvedAnimation(parent: _controller, curve: Motion.curve);

  @override
  void didUpdateWidget(ExpandedGroupPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.collapsing == oldWidget.collapsing) return;
    if (widget.collapsing) {
      // Only completes if not expanded again on the way.
      _controller.reverse().then((_) => widget.onCollapsed());
    } else {
      _controller.forward();
    }
  }

  @override
  void dispose() {
    _size.dispose();
    _controller.dispose();
    super.dispose();
  }

  /// Fades in after the panel has started to grow, later for later items.
  Widget _fadeIn(int order, Widget child) {
    final start = (0.25 + order * 0.06).clamp(0.0, 0.6);
    return FadeTransition(
      opacity: CurvedAnimation(
        parent: _controller,
        curve: Interval(start, start + 0.4),
      ),
      child: child,
    );
  }

  @override
  Widget build(BuildContext context) {
    final metrics = widget.metrics;
    final scheme = Theme.of(context).colorScheme;
    final rows = packRows(widget.members, widget.span, (_) => 1);
    final width = metrics.spanWidth(widget.span);
    // Exactly as tall as its rows of the outer grid, so expanding never makes
    // a row taller: the header's height comes out of the cards instead.
    final height = metrics.rowsHeight(rows.length);
    final inner = metrics.withCellHeight(
      metrics.cellHeight - ExpandedGroupPanel.headerHeight / rows.length,
    );
    final content = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _fadeIn(0, _header(context)),
        for (final (index, row) in rows.indexed) ...[
          if (index > 0) const SizedBox(height: GridMetrics.gap),
          GridRowView(
            cells: row,
            metrics: inner,
            cellBuilder: (item, _) => _fadeIn(
              widget.members.indexOf(item) + 1,
              widget.itemBuilder(item),
            ),
          ),
        ],
      ],
    );
    return AnimatedBuilder(
      animation: _size,
      // Laid out at full size throughout, and clipped to the growing box.
      child: OverflowBox(
        alignment: Alignment.topLeft,
        minWidth: width,
        maxWidth: width,
        minHeight: height,
        maxHeight: height,
        // Ink paints on the nearest Material: this one is inside the clip, so hovers shrink along.
        child: Material(type: MaterialType.transparency, child: content),
      ),
      builder: (context, child) => SizedBox(
        width: lerpDouble(metrics.cellWidth, width, _size.value)!,
        height: lerpDouble(metrics.cellHeight, height, _size.value)!,
        child: Stack(
          clipBehavior: Clip.none,
          children: [
            Positioned(
              left: -ExpandedGroupPanel._bleed,
              right: -ExpandedGroupPanel._bleed,
              top: -ExpandedGroupPanel._bleed,
              bottom: -ExpandedGroupPanel._bleed,
              child: AnimatedContainer(
                duration: Motion.short,
                decoration: BoxDecoration(
                  color: widget.drop == PanelDrop.add
                      ? scheme.primaryContainer.withValues(alpha: 0.5)
                      : scheme.secondaryContainer.withValues(alpha: 0.35),
                  borderRadius: Corners.window,
                  border: switch (widget.drop) {
                    PanelDrop.none => Border.all(color: scheme.outlineVariant),
                    PanelDrop.add => Border.all(
                      color: scheme.primary,
                      width: 2,
                    ),
                    PanelDrop.stay => Border.all(
                      color: scheme.primary.withValues(alpha: 0.5),
                      width: 2,
                    ),
                  },
                ),
              ),
            ),
            Positioned.fill(child: ClipRect(child: child)),
          ],
        ),
      ),
    );
  }

  // Both header buttons, so they line up.
  static final _buttonStyle = IconButton.styleFrom(
    visualDensity: VisualDensity.compact,
    padding: EdgeInsets.zero,
    minimumSize: const Size.square(32),
    fixedSize: const Size.square(32),
  );

  Widget _header(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final onColor = scheme.onSecondaryContainer;
    final members = widget.members;
    return Padding(
      padding: const EdgeInsets.only(bottom: GridMetrics.gap / 2),
      child: SizedBox(
        height: ExpandedGroupPanel.headerHeight - GridMetrics.gap / 2,
        child: InkWell(
          onTap: widget.onCollapse,
          borderRadius: Corners.control,
          child: Row(
            children: [
              const SizedBox(width: 6),
              Icon(Icons.folder_outlined, size: 18, color: onColor),
              const SizedBox(width: 8),
              // One Expanded for title and badge, so the buttons end at the right edge.
              Expanded(
                // While one of its own items is dragged, says how to take it out.
                child: widget.drop == PanelDrop.stay
                    ? Text(
                        'Drop outside to remove from group',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: Theme.of(context).textTheme.bodySmall
                            ?.copyWith(color: onColor),
                      )
                    : Row(
                        children: [
                          Flexible(
                            child: Text(
                              groupTitle(members),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: Theme.of(context).textTheme.titleSmall
                                  ?.copyWith(color: onColor),
                            ),
                          ),
                          const SizedBox(width: 8),
                          Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 7,
                              vertical: 1,
                            ),
                            decoration: BoxDecoration(
                              color: scheme.secondaryContainer,
                              borderRadius: Corners.part,
                            ),
                            child: Text(
                              '${members.length}',
                              style: Theme.of(context).textTheme.labelSmall
                                  ?.copyWith(color: onColor),
                            ),
                          ),
                        ],
                      ),
              ),
              GroupMenu(
                members: members,
                iconSize: 20,
                color: onColor,
                style: _buttonStyle,
              ),
              IconButton(
                icon: Icon(Icons.unfold_less, size: 20, color: onColor),
                style: _buttonStyle,
                tooltip: 'Collapse',
                onPressed: widget.onCollapse,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// The small buttons at the bottom of a card.
final cardActionStyle = IconButton.styleFrom(
  fixedSize: const Size.square(28),
  minimumSize: Size.zero,
  padding: EdgeInsets.zero,
  visualDensity: VisualDensity.standard,
  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
);

/// A finger needs a larger menu button than a mouse. Null for the default.
ButtonStyle? get cardMenuStyle => isDesktop ? cardActionStyle : null;

double get cardActionIconSize => isDesktop ? 16 : 18;

/// Pins, renames or deletes a group.
class GroupMenu extends StatelessWidget {
  final List<ItemView> members;

  /// [style] lets it match an icon button next to it.
  final double? iconSize;
  final Color? color;
  final ButtonStyle? style;

  /// Renames it in place. Without, a dialog asks for the name.
  final VoidCallback? onRename;

  const GroupMenu({
    super.key,
    required this.members,
    this.iconSize,
    this.color,
    this.style,
    this.onRename,
  });

  @override
  Widget build(BuildContext context) {
    return PopupMenuButton<VoidCallback>(
      icon: const Icon(Icons.more_vert),
      iconSize: iconSize,
      iconColor: color,
      padding: EdgeInsets.zero,
      style: style,
      tooltip: 'More',
      onSelected: (action) => action(),
      itemBuilder: (_) => _groupMenuItems(context, members, onRename: onRename),
    );
  }
}

/// The same menu where a group is right-clicked, at [position] on the screen.
Future<void> showGroupMenu(
  BuildContext context,
  List<ItemView> members,
  Offset position,
) => showActionMenu(context, position, _groupMenuItems(context, members));

/// The actions run on [context], as the menu's own is gone by then.
List<PopupMenuEntry<VoidCallback>> _groupMenuItems(
  BuildContext context,
  List<ItemView> members, {
  VoidCallback? onRename,
}) {
  final model = context.read<ItemsModel>();
  final groupId = members.first.groupId!;
  final pinned = model.pinnedGroups.contains(groupId);
  final wide = usesDesktopLayout(MediaQuery.sizeOf(context).width);
  return [
    // Pins only show in the sidebar.
    if (wide)
      actionMenuItem(
        icon: pinned ? Icons.push_pin : Icons.push_pin_outlined,
        label: pinned ? 'Unpin group' : 'Pin group',
        onSelected: () => model.togglePinnedGroup(groupId),
      ),
    actionMenuItem(
      icon: Icons.edit_outlined,
      label: 'Rename group',
      shortcut: wide ? 'E' : null,
      onSelected: onRename ?? () => promptGroupName(context, members),
    ),
    actionMenuItem(
      icon: Icons.delete_outline,
      label: 'Delete group',
      shortcut: wide ? 'Del' : null,
      color: Theme.of(context).colorScheme.error,
      onSelected: () => confirmRemoveGroup(context, groupId),
    ),
  ];
}

Future<void> promptGroupName(
  BuildContext context,
  List<ItemView> members,
) async {
  final name = await showTextPrompt(
    context,
    title: 'Rename group',
    confirmLabel: 'Rename',
    initial: members.first.groupName ?? '',
    hint: firstItemTitle(members),
    helper: 'Leave empty to use the first item',
  );
  if (name != null && context.mounted) {
    await renameGroup(context, members.first.groupId!, name);
  }
}

/// Renames a group, and says so if that fails.
Future<void> renameGroup(
  BuildContext context,
  String groupId,
  String name,
) async {
  try {
    await context.read<ItemsModel>().renameGroup(groupId, name);
  } catch (e) {
    if (context.mounted) {
      context.showSnack("Couldn't rename the group: ${describeError(e)}");
    }
  }
}

Future<void> confirmRemoveGroup(BuildContext context, String groupId) async {
  final service = context.read<ItemsModel>();
  final count = service.itemsInGroup(groupId).length;
  final confirmed = await confirm(
    context,
    title: 'Delete group?',
    content: 'All $count items in this group are deleted on every device.',
    confirmLabel: 'Delete all',
    destructive: true,
  );
  if (confirmed) await service.removeGroup(groupId);
}
