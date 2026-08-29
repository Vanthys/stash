import 'dart:convert';

import 'package:flutter/material.dart';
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
      // Keyed by id (not index) — items get reordered (new/edited ones jump
      // to the front, see `StashService._onEvent`), and each card carries
      // its own fetched-thumbnail state that must not get reused across a
      // reorder.
      itemBuilder: (context, index) => ItemCard(key: ValueKey(base64Encode(items[index].id)), item: items[index]),
    );
  }
}
