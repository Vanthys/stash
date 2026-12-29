import 'dart:ui' show PointerDeviceKind;

// These only edit `StashService.query`; matching, sorting and grouping happen in Rust.
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../core/ui/item_kind.dart';

class SearchField extends StatefulWidget {
  final FocusNode focusNode;
  final VoidCallback onClose;

  /// Goes from the search to what it found.
  final VoidCallback? onLeave;

  /// In a bar that is always there: waits for focus, and leaves the
  /// background to the bar.
  final bool inBar;

  const SearchField({
    super.key,
    required this.focusNode,
    required this.onClose,
    this.onLeave,
    this.inBar = false,
  });

  @override
  State<SearchField> createState() => _SearchFieldState();
}

class _SearchFieldState extends State<SearchField> {
  final _controller = TextEditingController();
  late final ItemsModel _service;

  @override
  void initState() {
    super.initState();
    _service = context.read<ItemsModel>();
    _controller.text = _service.query.text;
    _service.addListener(_followQuery);
  }

  @override
  void dispose() {
    _service.removeListener(_followQuery);
    _controller.dispose();
    super.dispose();
  }

  /// Syncs external query changes. Typing doesn't trip this because `setQuery` stores the text before notifying.
  void _followQuery() {
    if (_controller.text != _service.query.text) {
      _controller.text = _service.query.text;
    }
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<ItemsModel>();
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.escape): widget.onClose,
        const SingleActivator(LogicalKeyboardKey.arrowDown): ?widget.onLeave,
      },
      child: TextField(
        controller: _controller,
        focusNode: widget.focusNode,
        autofocus: !widget.inBar,
        textInputAction: TextInputAction.search,
        onEditingComplete: widget.onLeave,
        decoration: InputDecoration(
          hintText: 'Search notes, links and files',
          border: InputBorder.none,
          filled: widget.inBar ? false : null,
          isCollapsed: widget.inBar,
        ),
        onChanged: (text) => service.setQuery(
          service.query.copyWith(text: text),
          debounce: true,
        ),
      ),
    );
  }
}

/// A chip for each of [kinds], and one for what isn't synced. Any of them can
/// be on together.
List<Widget> _filterChips(
  ItemsModel model,
  Iterable<ItemKind> kinds, {
  required bool unsynced,
  Color? color,
}) {
  final query = model.query;
  return [
    for (final kind in kinds)
      Padding(
        padding: const EdgeInsets.only(right: 8),
        child: FilterChip(
          label: Text(kind.label),
          selected: query.kinds.contains(kind),
          backgroundColor: color,
          // The query as it is then, for two clicks before the next frame.
          onSelected: (on) => model.setQuery(
            model.query.copyWith(
              kinds: [
                for (final other in model.query.kinds)
                  if (other != kind) other,
                if (on) kind,
              ],
            ),
          ),
        ),
      ),
    if (unsynced)
      FilterChip(
        avatar: const Icon(Icons.cloud_upload_outlined, size: 18),
        label: const Text('Not synced'),
        selected: query.unsyncedOnly,
        backgroundColor: color,
        onSelected: (on) =>
            model.setQuery(model.query.copyWith(unsyncedOnly: on)),
      ),
  ];
}

/// The filters that make a difference to all items, or to the open group.
class PlaceFilterChips extends StatelessWidget {
  const PlaceFilterChips({super.key});

  /// Whether a filter by [kind] shows [item], as in core/search/src/kind.rs.
  static bool _isOfKind(ItemView item, ItemKind kind) =>
      item.kind == kind || item.attachments.any((a) => a.kind == kind);

  @override
  Widget build(BuildContext context) {
    final model = context.watch<ItemsModel>();
    final query = model.query;
    final groupId = query.groupId;
    final items = groupId == null ? model.items : model.itemsInGroup(groupId);
    final kinds = [
      for (final kind in ItemKind.values)
        if (query.kinds.contains(kind) ||
            items.any((item) => _isOfKind(item, kind)))
          kind,
    ];
    final filtering = query.kinds.isNotEmpty || query.unsyncedOnly;
    return SizedBox(
      height: 40,
      child: ScrollConfiguration(
        // A mouse has no other way to scroll sideways.
        behavior: ScrollConfiguration.of(context).copyWith(
          dragDevices: PointerDeviceKind.values.toSet(),
          scrollbars: false,
        ),
        child: ListView(
          scrollDirection: Axis.horizontal,
          children: [
            ..._filterChips(
              model,
              // With one kind of item, there's nothing to tell apart.
              kinds.length > 1 || query.kinds.isNotEmpty ? kinds : const [],
              color: Theme.of(context).colorScheme.surfaceContainerHigh,
              unsynced: query.unsyncedOnly || items.any((item) => !item.synced),
            ),
            if (filtering)
              IconButton(
                tooltip: 'Clear filters',
                icon: const Icon(Icons.close, size: 18),
                onPressed: () => model.setQuery(
                  query.copyWith(kinds: const [], unsyncedOnly: false),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class SearchFilterChips extends StatelessWidget implements PreferredSizeWidget {
  const SearchFilterChips({super.key});

  @override
  Size get preferredSize => const Size.fromHeight(52);

  @override
  Widget build(BuildContext context) {
    final service = context.watch<ItemsModel>();
    return SizedBox(
      height: preferredSize.height,
      child: ListView(
        scrollDirection: Axis.horizontal,
        padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
        children: [..._filterChips(service, ItemKind.values, unsynced: true)],
      ),
    );
  }
}

class ViewMenu extends StatelessWidget {
  const ViewMenu({super.key});

  static const _sorts = {
    SortOrder.createdDesc: 'Newest first',
    SortOrder.createdAsc: 'Oldest first',
    SortOrder.modifiedDesc: 'Recently edited',
    SortOrder.relevance: 'Best match',
  };

  static const _groups = {
    GroupBy.none: 'No grouping',
    GroupBy.kind: 'Group by type',
    GroupBy.date: 'Group by date',
  };

  @override
  Widget build(BuildContext context) {
    final service = context.watch<ItemsModel>();
    final query = service.query;
    final header = Theme.of(context).textTheme.labelMedium;
    return PopupMenuButton<Object>(
      tooltip: 'Sort and group',
      icon: const Icon(Icons.sort),
      onSelected: (value) => switch (value) {
        SortOrder sort => service.setView(sort: sort),
        GroupBy groupBy => service.setView(groupBy: groupBy),
        _ => null,
      },
      itemBuilder: (context) => [
        PopupMenuItem(
          enabled: false,
          height: 32,
          child: Text('Sort', style: header),
        ),
        for (final MapEntry(:key, :value) in _sorts.entries)
          CheckedPopupMenuItem(
            value: key,
            checked: query.sort == key,
            child: Text(value),
          ),
        const PopupMenuDivider(),
        PopupMenuItem(
          enabled: false,
          height: 32,
          child: Text('Group', style: header),
        ),
        for (final MapEntry(:key, :value) in _groups.entries)
          CheckedPopupMenuItem(
            value: key,
            checked: query.groupBy == key,
            child: Text(value),
          ),
      ],
    );
  }
}
