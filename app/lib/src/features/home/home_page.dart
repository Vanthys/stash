import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:desktop_drop/desktop_drop.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:mime/mime.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../rust/api.dart';
import '../compose/compose.dart';
import '../settings/settings_page.dart';
import 'item_card.dart';
import 'item_search_bar.dart';

class HomePage extends StatefulWidget {
  const HomePage({super.key});

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  /// Search lives behind an app-bar icon (or Ctrl/Cmd+F) and takes over the
  /// title while open. Closing it clears the filters too, so a closed bar
  /// never hides items.
  bool _searching = false;
  final _searchFocus = FocusNode();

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
    final service = context.read<StashService>();
    setState(() => _searching = false);
    service.setQuery(service.query.cleared());
  }

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    final notice = service.takeNotice();
    if (notice != null) {
      final messenger = ScaffoldMessenger.of(context);
      WidgetsBinding.instance.addPostFrameCallback((_) => messenger.showSnackBar(SnackBar(content: Text(notice))));
    }
    final hasItems = service.items.isNotEmpty;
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
            appBar: _searching ? _searchAppBar() : _defaultAppBar(context, service, hasItems),
            body: Column(
              children: [
                if (!service.hasRelay)
                  _StatusBanner(
                    icon: Icons.cloud_off_outlined,
                    text: 'No relay configured — items stay on this device and nothing syncs.',
                    actionLabel: 'Set up relay',
                    onAction: () => Navigator.of(context)
                        .push(MaterialPageRoute(builder: (_) => const SettingsPage(focusRelay: true))),
                  )
                else if (service.syncError != null)
                  _StatusBanner(
                    icon: Icons.sync_problem_outlined,
                    text: 'Background sync is failing: ${service.syncError}',
                    actionLabel: 'Relay settings',
                    isError: true,
                    onAction: () => Navigator.of(context)
                        .push(MaterialPageRoute(builder: (_) => const SettingsPage(focusRelay: true))),
                  ),
                Expanded(
                  child: RefreshIndicator(
                    onRefresh: () => _syncNow(context),
                    child: _HomeDropTarget(
                      child: _ItemGrid(
                        groups: service.results,
                        stashEmpty: !hasItems,
                        filtering: service.isFiltering,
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

  AppBar _defaultAppBar(BuildContext context, StashService service, bool hasItems) {
    return AppBar(
      title: const Text('Stash'),
      actions: [
        if (hasItems) ...[
          IconButton(tooltip: 'Search', icon: const Icon(Icons.search), onPressed: _openSearch),
          const ViewMenu(),
        ],
        IconButton(
          tooltip: 'Sync now',
          icon: service.syncing
              ? const SizedBox(width: 20, height: 20, child: CircularProgressIndicator(strokeWidth: 2))
              : const Icon(Icons.sync),
          onPressed: service.syncing ? null : () => _syncNow(context),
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
    final service = context.read<StashService>();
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

  Future<void> _syncNow(BuildContext context) async {
    final service = context.read<StashService>();
    try {
      await service.syncNow();
    } on ApiError catch (e) {
      if (context.mounted) {
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Sync failed: ${e.message}')));
      }
    }
  }
}

/// A persistent, non-dismissable notice above the item grid for states where
/// sync can't work (no relay, relay rejecting this device) — these used to
/// fail silently, which made "nothing syncs" look like a mystery.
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

/// Wraps `child` with drag-and-drop file upload on desktop — dropping one or
/// more files anywhere on the grid adds each as a file item, the same way
/// the compose sheet's file picker does. A no-op passthrough on platforms
/// `desktop_drop` doesn't support (dropping a file onto a window isn't a
/// touchscreen concept, and this app doesn't target web).
class _HomeDropTarget extends StatefulWidget {
  final Widget child;

  const _HomeDropTarget({required this.child});

  @override
  State<_HomeDropTarget> createState() => _HomeDropTargetState();
}

class _HomeDropTargetState extends State<_HomeDropTarget> {
  bool _dragging = false;

  bool get _supportsDrop => !kIsWeb && (Platform.isWindows || Platform.isLinux || Platform.isMacOS);

  Future<void> _handleDrop(DropDoneDetails details) async {
    final service = context.read<StashService>();
    for (final file in details.files) {
      try {
        await service.addFileItem(
          mimeType: lookupMimeType(file.name) ?? 'application/octet-stream',
          fileName: file.name,
          bytes: await file.readAsBytes(),
        );
      } catch (e) {
        if (mounted) {
          ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Failed to add ${file.name}: $e')));
        }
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

class _ItemGrid extends StatelessWidget {
  final List<ItemGroup> groups;
  final bool stashEmpty;
  final bool filtering;

  const _ItemGrid({required this.groups, required this.stashEmpty, required this.filtering});

  static const _gridDelegate = SliverGridDelegateWithMaxCrossAxisExtent(
    maxCrossAxisExtent: 220,
    mainAxisSpacing: 12,
    crossAxisSpacing: 12,
    childAspectRatio: 0.85,
  );

  @override
  Widget build(BuildContext context) {
    if (stashEmpty) {
      return const _EmptyState(child: Text('Nothing here yet. Tap + to add a note, link, or file.', textAlign: TextAlign.center));
    }
    if (groups.isEmpty && filtering) {
      final service = context.read<StashService>();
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
    return CustomScrollView(
      // Always scrollable so pull-to-refresh works even with few items.
      physics: const AlwaysScrollableScrollPhysics(),
      slivers: [
        for (final group in groups) ...[
          if (group.label.isNotEmpty)
            SliverToBoxAdapter(
              key: ValueKey('header:${group.key}'),
              child: Padding(
                padding: const EdgeInsets.fromLTRB(16, 16, 16, 0),
                child: Text('${group.label} · ${group.items.length}', style: headerStyle),
              ),
            ),
          SliverPadding(
            key: ValueKey('grid:${group.key}'),
            padding: const EdgeInsets.all(12),
            sliver: SliverGrid.builder(
              gridDelegate: _gridDelegate,
              itemCount: group.items.length,
              // Keyed by id (not index) — items get reordered (new/edited
              // ones jump to the front, and every query change reshuffles),
              // and each card carries its own fetched-thumbnail state that
              // must not get reused across a reorder.
              itemBuilder: (context, index) =>
                  ItemCard(key: ValueKey(base64Encode(group.items[index].id)), item: group.items[index]),
            ),
          ),
        ],
      ],
    );
  }
}

/// A centered message that still supports pull-to-refresh.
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
