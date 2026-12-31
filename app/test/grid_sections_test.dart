import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/features/home/grid_sections.dart';

/// Items are strings: 'a1' is in group a, 'x' in none.
String? groupOf(String item) => item.length == 2 ? item[0] : null;

/// Every item there is, matched by the query or not.
const all = ['a1', 'a2', 'a3', 'b1', 'b2', 'x', 'y'];

List<String> membersOf(String group) => [
  for (final item in all)
    if (groupOf(item) == group) item,
];

/// Sections in and out as 'key: entries'. Groups come out as 'a[a1,a2]', or 'A[...]' when expanded.
List<String> arrange(
  List<String> sections, {
  Set<String> expanded = const {},
  bool Function(List<String> members)? isMixed,
}) {
  final result = arrangeSections(
    [
      for (final section in sections)
        if (section.split(': ') case [final key, final items])
          (key, key, items.split(' ')),
    ],
    groupOf: groupOf,
    membersOf: membersOf,
    expanded: expanded,
    isMixed: isMixed,
  );
  return [
    for (final section in result)
      '${section.key}: ${section.entries.map(_show).join(' ')}',
  ];
}

String _show(Object entry) => switch (entry) {
  CollapsedGroup<String>(:final members) =>
    '${groupOf(members.first)}[${members.join(',')}]',
  ExpandedGroup<String>(:final members) =>
    '${groupOf(members.first)!.toUpperCase()}[${members.join(',')}]',
  final String item => item,
  final PendingItem pending => '+${pending.label}',
  _ => throw StateError('unexpected entry'),
};

void main() {
  test('a group shows once, where its first item comes', () {
    expect(arrange(['all: x a2 b1 a1 y b2 a3']), [
      'all: x a[a1,a2,a3] b[b1,b2] y',
    ]);
  });

  test('a group split over sections stays whole in the first', () {
    expect(arrange(['today: a3 x', 'yesterday: a1 b1 a2 b2']), [
      'today: a[a1,a2,a3] x',
      'yesterday: b[b1,b2]',
    ]);
  });

  test('a section left with nothing goes', () {
    expect(arrange(['notes: a1', 'images: a2 a3']), ['notes: a[a1,a2,a3]']);
  });

  test('one matching item brings its whole group', () {
    expect(arrange(['all: y b2']), ['all: y b[b1,b2]']);
  });

  test('expanded groups are marked', () {
    expect(arrange(['all: a1 b1'], expanded: {'b'}), [
      'all: a[a1,a2,a3] B[b1,b2]',
    ]);
  });

  test('mixed groups go in a section at the end, in sort order', () {
    bool isMixed(List<String> members) => members.first != 'b1';
    expect(arrange(['notes: a1 b1 x', 'images: a2 b2 y'], isMixed: isMixed), [
      'notes: b[b1,b2] x',
      'images: y',
      'mixed: a[a1,a2,a3]',
    ]);
  });

  group('placePending', () {
    ItemQuery query({
      String text = '',
      List<ItemKind> kinds = const [],
      SortOrder sort = SortOrder.createdDesc,
      GroupBy groupBy = GroupBy.none,
    }) => ItemQuery(
      text: text,
      kinds: kinds,
      unsyncedOnly: false,
      sort: sort,
      groupBy: groupBy,
    );

    /// Stands in for Rust: kind sections when grouping by kind, else one.
    (String, String) Function(ItemKind) sectionsBy(GroupBy groupBy) =>
        (kind) =>
            groupBy == GroupBy.kind ? (kind.name, kind.name) : ('all', '');

    /// Pending items as '+label', newest first like `ItemsModel.pendingItems`.
    List<String> place(
      List<String> sections,
      List<PendingItem> pending,
      ItemQuery query,
    ) => [
      for (final section in placePending(
        [
          for (final section in sections)
            if (section.split(': ') case [final key, final items])
              GridSection(key, key, <Object>[...items.split(' ')]),
        ],
        pending,
        query,
        sectionOf: sectionsBy(query.groupBy),
      ))
        '${section.key}: ${section.entries.map(_show).join(' ')}',
    ];

    final newer = PendingItem('new', ItemKind.pdf);
    final older = PendingItem('old', ItemKind.image);

    test('newest first, ahead of the stored items', () {
      expect(place(['all: x y'], [newer, older], query()), [
        'all: +new +old x y',
      ]);
    });

    test('oldest first, after them', () {
      expect(
        place(['all: x y'], [newer, older], query(sort: SortOrder.createdAsc)),
        ['all: x y +old +new'],
      );
    });

    test('a missing kind section is added in kind order', () {
      expect(
        place(['text: x', 'file: y'], [newer], query(groupBy: GroupBy.kind)),
        ['text: x', 'pdf: +new', 'file: y'],
      );
    });

    test('a missing kind section comes before Mixed', () {
      expect(
        place(['text: x', 'mixed: y'], [newer], query(groupBy: GroupBy.kind)),
        ['text: x', 'pdf: +new', 'mixed: y'],
      );
    });

    test('a group filter keeps only the ones joining that group', () {
      final joining = PendingItem('in', ItemKind.pdf, groupId: 'group');
      expect(place(['all: x'], [newer, joining], query().inGroup('group')), [
        'all: +in x',
      ]);
    });

    test('a kind filter skips them, and a text search hides them', () {
      final images = query(kinds: [ItemKind.image]);
      expect(place(['all: x'], [newer, older], images), ['all: +old x']);
      expect(place(['all: x'], [newer], query(text: 'x')), ['all: x']);
    });
  });
}
