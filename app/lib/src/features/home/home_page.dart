import 'dart:async';
import 'dart:io';

import 'package:desktop_drop/desktop_drop.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:mime/mime.dart';
import 'package:provider/provider.dart';

import '../../core/widgets/title_bar.dart';
import '../../core/motion.dart';
import '../../core/services/stash_service.dart';
import '../../core/services/tray_service.dart';
import '../compose/compose.dart';
import '../settings/settings_page.dart';
import 'grid_layout.dart';
import 'grid_sections.dart';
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
  StreamSubscription<TrayRequest>? _trayRequests;
  ItemsModel? _trayItems;

  @override
  void initState() {
    super.initState();
    if (TrayService.platformHasTray) {
      _trayRequests = context.read<TrayService>().requests.listen(
        _onTrayRequest,
      );
      _trayItems = context.read<ItemsModel>()..addListener(_updateTrayLatest);
      _updateTrayLatest();
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final notice = context.read<StashService>().takeNotice();
      if (notice != null && mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text(notice)));
      }
    });
  }

  @override
  void dispose() {
    unawaited(_trayRequests?.cancel());
    _trayItems?.removeListener(_updateTrayLatest);
    _searchFocus.dispose();
    super.dispose();
  }

  /// Previews what the tray's "Copy latest" would copy.
  void _updateTrayLatest() =>
      context.read<TrayService>().setLatest(_trayItems?.latestWithText?.text);

  Future<void> _onTrayRequest(TrayRequest request) async {
    switch (request) {
      case TrayRequest.newNote:
        if (!composeSheetOpen) await showComposeSheet(context);
      case TrayRequest.paste:
        await _composeFromClipboard();
      case TrayRequest.copyLatest:
        final latest = context.read<ItemsModel>().latestWithText;
        if (latest != null) {
          await Clipboard.setData(ClipboardData(text: latest.text));
        }
    }
  }

  /// Ctrl+V outside a text field, and the tray's Paste: compose, filled in
  /// with the clipboard's text.
  Future<void> _composeFromClipboard() async {
    if (composeSheetOpen) return;
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    if (!mounted) return;
    await showComposeSheet(context, text: data?.text ?? '');
  }

  /// Text fields keep Ctrl+V for themselves.
  bool get _editingText =>
      FocusManager.instance.primaryFocus?.context
          ?.findAncestorWidgetOfExactType<EditableText>() !=
      null;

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
    final removed = context.select<StashService, bool>(
      (s) => s.removedFromGroup,
    );
    final syncError = context.select<SyncModel, String?>((s) => s.syncError);
    final lanSyncOn = context.select<SyncModel, bool>((s) => s.lanSyncOn);
    final syncing = context.select<SyncModel, bool>((s) => s.syncing);
    final hasItems = items.items.isNotEmpty;
    return PopScope(
      canPop: !_searching,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _closeSearch();
      },
      child: Shortcuts(
        shortcuts: const {
          SingleActivator(LogicalKeyboardKey.keyV, control: true):
              _PasteIntent(),
          SingleActivator(LogicalKeyboardKey.keyV, meta: true): _PasteIntent(),
        },
        child: Actions(
          actions: {
            _PasteIntent: _PasteAction(
              isEditingText: () => _editingText,
              onPaste: _composeFromClipboard,
            ),
          },
          child: CallbackShortcuts(
            bindings: {
              const SingleActivator(LogicalKeyboardKey.keyF, control: true):
                  _openSearch,
              const SingleActivator(LogicalKeyboardKey.keyF, meta: true):
                  _openSearch,
            },
            child: Focus(
              autofocus: true,
              child: Scaffold(
                appBar: _searching
                    ? _searchAppBar()
                    : _defaultAppBar(context, syncing, hasItems),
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
                    // Without a relay, syncing on the network is a full setup.
                    else if (!hasRelay && !lanSyncOn)
                      _StatusBanner(
                        icon: Icons.cloud_off_outlined,
                        text: 'No relay and network sync is off — items stay on this device.',
                        actionLabel: 'Set up relay',
                        onAction: () => Navigator.of(context).push(
                          MaterialPageRoute(
                            builder: (_) =>
                                const SettingsPage(focusRelay: true),
                          ),
                        ),
                      )
                    else if (syncError != null)
                      _StatusBanner(
                        icon: Icons.sync_problem_outlined,
                        text: 'Background sync is failing: $syncError',
                        actionLabel: 'Relay settings',
                        isError: true,
                        onAction: () => Navigator.of(context).push(
                          MaterialPageRoute(
                            builder: (_) =>
                                const SettingsPage(focusRelay: true),
                          ),
                        ),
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
        ),
      ),
    );
  }

  StashAppBar _defaultAppBar(
    BuildContext context,
    bool syncing,
    bool hasItems,
  ) {
    return StashAppBar(
      title: const Text('Stash'),
      actions: [
        if (hasItems) ...[
          IconButton(
            tooltip: 'Search',
            icon: const Icon(Icons.search),
            onPressed: _openSearch,
          ),
          const ViewMenu(),
        ],
        IconButton(
          tooltip: 'Sync now',
          icon: syncing
              ? const SizedBox(
                  width: 20,
                  height: 20,
                  child: CircularProgressIndicator(strokeWidth: 2),
                )
              : const Icon(Icons.sync),
          onPressed: syncing ? null : () => _syncNow(context),
        ),
        IconButton(
          tooltip: 'Settings',
          icon: const Icon(Icons.settings_outlined),
          onPressed: () => Navigator.of(context)
              .push(MaterialPageRoute(builder: (_) => const SettingsPage())),
        ),
      ],
    );
  }

  StashAppBar _searchAppBar() {
    final service = context.read<ItemsModel>();
    return StashAppBar(
      leading: IconButton(
        tooltip: 'Close search',
        icon: const Icon(Icons.arrow_back),
        onPressed: _closeSearch,
      ),
      title: SearchField(focusNode: _searchFocus, onClose: _closeSearch),
      dragByTitle: false,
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
        content: const Text(
          'Deletes all local data. Items stay on the devices still in the stash.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          TextButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Reset'),
          ),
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
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text('Sync failed: ${e.message}')));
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
    final background = isError
        ? scheme.errorContainer
        : scheme.secondaryContainer;
    final foreground = isError
        ? scheme.onErrorContainer
        : scheme.onSecondaryContainer;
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

  bool get _supportsDrop =>
      !kIsWeb && (Platform.isWindows || Platform.isLinux || Platform.isMacOS);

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
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('Failed to add the dropped files: $e')),
        );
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
                  color: Theme.of(context).colorScheme.primary
                      .withValues(alpha: 0.08),
                  child: Center(
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        color: Theme.of(context).colorScheme.surface,
                        borderRadius: BorderRadius.circular(12),
                        border: Border.all(
                          color: Theme.of(context).colorScheme.primary,
                          width: 2,
                        ),
                      ),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 24,
                          vertical: 16,
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              Icons.upload_file,
                              color: Theme.of(context).colorScheme.primary,
                            ),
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

  /// A plain item's card: dragged, or dropped onto to make a group.
  Widget _plainItem(ItemView item) => ItemDropTarget(
    key: ValueKey(item.id),
    target: item,
    child: DraggableItem(
      item: item,
      child: ItemCard(item: item),
    ),
  );

  /// A card inside a group's panel: dragged only. The panel takes the drops,
  /// so nothing looks like it would make a group within the group.
  Widget _memberItem(ItemView item) => DraggableItem(
    key: ValueKey(item.id),
    item: item,
    child: ItemCard(item: item),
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
    final ItemView item => _plainItem(item),
    final PendingItem pending => _PendingItemCard(
      key: ObjectKey(pending),
      label: pending.label,
    ),
    CollapsedGroup<ItemView>(:final members) => ItemDropTarget(
      key: ValueKey('group:${members.first.groupId!}'),
      target: members.first,
      child: FadeIn(
        enabled: _justCollapsed.contains(members.first.groupId!),
        child: GroupCard(
          members: members,
          onExpand: () => _toggle(members.first.groupId!),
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

  @override
  Widget build(BuildContext context) {
    if (widget.stashEmpty) {
      return const _EmptyState(
        child: Text(
          'Nothing here yet. Tap + to add a note, link, or files.',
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
      groupOf: model.groupOf,
      membersOf: model.itemsInGroup,
      expanded: _expanded,
    );
    final grid = placePending(
      sections,
      widget.pending,
      widget.query,
      sectionOf: model.newItemSection,
    );
    if (grid.isEmpty && widget.filtering) {
      final service = context.read<ItemsModel>();
      return _EmptyState(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Text('No matching items.', textAlign: TextAlign.center),
            const SizedBox(height: 8),
            TextButton(
              onPressed: () => service.setQuery(service.query.cleared()),
              child: const Text('Clear filters'),
            ),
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
                child: Text(
                  '${group.label} · ${group.itemCount}',
                  style: headerStyle,
                ),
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
                    ExpandedGroup(:final members) => members.length,
                    _ => 1,
                  },
                );
                return SliverList.separated(
                  itemCount: rows.length,
                  separatorBuilder: (context, _) =>
                      const SizedBox(height: GridMetrics.gap),
                  itemBuilder: (context, index) => GridRowView(
                    cells: rows[index],
                    metrics: metrics,
                    sizesItself: (entry) => entry is ExpandedGroup,
                    cellBuilder: (entry, span) => _cell(entry, span, metrics),
                  ),
                );
              },
            ),
          ),
        ],
      ],
    );
    return UngroupDropArea(child: scroll);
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
            const Icon(Icons.attach_file, size: 28),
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

class _PasteIntent extends Intent {
  const _PasteIntent();
}

/// Disabled while a text field has focus, so the key reaches the field.
class _PasteAction extends Action<_PasteIntent> {
  _PasteAction({required this.isEditingText, required this.onPaste});

  final bool Function() isEditingText;
  final Future<void> Function() onPaste;

  @override
  bool isEnabled(_PasteIntent intent) => !isEditingText();

  @override
  Object? invoke(_PasteIntent intent) => onPaste();
}
