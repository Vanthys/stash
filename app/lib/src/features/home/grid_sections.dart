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
List<GridSection> arrangeSections<T extends Object>(
  List<(String key, String label, List<T> items)> sections, {
  required String? Function(T item) groupOf,
  required List<T> Function(String group) membersOf,
  required Set<String> expanded,
}) {
  final placed = <String>{};
  return [
    for (final (key, label, items) in sections)
      if (_entries(items, groupOf, membersOf, expanded, placed)
          case final entries when entries.isNotEmpty)
        GridSection(key, label, entries),
  ];
}

List<Object> _entries<T extends Object>(
  List<T> items,
  String? Function(T item) groupOf,
  List<T> Function(String group) membersOf,
  Set<String> expanded,
  Set<String> placed,
) {
  final entries = <Object>[];
  for (final item in items) {
    final group = groupOf(item);
    if (group == null) {
      entries.add(item);
    } else if (placed.add(group)) {
      final members = membersOf(group);
      entries.add(
        expanded.contains(group)
            ? ExpandedGroup<T>(members)
            : CollapsedGroup<T>(members),
      );
    }
  }
  return entries;
}
