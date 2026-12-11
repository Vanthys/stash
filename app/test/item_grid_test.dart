import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/features/home/item_card.dart';
import 'package:stash/src/features/home/item_grid.dart';

ItemView _note(int i) => ItemView(
  id: 'item$i',
  text: 'Note $i',
  attachments: const [],
  createdAtMs: 0,
  modifiedAtMs: 0,
  synced: true,
  kind: ItemKind.text,
);

void main() {
  testWidgets('scrolling builds only the cards that come into view', (
    tester,
  ) async {
    final items = ItemsModel(StashService());
    await tester.pumpWidget(
      ChangeNotifierProvider<ItemsModel>.value(
        value: items,
        child: MaterialApp(
          home: Scaffold(
            body: ItemGrid(
              groups: [
                ItemGroup(
                  key: 'all',
                  label: '',
                  items: [for (var i = 0; i < 300; i++) _note(i)],
                ),
              ],
              pending: const [],
              query: items.query,
              stashEmpty: false,
              filtering: false,
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    // Builds per card. A card already on screen shouldn't build again.
    final builds = <Element, int>{};
    debugOnRebuildDirtyWidget = (element, _) {
      if (element.widget is ItemCard) {
        builds[element] = (builds[element] ?? 0) + 1;
      }
    };
    try {
      for (var i = 0; i < 10; i++) {
        await tester.drag(find.byType(CustomScrollView), const Offset(0, -60));
        await tester.pump();
      }
    } finally {
      debugOnRebuildDirtyWidget = null;
    }
    final position = tester
        .state<ScrollableState>(find.byType(Scrollable).first)
        .position;
    expect(position.pixels, greaterThan(0));
    expect(builds, isNotEmpty);
    expect(builds.values.where((n) => n > 1), isEmpty);
  });
}
