import '../../rust_api.dart';

const defaultItemQuery = ItemQuery(
  text: '',
  kinds: [],
  unsyncedOnly: false,
  sort: SortOrder.createdDesc,
  groupBy: GroupBy.none,
);

extension ItemQueryCopy on ItemQuery {
  ItemQuery copyWith({
    String? text,
    List<ItemKind>? kinds,
    bool? unsyncedOnly,
    SortOrder? sort,
    GroupBy? groupBy,
  }) => ItemQuery(
    text: text ?? this.text,
    kinds: kinds ?? this.kinds,
    createdAfterMs: createdAfterMs,
    createdBeforeMs: createdBeforeMs,
    groupId: groupId,
    unsyncedOnly: unsyncedOnly ?? this.unsyncedOnly,
    sort: sort ?? this.sort,
    groupBy: groupBy ?? this.groupBy,
  );

  /// Whether it looks for certain items, rather than showing all in a place.
  bool get picksItems =>
      text.trim().isNotEmpty || kinds.isNotEmpty || unsyncedOnly;

  /// Only [groupId]'s items, or every group's when null.
  ItemQuery inGroup(String? groupId) => ItemQuery(
    text: text,
    kinds: kinds,
    createdAfterMs: createdAfterMs,
    createdBeforeMs: createdBeforeMs,
    groupId: groupId,
    unsyncedOnly: unsyncedOnly,
    sort: sort,
    groupBy: groupBy,
  );

  /// Drops every filter but keeps the view (sort and grouping).
  ItemQuery cleared() =>
      defaultItemQuery.copyWith(sort: sort, groupBy: groupBy);
}
