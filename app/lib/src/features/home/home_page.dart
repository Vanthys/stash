import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:desktop_drop/desktop_drop.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:mime/mime.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../rust/api.dart';
import '../compose/compose.dart';
import '../settings/settings_page.dart';
import 'item_card.dart';

class HomePage extends StatelessWidget {
  const HomePage({super.key});

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    return Scaffold(
      appBar: AppBar(
        title: const Text('Stash'),
        actions: [
          IconButton(
            tooltip: 'Sync now',
            icon: service.syncing
                ? const SizedBox(
                    width: 20,
                    height: 20,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : const Icon(Icons.sync),
            onPressed: service.syncing ? null : () => _syncNow(context),
          ),
          IconButton(
            tooltip: 'Settings',
            icon: const Icon(Icons.settings_outlined),
            onPressed: () => Navigator.of(context).push(MaterialPageRoute(builder: (_) => const SettingsPage())),
          ),
        ],
      ),
      body: RefreshIndicator(
        onRefresh: () => _syncNow(context),
        child: _HomeDropTarget(child: _ItemGrid(items: service.items)),
      ),
      floatingActionButton: FloatingActionButton(
        onPressed: () => showComposeSheet(context),
        child: const Icon(Icons.add),
      ),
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
  final List<ItemView> items;

  const _ItemGrid({required this.items});

  @override
  Widget build(BuildContext context) {
    if (items.isEmpty) {
      return LayoutBuilder(
        builder: (context, constraints) => SingleChildScrollView(
          physics: const AlwaysScrollableScrollPhysics(),
          child: SizedBox(
            height: constraints.maxHeight,
            child: const Center(
              child: Padding(
                padding: EdgeInsets.all(24),
                child: Text('Nothing here yet. Tap + to add a note, link, or file.', textAlign: TextAlign.center),
              ),
            ),
          ),
        ),
      );
    }
    return GridView.builder(
      padding: const EdgeInsets.all(12),
      gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
        maxCrossAxisExtent: 220,
        mainAxisSpacing: 12,
        crossAxisSpacing: 12,
        childAspectRatio: 0.85,
      ),
      itemCount: items.length,
      // Keyed by id (not index) — items get reordered (new/edited ones jump
      // to the front, see `StashService._onEvent`), and each card carries
      // its own fetched-thumbnail state that must not get reused across a
      // reorder.
      itemBuilder: (context, index) => ItemCard(key: ValueKey(base64Encode(items[index].id)), item: items[index]),
    );
  }
}
