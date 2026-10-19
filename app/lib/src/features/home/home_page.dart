import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:desktop_drop/desktop_drop.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:mime/mime.dart';
import 'package:provider/provider.dart';

import '../../core/motion.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/item_ids.dart';
import '../../rust_api.dart';
import '../compose/compose.dart';
import '../settings/settings_page.dart';
import 'grid_layout.dart';
import 'group_card.dart';
import 'item_card.dart';
import 'item_drag.dart';
import 'item_search_bar.dart';

class HomePage extends StatefulWidget {
  const HomePage({super.key});

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  bool _searching = false;
  final _searchFocus = FocusNode();

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final notice = context.read<StashService>().takeNotice();
      if (notice != null && mounted) {
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(notice)));
      }
    });
  }

  @override
  void dispose() {
    _searchFocus.dispose();
    super.dispose();
  }

  void _openSearch() {
    if (_searching) {
      _searchFocus.requestFocus();
    } else {
      setState(() => _searching = true);
    }
  }

  void _closeSearch() {
    final service = context.read<ItemsModel>();
    setState(() => _searching = false);
    service.setQuery(service.query.cleared());
  }

  @override
  Widget build(BuildContext context) {
    final items = context.watch<ItemsModel>();
    // Single values, so a sync poll doesn't rebuild the grid.
    final hasRelay = context.select<StashService, bool>((s) => s.hasRelay);
    final removed = context.select<StashService, bool>((s) => s.removedFromGroup);
    final syncError = context.select<SyncModel, String?>((s) => s.syncError);
    final syncing = context.select<SyncModel, bool>((s) => s.syncing);
    final hasItems = items.items.isNotEmpty;
    return PopScope(
      canPop: !_searching,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _closeSearch();
      },
      child: CallbackShortcuts(
        bindings: {
          const SingleActivator(LogicalKeyboardKey.keyF, control: true): _openSearch,
          const SingleActivator(LogicalKeyboardKey.keyF, meta: true): _openSearch,
        },
        child: Focus(
          autofocus: true,
          child: Scaffold(
            appBar: _searching ? _searchAppBar() : _defaultAppBar(context, syncing, hasItems),
            body: Column(
              children: [
                if (removed)
                  _StatusBanner(
                    icon: Icons.person_off_outlined,
                    text:
                        'This device was removed from the stash and no longer syncs. '
                        'Reset it to start over or join again.',
                    actionLabel: 'Reset',
                    isError: true,
                    onAction: () => _confirmReset(context),
                  )
                else if (!hasRelay)
                  _StatusBanner(
                    icon: Icons.cloud_off_outlined,
                    text: 'No relay configured — items stay on this device and nothing syncs.',
                    actionLabel: 'Set up relay',
                    onAction: () =>
                        Navigator.of(context)
                            .push(MaterialPageRoute(builder: (_) => const SettingsPage(focusRelay: true))),
                  )
                else if (syncError != null)
                  _StatusBanner(
                    icon: Icons.sync_problem_outlined,
                    text: 'Background sync is failing: $syncError',
                    actionLabel: 'Relay settings',
                    isError: true,
                    onAction: () =>
                        Navigator.of(context)
                            .push(MaterialPageRoute(builder: (_) => const SettingsPage(focusRelay: true))),
                  ),
                Expanded(
                  child: RefreshIndicator(
                    onRefresh: () => _syncNow(context),
                    child: _HomeDropTarget(
                      child: _ItemGrid(
                        groups: items.results,
                        pending: items.pendingItems,
                        query: items.query,
                        stashEmpty: !hasItems && items.pendingItems.isEmpty,
                        filtering: items.isFiltering,
                      ),
                    ),
                  ),
                ),
              ],
            ),
            floatingActionButton: FloatingActionButton(
              onPressed: () => showComposeSheet(context),
              child: const Icon(Icons.add),
            ),
          ),
        ),
      ),
    );
  }

  AppBar _defaultAppBar(BuildContext context, bool syncing, bool hasItems) {
    return AppBar(
      title: const Text('Stash'),
      actions: [
        if (hasItems) ...[
          IconButton(tooltip: 'Search', icon: const Icon(Icons.search), onPressed: _openSearch),
          const ViewMenu(),
        ],
        IconButton(
          tooltip: 'Sync now',
          icon: syncing
              ? const SizedBox(width: 20, height: 20, child: CircularProgressIndicator(strokeWidth: 2))
              : const Icon(Icons.sync),
          onPressed: syncing ? null : () => _syncNow(context),
        ),
        IconButton(
          tooltip: 'Settings',
          icon: const Icon(Icons.settings_outlined),
          onPressed: () => Navigator.of(context).push(MaterialPageRoute(builder: (_) => const SettingsPage())),
        ),
      ],
    );
  }

  AppBar _searchAppBar() {
    final service = context.read<ItemsModel>();
    return AppBar(
      leading: IconButton(tooltip: 'Close search', icon: const Icon(Icons.arrow_back), onPressed: _closeSearch),
      title: SearchField(focusNode: _searchFocus, onClose: _closeSearch),
      actions: [
        if (service.query.text.isNotEmpty)
          IconButton(
            tooltip: 'Clear search',
            icon: const Icon(Icons.close),
            onPressed: () {
              service.setQuery(service.query.copyWith(text: ''));
              _searchFocus.requestFocus();
            },
          ),
        const ViewMenu(),
      ],
      bottom: const SearchFilterChips(),
    );
  }

  Future<void> _confirmReset(BuildContext context) async {
    final stash = context.read<StashService>();
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Reset this device?'),
        content: const Text('Deletes all local data. Items stay on the devices still in the stash.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          TextButton(onPressed: () => Navigator.pop(context, true), child: const Text('Reset')),
        ],
      ),
    );
    if (confirmed == true) await stash.resetLocalData();
  }

  Future<void> _syncNow(BuildContext context) async {
    final service = context.read<SyncModel>();
    try {
      await service.syncNow();
    } on ApiError catch (e) {
      if (context.mounted) {
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Sync failed: ${e.message}')));
      }
    }
  }
}

