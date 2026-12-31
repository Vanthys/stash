import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/motion.dart';
import '../../core/services/stash_service.dart';
import 'card_cursor.dart';
import 'grid_layout.dart';
import 'grid_sections.dart';
import 'group_card.dart';
import 'item_card.dart';
import 'item_drag.dart';

class ItemGrid extends StatefulWidget {
  final List<ItemGroup> groups;
  final List<PendingItem> pending;
  final ItemQuery query;
  final bool stashEmpty;
  final bool filtering;

  /// The group [groups] are narrowed down to. Its items stand on their own.
  final String? openGroupId;

  /// Shows grouped items as cards of their own, naming their group.
  final bool flat;

  /// Opens a group as a page of its own. Null expands it in place instead.
  final ValueChanged<String>? onOpenGroup;

  const ItemGrid({
    super.key,
    required this.groups,
    required this.pending,
    required this.query,
    required this.stashEmpty,
    required this.filtering,
    this.openGroupId,
    this.flat = false,
    this.onOpenGroup,
  });

  @override
  State<ItemGrid> createState() => _ItemGridState();
}

class _ItemGridState extends State<ItemGrid> {
  bool get _standsAlone => widget.flat || widget.openGroupId != null;

  /// Expanded groups, by group id key. Not persisted.
  final Set<String> _expanded = {};

  /// A plain item's card: dragged, or dropped onto to make a group.
  Widget _plainItem(ItemView item) {
    final model = context.read<ItemsModel>();
    // Only found while flat: other grouped items are in their group's card.
    final groupId = model.groupOf(item);
    return CursorTarget(
      key: ValueKey(item.id),
      cursorKey: CursorCard.itemKey(item.id),
      child: ItemDropTarget(
        target: item,
        child: DraggableItem(
          item: item,
          child: ItemCard(
            item: item,
            groupName: groupId == null
                ? null
                : groupTitle(model.itemsInGroup(groupId)),
            // All of it, not just what the filter found.
            onOpenGroup: () =>
                model.setQuery(model.query.cleared().inGroup(groupId)),
          ),
        ),
      ),
    );
  }

  /// A card inside a group: dragged only, so nothing looks like it would make a group within the group.
  Widget _memberItem(ItemView item) => CursorTarget(
    key: ValueKey(item.id),
    cursorKey: CursorCard.itemKey(item.id),
    child: DraggableItem(
      item: item,
      child: ItemCard(item: item),
    ),
  );

  /// Expanded groups shrinking back into a card. They stay expanded until done.
  final Set<String> _collapsing = {};

  /// Groups whose card should fade in, having just collapsed.
  final Set<String> _justCollapsed = {};

  void _toggle(String groupId) {
    setState(() {
      if (!_expanded.contains(groupId)) {
        _expanded.add(groupId);
      } else if (!_collapsing.add(groupId)) {
        // Tapped again while collapsing: grow back.
        _collapsing.remove(groupId);
      }
    });
  }

  void _collapsed(String key) {
    if (!mounted || !_collapsing.contains(key)) return;
    setState(() {
      _collapsing.remove(key);
      _expanded.remove(key);
      _justCollapsed.add(key);
    });
    Future.delayed(Motion.medium, () => _justCollapsed.remove(key));
  }

  // Keyed by id: cards hold thumbnail state that must not move to another item on reorder.
  Widget _cell(Object entry, int span, GridMetrics metrics) => switch (entry) {
    final ItemView item =>
      widget.openGroupId == null ? _plainItem(item) : _memberItem(item),
    final PendingItem pending => _PendingItemCard(
      key: ObjectKey(pending),
      label: pending.label,
    ),
    CollapsedGroup<ItemView>(:final members) => CursorTarget(
      key: ValueKey('group:${members.first.groupId!}'),
      cursorKey: CursorCard.groupKey(members.first.groupId!),
      inset: GroupCard.topCardInset,
      child: ItemDropTarget(
        target: members.first,
        child: FadeIn(
          enabled: _justCollapsed.contains(members.first.groupId!),
          child: GroupCard(
            members: members,
            showsContents: widget.onOpenGroup != null,
            onOpen: () =>
                (widget.onOpenGroup ?? _toggle)(members.first.groupId!),
          ),
        ),
      ),
    ),
    ExpandedGroup<ItemView>(:final members) => GroupPanelDropTarget(
      key: ValueKey('expanded:${members.first.groupId!}'),
      member: members.first,
      builder: (drop) => ExpandedGroupPanel(
        members: members,
        metrics: metrics,
        span: span,
        itemBuilder: _memberItem,
        drop: drop,
        onCollapse: () => _toggle(members.first.groupId!),
        collapsing: _collapsing.contains(members.first.groupId!),
        onCollapsed: () => _collapsed(members.first.groupId!),
      ),
    ),
    _ => throw StateError('unexpected grid entry'),
  };

  static const _gridPadding = 12.0;

  /// An expanded group spans as many columns as it has items, up to a full row.
  static List<List<GridCell<Object>>> _pack(
    List<Object> entries,
    int columns,
  ) => packRows(
    entries,
    columns,
    (entry) => switch (entry) {
      ExpandedGroup(:final members) => members.length,
      _ => 1,
    },
  );

