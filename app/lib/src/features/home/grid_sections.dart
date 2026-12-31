import '../../core/services/stash_service.dart';

/// A section of grid entries: items, pending items, and groups.
class GridSection {
  GridSection(this.key, this.label, this.entries);

  final String key;
  final String label;
  final List<Object> entries;

  int get itemCount => entries.fold(
    0,
    (sum, entry) =>
        sum +
        switch (entry) {
          CollapsedGroup(:final members) ||
          ExpandedGroup(:final members) => members.length,
          _ => 1,
        },
  );
}

/// Several items of one group, shown as one card.
class CollapsedGroup<T> {
  CollapsedGroup(this.members);

  /// Oldest first.
  final List<T> members;
}

/// Several items of one group, expanded into a panel.
class ExpandedGroup<T> {
  ExpandedGroup(this.members);

  /// Oldest first.
  final List<T> members;
}

/// Turns query result sections into grid sections, with each group shown
/// whole and once: where its first item comes in the current sort, as one
/// entry holding all of [membersOf] it, matched by the query or not. Its
/// other items leave their sections, and a section left empty goes.
///
/// [groupOf] gives an item's group key, null for none or a group of one.
/// Groups that are [isMixed] go in a section of their own, at the end.
List<GridSection> arrangeSections<T extends Object>(
  List<(String key, String label, List<T> items)> sections, {
  required String? Function(T item) groupOf,
  required List<T> Function(String group) membersOf,
  required Set<String> expanded,
  bool Function(List<T> members)? isMixed,
}) {
  final placed = <String>{};
  final mixed = <Object>[];
  return [
    for (final (key, label, items) in sections)
      if (_entries(items, groupOf, membersOf, expanded, placed, isMixed, mixed)
          case final entries when entries.isNotEmpty)
        GridSection(key, label, entries),
    if (mixed.isNotEmpty) GridSection(mixedSectionKey, 'Mixed', mixed),
  ];
}

const mixedSectionKey = 'mixed';

List<Object> _entries<T extends Object>(
  List<T> items,
  String? Function(T item) groupOf,
  List<T> Function(String group) membersOf,
  Set<String> expanded,
  Set<String> placed,
  bool Function(List<T> members)? isMixed,
  List<Object> mixed,
) {
  final entries = <Object>[];
  for (final item in items) {
    final group = groupOf(item);
    if (group == null) {
      entries.add(item);
    } else if (placed.add(group)) {
      final members = membersOf(group);
      (isMixed != null && isMixed(members) ? mixed : entries).add(
        expanded.contains(group)
            ? ExpandedGroup<T>(members)
            : CollapsedGroup<T>(members),
      );
    }
  }
  return entries;
}

/// Shows [pending] items in the sections they'll land in once stored, so a
/// large file has a card from the start. [sectionOf] gives a kind's section
/// key and label. Left out while searching text, which they can't match yet.
List<GridSection> placePending(
  List<GridSection> grid,
  List<PendingItem> pending,
  ItemQuery query, {
  required (String key, String label) Function(ItemKind kind) sectionOf,
}) {
  if (query.text.trim().isNotEmpty) return grid;
  final oldestFirst = query.sort == SortOrder.createdAsc;
  int kindRank(String key) =>
      ItemKind.values.indexWhere((kind) => sectionOf(kind).$1 == key);
  // Oldest first, so the newest one ends up at the far end.
  for (final item in pending.reversed) {
    if (query.kinds.isNotEmpty && !query.kinds.contains(item.kind)) continue;
    if (query.groupId != null && query.groupId != item.groupId) continue;
    final (key, label) = sectionOf(item.kind);
    var section = grid.where((s) => s.key == key).firstOrNull;
    if (section == null) {
      section = GridSection(key, label, []);
      // Kind sections have a fixed order. Today comes first, or last when oldest first.
      final index = query.groupBy == GroupBy.kind
          ? grid.indexWhere(
              (s) =>
                  s.key == mixedSectionKey || kindRank(s.key) > item.kind.index,
            )
          : (oldestFirst ? -1 : 0);
      grid.insert(index < 0 ? grid.length : index, section);
    }
    oldestFirst ? section.entries.add(item) : section.entries.insert(0, item);
  }
  return grid;
}
