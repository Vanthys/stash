import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../rust/api.dart';
import '../compose/compose.dart';
import '../settings/settings_page.dart';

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
      body: RefreshIndicator(onRefresh: () => _syncNow(context), child: _ItemGrid(items: service.items)),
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
      itemBuilder: (context, index) => _ItemCard(item: items[index]),
    );
  }
}

class _ItemCard extends StatelessWidget {
  final ItemView item;

  const _ItemCard({required this.item});

  IconData get _icon {
    if (item.hasAttachment) return Icons.attach_file;
    if (item.contentType == 'text/uri-list') return Icons.link;
    return Icons.notes;
  }

  String get _preview {
    if (item.hasAttachment) return item.contentType; // file name, per item_add_attachment's convention
    if (item.inlinePayload.isEmpty) return '';
    return String.fromCharCodes(item.inlinePayload);
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    return Card(
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onLongPress: () => _confirmRemove(context, service),
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(_icon, size: 28),
              const SizedBox(height: 8),
              Expanded(
                child: Text(_preview, maxLines: 6, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 13)),
              ),
              Align(
                alignment: Alignment.bottomRight,
                child: IconButton(
                  visualDensity: VisualDensity.compact,
                  icon: const Icon(Icons.delete_outline, size: 18),
                  onPressed: () => _confirmRemove(context, service),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _confirmRemove(BuildContext context, StashService service) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Remove item?'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          TextButton(onPressed: () => Navigator.pop(context, true), child: const Text('Remove')),
        ],
      ),
    );
    if (confirmed == true) {
      await service.removeItem(item.id);
    }
  }
}