class _StatusBanner extends StatelessWidget {
  final IconData icon;
  final String text;
  final String actionLabel;
  final VoidCallback onAction;
  final bool isError;

  const _StatusBanner({
    required this.icon,
    required this.text,
    required this.actionLabel,
    required this.onAction,
    this.isError = false,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final background = isError ? scheme.errorContainer : scheme.secondaryContainer;
    final foreground = isError ? scheme.onErrorContainer : scheme.onSecondaryContainer;
    return Material(
      color: background,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 8, 8, 8),
        child: Row(
          children: [
            Icon(icon, color: foreground, size: 20),
            const SizedBox(width: 12),
            Expanded(
              child: Text(text, style: TextStyle(color: foreground)),
            ),
            TextButton(
              onPressed: onAction,
              style: TextButton.styleFrom(foregroundColor: foreground),
              child: Text(actionLabel),
            ),
          ],
        ),
      ),
    );
  }
}

class _HomeDropTarget extends StatefulWidget {
  final Widget child;

  const _HomeDropTarget({required this.child});

  @override
  State<_HomeDropTarget> createState() => _HomeDropTargetState();
}

class _HomeDropTargetState extends State<_HomeDropTarget> {
  bool _dragging = false;

  bool get _supportsDrop => !kIsWeb && (Platform.isWindows || Platform.isLinux || Platform.isMacOS);