  /// Tells the keyboard's cursor where the cards are. Only where groups open
  /// as pages: an expanded one doesn't fit into rows.
  void _layOutCursor(Iterable<List<GridCell<Object>>> rows) {
    final cursor = context.read<CardCursor?>();
    if (cursor == null) return;
    cursor.layOut(
      [
        if (widget.onOpenGroup != null)
          for (final row in rows)
            if (_cursorCards(row) case final cards when cards.isNotEmpty) cards,
      ],
      groupId: widget.openGroupId,
      flat: widget.flat,
    );
  }

  static List<CursorCard> _cursorCards(List<GridCell<Object>> row) => [
    for (final (column, cell) in row.indexed)
      if (cell.entry case final ItemView item)
        CursorCard.item(item, column)
      else if (cell.entry case CollapsedGroup<ItemView>(:final members))
        CursorCard.group(members, column),
  ];

  Widget _rowsSliver(List<List<GridCell<Object>>> rows, GridMetrics metrics) {
    return SliverList.separated(
      itemCount: rows.length,
      separatorBuilder: (context, _) => const SizedBox(height: GridMetrics.gap),
      itemBuilder: (context, index) => GridRowView(
        cells: rows[index],
        metrics: metrics,
        sizesItself: (entry) => entry is ExpandedGroup,
        cellBuilder: (entry, span) => _cell(entry, span, metrics),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    if (widget.stashEmpty) {
      _layOutCursor(const []);
      return _EmptyState(
        child: Text(
          // Wide windows have a labelled button instead.
          'Nothing here yet. ${widget.onOpenGroup == null ? 'Tap +' : 'Click New'} '
          'to add a note, link, or files.',
          textAlign: TextAlign.center,
        ),
      );
    }
    final model = context.watch<ItemsModel>();
    final sections = arrangeSections(
      [
        for (final group in widget.groups)
          (group.key, group.label, group.items),
      ],
      groupOf: _standsAlone ? (_) => null : model.groupOf,
      membersOf: model.itemsInGroup,
      expanded: widget.onOpenGroup == null ? _expanded : const {},
      isMixed: widget.query.groupBy == GroupBy.kind
          ? (List<ItemView> members) =>
                members.any((m) => m.kind != members.first.kind)
          : null,
    );
    final grid = placePending(
      sections,
      widget.pending,
      widget.query,
      sectionOf: model.newItemSection,
    );
    if (grid.isEmpty && widget.filtering) {
      _layOutCursor(const []);
      final service = context.read<ItemsModel>();
      return _EmptyState(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Text('No matching items.', textAlign: TextAlign.center),
            const SizedBox(height: 8),
            TextButton(
              // Stays in the open group.
              onPressed: () => service.setQuery(
                service.query.cleared().inGroup(service.query.groupId),
              ),
              child: const Text('Clear filters'),
            ),
          ],
        ),
      );
    }
    final headerStyle = Theme.of(context).textTheme.titleSmall;
    // Rows are packed once per width. A SliverLayoutBuilder would repack
    // them, and rebuild every card on screen, on each frame of a scroll.
    final scroll = LayoutBuilder(
      builder: (context, box) {
        final metrics = GridMetrics(box.maxWidth - 2 * _gridPadding);
        final rows = [
          for (final group in grid) _pack(group.entries, metrics.columns),
        ];
        _layOutCursor(rows.expand((rows) => rows));
        return CustomScrollView(
          // Back from a group or a filter, the cards are where they were.
          key: PageStorageKey('cards:${widget.openGroupId}:${widget.flat}'),
          // So pull-to-refresh works with few items.
          physics: const AlwaysScrollableScrollPhysics(),
          slivers: [
            for (final (index, group) in grid.indexed) ...[
              if (group.label.isNotEmpty)
                SliverToBoxAdapter(
                  key: ValueKey('header:${group.key}'),
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(16, 16, 16, 0),
                    child: Text(
                      '${group.label} · ${group.itemCount}',
                      style: headerStyle,
                    ),
                  ),
                ),
              SliverPadding(
                key: ValueKey('grid:${group.key}'),
                padding: const EdgeInsets.all(_gridPadding),
                sliver: _rowsSliver(rows[index], metrics),
              ),
            ],
          ],
        );
      },
    );
    // Without group cards, there is no outside of them to drop on.
    return _standsAlone ? scroll : UngroupDropArea(child: scroll);
  }
}

/// Puts each pending item where its item will land, following the grouping
/// and sort done in core/search/src/index.rs. Hidden during a text search,
/// since its match can't be predicted.
class _PendingItemCard extends StatelessWidget {
  final String label;

  const _PendingItemCard({super.key, required this.label});

  @override
  Widget build(BuildContext context) {
    return Card(
      clipBehavior: Clip.antiAlias,
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Icon(Icons.insert_drive_file_outlined, size: 28),
            const SizedBox(height: 8),
            Expanded(
              child: Text(
                label,
                maxLines: 3,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(fontSize: 13),
              ),
            ),
            ClipRRect(
              borderRadius: BorderRadius.circular(2),
              child: const LinearProgressIndicator(minHeight: 3),
            ),
            const SizedBox(height: 4),
            Text('Preparing…', style: Theme.of(context).textTheme.bodySmall),
          ],
        ),
      ),
    );
  }
}

class _EmptyState extends StatelessWidget {
  final Widget child;

  const _EmptyState({required this.child});

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(
      builder: (context, constraints) => SingleChildScrollView(
        physics: const AlwaysScrollableScrollPhysics(),
        child: SizedBox(
          height: constraints.maxHeight,
          child: Center(
            child: Padding(padding: const EdgeInsets.all(24), child: child),
          ),
        ),
      ),
    );
  }
}
