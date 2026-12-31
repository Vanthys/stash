import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/services/stash_service.dart';

void main() {
  test('the group filter survives other changes until cleared', () {
    final query = defaultItemQuery
        .inGroup('group')
        .copyWith(text: 'oak', sort: SortOrder.createdAsc);
    expect(query.groupId, 'group');
    expect(query.inGroup(null).groupId, isNull);
    expect(query.inGroup(null).text, 'oak');
    expect(query.cleared().groupId, isNull);
    expect(query.cleared().sort, SortOrder.createdAsc);
  });

  test('the group filter counts as filtering', () {
    final items = ItemsModel(StashService());
    expect(items.isFiltering, isFalse);
    items.query = items.query.inGroup('group');
    expect(items.isFiltering, isTrue);
  });
}
