// Home's search pieces: the app-bar search field, the filter chips shown
// under it while searching, and the sort/group view menu. All they do is
// edit `StashService.query` — matching, sorting and grouping happen
// Rust-side (`items_query`, backed by the `stash-search` crate).
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';

import '../../core/services/stash_service.dart';
import '../../rust/api.dart';

String kindLabel(ItemKind kind) => switch (kind) {
      ItemKind.text => 'Notes',
      ItemKind.link => 'Links',
      ItemKind.image => 'Images',
      ItemKind.video => 'Videos',
      ItemKind.pdf => 'PDFs',
      ItemKind.file => 'Files',
    };

/// The text field that replaces Home's title while searching. Esc calls
/// [onClose].
class SearchField extends StatefulWidget {
  final FocusNode focusNode;
  final VoidCallback onClose;

  const SearchField({super.key, required this.focusNode, required this.onClose});

  @override
  State<SearchField> createState() => _SearchFieldState();
}

class _SearchFieldState extends State<SearchField> {
  final _controller = TextEditingController();
  late final StashService _service;

  @override
  void initState() {
    super.initState();
    _service = context.read<StashService>();
    _controller.text = _service.query.text;
    _service.addListener(_followQuery);
  }

  @override
  void dispose() {
    _service.removeListener(_followQuery);
    _controller.dispose();
    super.dispose();
  }

  /// Keeps the field in step when the query changes from elsewhere (e.g.
  /// "Clear filters"). Typing itself never trips this: `setQuery` stores the
  /// typed text before notifying.
  void _followQuery() {
    if (_controller.text != _service.query.text) _controller.text = _service.query.text;
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    return CallbackShortcuts(
      bindings: {const SingleActivator(LogicalKeyboardKey.escape): widget.onClose},
      child: TextField(
        controller: _controller,
        focusNode: widget.focusNode,
        autofocus: true,
        textInputAction: TextInputAction.search,
        decoration: const InputDecoration(hintText: 'Search notes, links and files', border: InputBorder.none),
        onChanged: (text) => service.setQuery(service.query.copyWith(text: text), debounce: true),
      ),
    );
  }
}

/// Kind and sync-state filter chips, shown under the app bar while searching.
class SearchFilterChips extends StatelessWidget implements PreferredSizeWidget {
  const SearchFilterChips({super.key});

  @override
  Size get preferredSize => const Size.fromHeight(52);

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    final query = service.query;
    return SizedBox(
      height: preferredSize.height,
      child: ListView(
        scrollDirection: Axis.horizontal,
        padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
        children: [
          for (final kind in ItemKind.values)
            Padding(
              padding: const EdgeInsets.only(right: 8),
              child: FilterChip(
                label: Text(kindLabel(kind)),
                selected: query.kinds.contains(kind),
                onSelected: (on) => service.setQuery(query.copyWith(
                  kinds: on ? [...query.kinds, kind] : query.kinds.where((k) => k != kind).toList(),
                )),
              ),
            ),
          FilterChip(
            avatar: const Icon(Icons.cloud_upload_outlined, size: 18),
            label: const Text('Not synced'),
            selected: query.unsyncedOnly,
            onSelected: (on) => service.setQuery(query.copyWith(unsyncedOnly: on)),
          ),
        ],
      ),
    );
  }
}

/// Sort and grouping — a remembered view preference (`StashService.setView`).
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
    final service = context.watch<StashService>();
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
        PopupMenuItem(enabled: false, height: 32, child: Text('Sort', style: header)),
        for (final MapEntry(:key, :value) in _sorts.entries)
          CheckedPopupMenuItem(value: key, checked: query.sort == key, child: Text(value)),
        const PopupMenuDivider(),
        PopupMenuItem(enabled: false, height: 32, child: Text('Group', style: header)),
        for (final MapEntry(:key, :value) in _groups.entries)
          CheckedPopupMenuItem(value: key, checked: query.groupBy == key, child: Text(value)),
      ],
    );
  }
}