  /// Everything dropped at once becomes one item.
  Future<void> _handleDrop(DropDoneDetails details) async {
    if (details.files.isEmpty) return;
    final service = context.read<ItemsModel>();
    try {
      await service.addItem(
        files: [
          for (final file in details.files)
            NewAttachment(
              name: file.name,
              mimeType: lookupMimeType(file.name) ?? 'application/octet-stream',
              readBytes: file.readAsBytes,
              path: file.path,
            ),
        ],
      );
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Failed to add the dropped files: $e')));
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    if (!_supportsDrop) return widget.child;
    return DropTarget(
      onDragEntered: (_) => setState(() => _dragging = true),
      onDragExited: (_) => setState(() => _dragging = false),
      onDragDone: (details) {
        setState(() => _dragging = false);
        unawaited(_handleDrop(details));
      },
      child: Stack(
        children: [
          widget.child,
          if (_dragging)
            Positioned.fill(
              child: IgnorePointer(
                child: ColoredBox(
                  color: Theme.of(context).colorScheme.primary.withValues(alpha: 0.08),
                  child: Center(
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        color: Theme.of(context).colorScheme.surface,
                        borderRadius: BorderRadius.circular(12),
                        border: Border.all(color: Theme.of(context).colorScheme.primary, width: 2),
                      ),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 16),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(Icons.upload_file, color: Theme.of(context).colorScheme.primary),
                            const SizedBox(width: 12),
                            const Text('Drop to add to stash'),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _ItemGrid extends StatefulWidget {
  final List<ItemGroup> groups;
  final List<PendingItem> pending;
  final ItemQuery query;
  final bool stashEmpty;
  final bool filtering;

  const _ItemGrid({
    required this.groups,
    required this.pending,
    required this.query,
    required this.stashEmpty,
    required this.filtering,
  });

  @override
  State<_ItemGrid> createState() => _ItemGridState();
}

class _ItemGridState extends State<_ItemGrid> {
  /// Expanded groups, by group id key. Not persisted.
  final Set<String> _expanded = {};

  /// The item being dragged, if any.
  ItemView? _dragging;

  void _startDrag(ItemView item) => setState(() => _dragging = item);

  void _endDrag() => setState(() => _dragging = null);

  /// A card that can be dragged, and dropped onto to group.
  Widget _draggable(ItemView item, Widget card) => ItemDropTarget(
    key: ValueKey(base64Encode(item.id)),
    target: item,
    child: DraggableItem(item: item, onDragStarted: () => _startDrag(item), onDragEnded: _endDrag, child: card),
  );

  /// Expanded groups shrinking back into a card. They stay expanded until done.
  final Set<String> _collapsing = {};

  /// Groups whose card should fade in, having just collapsed.
  final Set<String> _justCollapsed = {};

  void _toggle(Uint8List groupId) {
    final key = idKey(groupId);
    setState(() {
      if (!_expanded.contains(key)) {
        _expanded.add(key);
      } else if (!_collapsing.add(key)) {
        // Tapped again while collapsing: grow back.
        _collapsing.remove(key);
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
    final ItemView item => _draggable(item, ItemCard(item: item)),
    final PendingItem pending => _PendingItemCard(key: ObjectKey(pending), label: pending.label),
    _CollapsedGroup(:final members) => ItemDropTarget(
      key: ValueKey('group:${idKey(members.first.groupId!)}'),
      target: members.first,
      child: FadeIn(
        enabled: _justCollapsed.contains(idKey(members.first.groupId!)),
        child: GroupCard(members: members, onExpand: () => _toggle(members.first.groupId!)),
      ),
    ),
    _ExpandedGroup(:final members) => ItemDropTarget(
      key: ValueKey('expanded:${idKey(members.first.groupId!)}'),
      target: members.first,
      child: ExpandedGroupPanel(
        members: members,
        metrics: metrics,
        span: span,
        itemBuilder: (item) => _draggable(item, ItemCard(item: item)),
        onCollapse: () => _toggle(members.first.groupId!),
        collapsing: _collapsing.contains(idKey(members.first.groupId!)),
        onCollapsed: () => _collapsed(idKey(members.first.groupId!)),
      ),
    ),
    _ => throw StateError('unexpected grid entry'),
  };

  @override
  Widget build(BuildContext context) {
    if (widget.stashEmpty) {
      return const _EmptyState(
        child: Text('Nothing here yet. Tap + to add a note, link, or files.', textAlign: TextAlign.center),
      );
    }
    final grid = _placePending(_collapseGroups(widget.groups, _expanded), widget.pending, widget.query);
    if (grid.isEmpty && widget.filtering) {
      final service = context.read<ItemsModel>();
      return _EmptyState(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Text('No matching items.', textAlign: TextAlign.center),
            const SizedBox(height: 8),
            TextButton(onPressed: () => service.setQuery(service.query.cleared()), child: const Text('Clear filters')),
          ],
        ),
      );
    }
    final headerStyle = Theme.of(context).textTheme.titleSmall;
    final scroll = CustomScrollView(
      // So pull-to-refresh works with few items.
      physics: const AlwaysScrollableScrollPhysics(),
      slivers: [
        for (final group in grid) ...[
          if (group.label.isNotEmpty)
            SliverToBoxAdapter(
              key: ValueKey('header:${group.key}'),
              child: Padding(
                padding: const EdgeInsets.fromLTRB(16, 16, 16, 0),
                child: Text('${group.label} · ${group.itemCount}', style: headerStyle),
              ),
            ),
          SliverPadding(
            key: ValueKey('grid:${group.key}'),
            padding: const EdgeInsets.all(12),
            sliver: SliverLayoutBuilder(
              builder: (context, constraints) {
                final metrics = GridMetrics(constraints.crossAxisExtent);
                // An expanded group spans as many columns as it has items, up to a full row.
                final rows = packRows(
                  group.entries,
                  metrics.columns,
                  (entry) => switch (entry) {
                    _ExpandedGroup(:final members) => members.length,
                    _ => 1,
                  },
                );
                return SliverList.separated(
                  itemCount: rows.length,
                  separatorBuilder: (context, _) => const SizedBox(height: GridMetrics.gap),
                  itemBuilder: (context, index) => GridRowView(
                    cells: rows[index],
                    metrics: metrics,
                    sizesItself: (entry) => entry is _ExpandedGroup,
                    cellBuilder: (entry, span) => _cell(entry, span, metrics),
                  ),
                );
              },
            ),
          ),
        ],
      ],
    );
    return Stack(
      children: [
        scroll,
        if (_dragging?.groupId != null) const Positioned(left: 0, right: 0, bottom: 0, child: UngroupDropZone()),
      ],
    );
  }
}

/// A section of grid entries: [ItemView]s, [PendingItem]s, and groups.
class _GridGroup {
  _GridGroup(this.key, this.label, this.entries);

  final String key;
  final String label;
  final List<Object> entries;

  int get itemCount => entries.fold(
    0,
    (sum, entry) =>
        sum +
        switch (entry) {
          _CollapsedGroup(:final members) => members.length,
          _ExpandedGroup(:final members) => members.length,
          _ => 1,
        },
  );
}

/// Several items of one group, shown as one card.
class _CollapsedGroup {
  _CollapsedGroup(this.members);

  /// Oldest first.
  final List<ItemView> members;
}

/// Several items of one group, expanded into a panel.
class _ExpandedGroup {
  _ExpandedGroup(this.members);

  /// Oldest first.
  final List<ItemView> members;
}

/// Within each section, the items of a group collapse into one card where
/// the first of them would be. Expanded groups become a panel with their
/// items oldest first. A lone member shows as a plain item.
List<_GridGroup> _collapseGroups(List<ItemGroup> groups, Set<String> expanded) {
  return [
    for (final group in groups)
      _GridGroup(group.key, group.label, () {
        final byGroup = <String, List<ItemView>>{};
        for (final item in group.items) {
          final groupId = item.groupId;
          if (groupId != null) byGroup.putIfAbsent(idKey(groupId), () => []).add(item);
        }
        for (final members in byGroup.values) {
          members.sort((a, b) => a.createdAtMs.compareTo(b.createdAtMs));
        }
        final entries = <Object>[];
        final placed = <String>{};
        for (final item in group.items) {
          final key = item.groupId == null ? null : idKey(item.groupId!);
          final members = key == null ? null : byGroup[key]!;
          if (key == null || members!.length < 2) {
            entries.add(item);
          } else if (placed.add(key)) {
            if (expanded.contains(key)) {
              entries.add(_ExpandedGroup(members));
            } else {
              entries.add(_CollapsedGroup(members));
            }
          }
        }
        return entries;
      }()),
  ];
}

/// Puts each pending item where its item will land, following the grouping
/// and sort done in core/search/src/index.rs. Hidden during a text search,
/// since its match can't be predicted.
List<_GridGroup> _placePending(List<_GridGroup> grid, List<PendingItem> pending, ItemQuery query) {
  if (query.text.trim().isNotEmpty) return grid;
  final oldestFirst = query.sort == SortOrder.createdAsc;
  // Oldest first, so the newest one ends up at the far end.
  for (final item in pending.reversed) {
    if (query.kinds.isNotEmpty && !query.kinds.contains(item.kind)) continue;
    final (key, label) = switch (query.groupBy) {
      GroupBy.none => ('all', ''),
      GroupBy.kind => ('kind:${item.kind.name}', kindLabel(item.kind)),
      GroupBy.date => ('date:today', 'Today'),
    };
    var group = grid.where((g) => g.key == key).firstOrNull;
    if (group == null) {
      group = _GridGroup(key, label, []);
      // Kind groups have a fixed order. Today comes first, or last when oldest first.
      final index = switch (query.groupBy) {
        GroupBy.kind => grid.indexWhere(
          (g) => ItemKind.values.indexWhere((k) => 'kind:${k.name}' == g.key) > item.kind.index,
        ),
        _ => oldestFirst ? -1 : 0,
      };
      grid.insert(index < 0 ? grid.length : index, group);
    }
    oldestFirst ? group.entries.add(item) : group.entries.insert(0, item);
  }
  return grid;
}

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
            const Icon(Icons.attach_file, size: 28),
            const SizedBox(height: 8),
            Expanded(
              child: Text(label, maxLines: 3, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 13)),
            ),
            ClipRRect(borderRadius: BorderRadius.circular(2), child: const LinearProgressIndicator(minHeight: 3)),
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
