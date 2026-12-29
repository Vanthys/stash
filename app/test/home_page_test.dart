import 'package:flutter/gestures.dart'
    show kDoubleTapMinTime, kDoubleTapTimeout, kSecondaryButton;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:package_info_plus/package_info_plus.dart';
import 'package:provider/provider.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/desktop_layout.dart';
import 'package:stash/src/core/services/link_preview.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/core/services/theme_settings.dart';
import 'package:stash/src/core/services/tray_service.dart';
import 'package:stash/src/core/services/update_checker.dart';
import 'package:stash/src/core/services/window_chrome.dart';
import 'package:stash/src/core/theme.dart';
import 'package:stash/src/features/home/group_badge.dart';
import 'package:stash/src/features/home/group_card.dart';
import 'package:stash/src/features/home/group_title.dart';
import 'package:stash/src/features/home/home_page.dart';
import 'package:stash/src/features/home/home_sidebar.dart';
import 'package:stash/src/features/home/home_top_bar.dart';
import 'package:stash/src/features/home/item_card.dart';
import 'package:stash/src/features/home/item_grid.dart';
import 'package:stash/src/features/home/item_viewer.dart';

ItemView _item(
  String id, {
  ItemKind kind = ItemKind.text,
  String? groupId,
  String? groupName,
  bool synced = true,
  int createdAtMs = 0,
}) => ItemView(
  id: id,
  text: kind == ItemKind.link ? 'https://example.com/$id' : 'Note $id',
  attachments: const [],
  groupId: groupId,
  groupName: groupName,
  createdAtMs: createdAtMs,
  modifiedAtMs: 0,
  synced: synced,
  kind: kind,
);

/// Filters like core/search, by kind, group and sync state.
class _FakeItems extends ItemsModel {
  _FakeItems(super.session, List<ItemView> all) {
    items = all;
    setQuery(query);
  }

  @override
  void setQuery(ItemQuery next, {bool debounce = false}) {
    query = next;
    resultsQuery = next;
    final found = [
      for (final item in items)
        if ((next.kinds.isEmpty || next.kinds.contains(item.kind)) &&
            (next.groupId == null || next.groupId == item.groupId) &&
            (!next.unsyncedOnly || !item.synced) &&
            item.text.contains(next.text))
          item,
    ];
    results = [
      if (found.isNotEmpty) ItemGroup(key: 'all', label: '', items: found),
    ];
    notifyListeners();
  }

  @override
  Future<void> renameGroup(String groupId, String name) async {
    for (final old in itemsInGroup(groupId)) {
      onUpsert(
        _item(
          old.id,
          kind: old.kind,
          groupId: groupId,
          groupName: name.isEmpty ? null : name,
          synced: old.synced,
        ),
      );
    }
    setQuery(query);
  }

  @override
  Future<void> setItemsGroup(List<String> ids, String? groupId) async {
    for (final id in ids) {
      final old = itemById(id)!;
      onUpsert(
        _item(
          id,
          kind: old.kind,
          groupId: groupId,
          groupName: groupId == null ? null : 'Kitchen',
          synced: old.synced,
        ),
      );
    }
    setQuery(query);
  }
}

final _items = [
  _item('a', groupId: 'kitchen', groupName: 'Kitchen'),
  _item('b', groupId: 'kitchen', groupName: 'Kitchen'),
  _item('c', kind: ItemKind.link),
  _item('d', synced: false),
];

Future<_FakeItems> _pump(
  WidgetTester tester, {
  Size size = const Size(1280, 800),
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final session = StashService();
  final items = _FakeItems(session, [..._items]);
  final chrome = WindowChrome();
  final theme = ThemeSettings();
  final layout = DesktopLayout();
  await layout.load();
  await tester.pumpWidget(
    MultiProvider(
      providers: [
        ChangeNotifierProvider.value(value: session),
        ListenableProvider<ItemsModel>.value(value: items),
        ListenableProvider<SyncModel>.value(value: session.sync),
        ChangeNotifierProvider.value(value: chrome),
        ChangeNotifierProvider.value(value: theme),
        ChangeNotifierProvider.value(value: layout),
        ChangeNotifierProvider(create: (_) => LinkPreviewService()),
        ChangeNotifierProvider(create: (_) => UpdateChecker(baseUrl: '')),
        ChangeNotifierProvider(create: (_) => TrayService(chrome, theme)),
      ],
      child: MaterialApp(
        theme: stashTheme(Brightness.light, Colors.green),
        home: const HomePage(),
      ),
    ),
  );
  await tester.pumpAndSettle();
  return items;
}

Finder _tile(String label) => find.widgetWithText(SidebarTile, label);

void main() {
  setUp(() {
    SharedPreferences.setMockInitialValues({});
    PackageInfo.setMockInitialValues(
      appName: 'Stash',
      packageName: 'com.vanthys.stash',
      version: '1.0.0',
      buildNumber: '1',
      buildSignature: '',
    );
  });

  final onLinux = TargetPlatformVariant.only(TargetPlatform.linux);

  testWidgets('a wide window gets the sidebar, a narrow one the app bar', (
    tester,
  ) async {
    await _pump(tester);
    expect(find.byType(HomeSidebar), findsOneWidget);
    expect(find.byType(HomeTopBar), findsOneWidget);
    expect(find.byType(FloatingActionButton), findsNothing);

    tester.view.physicalSize = const Size(999, 800);
    await tester.pumpAndSettle();
    expect(find.byType(HomeSidebar), findsNothing);
    expect(find.byType(FloatingActionButton), findsOneWidget);
  }, variant: onLinux);

  testWidgets('a click anywhere on the search bar focuses it', (tester) async {
    await _pump(tester);
    final bar = find.descendant(
      of: find.byType(HomeTopBar),
      matching: find.byIcon(Icons.search),
    );
    await tester.tapAt(tester.getCenter(bar) - const Offset(0, 16));
    await tester.pump();
    expect(tester.testTextInput.isVisible, isTrue);
  }, variant: onLinux);

  testWidgets('the cards keep their place when the layout changes', (
    tester,
  ) async {
    await _pump(tester, size: const Size(1280, 300));
    ScrollPosition position() => tester
        .state<ScrollableState>(
          find.descendant(
            of: find.byType(ItemGrid),
            matching: find.byType(Scrollable),
          ),
        )
        .position;
    position().jumpTo(20);
    await tester.pump();
    tester.view.physicalSize = const Size(990, 300);
    await tester.pumpAndSettle();
    expect(position().pixels, 20);
  }, variant: onLinux);

  testWidgets('a wide tablet keeps the mobile layout', (tester) async {
    await _pump(tester);
    expect(find.byType(HomeSidebar), findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('the filters combine, also inside a group', (tester) async {
    final items = await _pump(tester);
    Finder chip(String label) => find.widgetWithText(FilterChip, label);
    expect(chip('Images'), findsNothing, reason: 'there are none');

    // Quicker than the next frame: both count.
    await tester.tap(chip('Links'));
    await tester.tap(chip('Notes'));
    await tester.pumpAndSettle();
    expect(items.query.kinds, [ItemKind.link, ItemKind.text]);
    await tester.tap(chip('Not synced'));
    await tester.pumpAndSettle();
    expect(find.byType(ItemCard), findsOneWidget);
    await tester.tap(find.byTooltip('Clear filters'));
    await tester.pumpAndSettle();
    expect(items.isFiltering, isFalse);

    // Only notes in here, all synced: nothing to filter by.
    await tester.tap(_tile('Kitchen'));
    await tester.pumpAndSettle();
    expect(find.byType(FilterChip), findsNothing);

    await items.setItemsGroup(['c'], 'kitchen');
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pumpAndSettle();
    await tester.tap(chip('Links'));
    await tester.pumpAndSettle();
    expect(items.query.groupId, 'kitchen');
    expect(find.byType(ItemCard), findsOneWidget);

    await tester.tap(_tile('All items'));
    await tester.pumpAndSettle();
    expect(items.isFiltering, isFalse);
  }, variant: onLinux);

  testWidgets('a filter finds items in groups too', (tester) async {
    final items = await _pump(tester);
    await tester.tap(find.widgetWithText(FilterChip, 'Notes'));
    await tester.pumpAndSettle();
    expect(find.byType(GroupCard), findsNothing);
    expect(find.byType(ItemCard), findsNWidgets(3));
    final label = find.descendant(
      of: find.byType(ItemCard),
      matching: find.text('Kitchen'),
    );
    expect(label, findsNWidgets(2));

    // The name leads to the whole group.
    await items.setItemsGroup(['c'], 'kitchen');
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pumpAndSettle();
    await tester.tap(label.first);
    await tester.pumpAndSettle();
    expect(items.query.groupId, 'kitchen');
    expect(find.byType(ItemCard), findsNWidgets(3));
    expect(label, findsNothing);
  }, variant: onLinux);

  testWidgets('named groups come first, by name, then the latest others', (
    tester,
  ) async {
    final items = await _pump(tester);
    items.items = [
      for (final (index, name) in ['work', 'Lisbon', 'Kitchen'].indexed)
        for (final n in [1, 2])
          _item('$name$n', groupId: name, groupName: name, createdAtMs: index),
      for (var i = 1; i <= 7; i++)
        for (final n in [1, 2]) _item('$i-$n', groupId: 'g$i', createdAtMs: i),
    ];
    items.setQuery(items.query);
    await tester.pumpAndSettle();
    List<String> labels() => [
      for (final tile in tester.widgetList<SidebarTile>(
        find.descendant(
          of: find.byType(ListView),
          matching: find.byType(SidebarTile),
        ),
      ))
        tile.label,
    ];
    const named = ['All items', 'Kitchen', 'Lisbon', 'work'];
    final latest = [for (var i = 7; i > 2; i--) 'Note $i-1'];
    expect(labels(), [...named, ...latest, 'Show 2 more']);

    items.openGroup('g1');
    await tester.pumpAndSettle();
    expect(labels(), [...named, ...latest, 'Note 1-1', 'Show 1 more']);

    await tester.tap(_tile('Show 1 more'));
    await tester.pumpAndSettle();
    expect(labels(), [
      ...named,
      ...latest,
      'Note 2-1',
      'Note 1-1',
      'Show fewer',
    ]);
  }, variant: onLinux);

  testWidgets('a section folds away, except for the open group', (
    tester,
  ) async {
    final items = await _pump(tester);
    await tester.tap(find.text('Groups'));
    await tester.pumpAndSettle();
    expect(_tile('Kitchen'), findsNothing);
    final reloaded = DesktopLayout();
    await reloaded.load();
    expect(reloaded.isFolded(SidebarSection.named), isTrue);
    expect(reloaded.isFolded(SidebarSection.unnamed), isFalse);

    items.openGroup('kitchen');
    await tester.pumpAndSettle();
    expect(_tile('Kitchen'), findsOneWidget);
    items.openGroup(null);
    await tester.pumpAndSettle();
    expect(_tile('Kitchen'), findsNothing);

    // Held over the heading, a card can still reach the groups.
    final gesture = await tester.startGesture(
      tester.getCenter(find.byType(ItemCard).last),
    );
    await tester.pump(const Duration(seconds: 1));
    await gesture.moveTo(tester.getCenter(find.text('Groups')));
    await tester.pumpAndSettle();
    expect(_tile('Kitchen'), findsOneWidget);
    await gesture.up();
    await tester.pumpAndSettle();
  }, variant: onLinux);

  testWidgets('the collapsed sidebar counts what it hides', (tester) async {
    final items = await _pump(tester);
    items.items = [
      ..._items,
      for (var i = 1; i <= 7; i++)
        for (final n in [1, 2]) _item('$i-$n', groupId: 'g$i', createdAtMs: i),
    ];
    items.setQuery(items.query);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Groups'));
    await tester.tap(find.byTooltip('Collapse sidebar'));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Kitchen'), findsNothing);
    await tester.tap(find.text('+1'));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Kitchen'), findsOneWidget);

    expect(find.byTooltip('Note 1-1'), findsNothing);
    await tester.tap(find.text('+2'));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Note 1-1'), findsOneWidget);
    expect(find.byTooltip('Show fewer'), findsOneWidget);
  }, variant: onLinux);

  testWidgets('a group can be pinned from its right-click menu', (
    tester,
  ) async {
    final items = await _pump(tester);
    Future<void> choose(String action) async {
      await tester.tap(_tile('Kitchen'), buttons: kSecondaryButton);
      await tester.pumpAndSettle();
      await tester.tap(find.text(action));
      await tester.pumpAndSettle();
    }

    await choose('Pin group');
    expect(find.text('Pinned'), findsOneWidget);
    expect(find.text('Groups'), findsNothing);
    expect(_tile('Kitchen'), findsOneWidget);
    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getStringList('stash.pinned_groups'), ['kitchen']);

    await choose('Unpin group');
    expect(find.text('Pinned'), findsNothing);
    expect(find.text('Groups'), findsOneWidget);

    await choose('Pin group');
    await items.clearStored();
    expect(items.pinnedGroups, isEmpty);
    expect(prefs.getStringList('stash.pinned_groups'), isNull);
  }, variant: onLinux);

  testWidgets('an open group is renamed in place', (tester) async {
    final items = await _pump(tester);
    items.openGroup('kitchen');
    await tester.pumpAndSettle();
    final title = find.byType(GroupTitle);
    final field = find.descendant(of: title, matching: find.byType(TextField));
    String? name() => items.itemById('a')!.groupName;
    final pencil = find.byTooltip('Rename group');
    Future<void> edit(String text) async {
      await tester.tap(pencil);
      await tester.pumpAndSettle();
      await tester.enterText(field, text);
    }

    final label = find.descendant(of: title, matching: find.text('Kitchen'));
    final before = tester.getTopLeft(label);
    await tester.tap(label);
    await tester.pumpAndSettle(kDoubleTapTimeout);
    expect(field, findsNothing);
    await tester.tap(label);
    await tester.pump(kDoubleTapMinTime);
    await tester.tap(label);
    await tester.pumpAndSettle();
    expect(
      tester.getTopLeft(
        find.descendant(of: title, matching: find.byType(EditableText)),
      ),
      before,
    );
    await tester.enterText(field, 'Cooking');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(field, findsNothing);
    expect(name(), 'Cooking');

    // The page has its shortcuts back.
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyF);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pumpAndSettle();
    expect(tester.testTextInput.isVisible, isTrue);

    await edit('Never mind');
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pumpAndSettle();
    expect(field, findsNothing);
    expect(name(), 'Cooking');
    expect(items.query.groupId, 'kitchen');

    // A click elsewhere saves, also when it leaves the group.
    await edit('Food');
    await tester.tap(_tile('All items'));
    await tester.pumpAndSettle();
    expect(name(), 'Food');
    expect(items.query.groupId, isNull);

    items.openGroup('kitchen');
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('More').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Rename group'));
    await tester.pumpAndSettle();
    expect(find.byType(AlertDialog), findsNothing);
    await tester.enterText(field, '');
    await tester.pump();
    // Resizing keeps what was typed.
    tester.view.physicalSize = const Size(1000, 800);
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(field).controller!.text, isEmpty);
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(name(), isNull);
    expect(find.descendant(of: title, matching: find.text('Note a')), findsOne);
    // The change's delayed query.
    await tester.pump(const Duration(milliseconds: 250));
  }, variant: onLinux);

  testWidgets('a narrow window has no pins to set', (tester) async {
    await _pump(tester, size: const Size(900, 800));
    await tester.tap(
      find.descendant(
        of: find.byType(GroupCard),
        matching: find.byTooltip('More'),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Rename group'), findsOneWidget);
    expect(find.text('Pin group'), findsNothing);
  }, variant: onLinux);

  test('a group is known by its initials or its emoji', () {
    expect(groupInitials('Kitchen'), 'Ki');
    expect(groupInitials('road trip 2026'), 'Rt');
    expect(groupInitials('  élan'), 'Él');
    expect(groupInitials('🍋 Recipes'), '🍋');
    expect(groupInitials('🇵🇹 Lisbon'), '🇵🇹');
    expect(groupInitials('x'), 'X');
    expect(groupInitials('…'), '');
    expect(groupInitials(''), '');
  });

  testWidgets('collapsing the sidebar is remembered', (tester) async {
    await _pump(tester);
    await tester.tap(find.byTooltip('Collapse sidebar'));
    await tester.pumpAndSettle();
    expect(
      tester.getSize(find.byType(HomeSidebar)).width,
      HomeSidebar.collapsedWidth,
    );
    expect(find.text('All items'), findsOneWidget, reason: 'only the title');

    final reloaded = DesktopLayout();
    await reloaded.load();
    expect(reloaded.sidebarCollapsed, isTrue);
  }, variant: onLinux);

  testWidgets('Ctrl+F searches, Escape clears it again', (tester) async {
    final items = await _pump(tester);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyF);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pump();
    tester.testTextInput.enterText('Note d');
    await tester.pumpAndSettle();
    expect(items.query.text, 'Note d');
    expect(find.byType(ItemCard), findsOneWidget);

    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pumpAndSettle();
    expect(items.query.text, isEmpty);
  }, variant: onLinux);

  testWidgets('a filter can still be cleared in a narrow window', (
    tester,
  ) async {
    final items = await _pump(tester);
    await tester.tap(_tile('Kitchen'));
    await tester.pumpAndSettle();
    tester.view.physicalSize = const Size(600, 800);
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Close search'));
    await tester.pumpAndSettle();
    expect(items.isFiltering, isFalse);
  }, variant: onLinux);

  Finder card(String text) =>
      find.ancestor(of: find.text(text), matching: find.byType(ItemCard));

  Future<void> drag(WidgetTester tester, Finder from, Finder to) async {
    final gesture = await tester.startGesture(tester.getCenter(from));
    await tester.pump(const Duration(seconds: 1));
    await gesture.moveTo(tester.getCenter(to));
    await tester.pump();
    await gesture.up();
    // Past the query debounce.
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pumpAndSettle();
  }

  testWidgets('a group card opens like a folder, and leads back', (
    tester,
  ) async {
    final items = await _pump(tester);
    expect(find.byType(ItemCard), findsNWidgets(2));
    await tester.tap(find.byType(GroupCard));
    await tester.pumpAndSettle();
    expect(items.query.groupId, 'kitchen');
    expect(find.byType(GroupCard), findsNothing);
    expect(find.byType(ItemCard), findsNWidgets(2));

    await tester.tap(find.widgetWithIcon(TextButton, Icons.arrow_back));
    await tester.pumpAndSettle();
    expect(items.isFiltering, isFalse);
    expect(find.byType(GroupCard), findsOneWidget);
  }, variant: onLinux);

  testWidgets('leaving a group returns to the same place', (tester) async {
    await _pump(tester, size: const Size(1280, 300));
    ScrollPosition position() => tester
        .state<ScrollableState>(
          find.descendant(
            of: find.byType(ItemGrid),
            matching: find.byType(Scrollable),
          ),
        )
        .position;
    position().jumpTo(20);
    await tester.pump();
    await tester.tap(find.byType(GroupCard));
    await tester.pumpAndSettle();
    expect(position().pixels, 0);
    await tester.tap(find.widgetWithIcon(TextButton, Icons.arrow_back));
    await tester.pumpAndSettle();
    expect(position().pixels, 20);
  }, variant: onLinux);

  testWidgets('a card dropped on a group in the sidebar joins it', (
    tester,
  ) async {
    final items = await _pump(tester);
    await drag(tester, card('Note d'), _tile('Kitchen'));
    expect(items.itemById('d')!.groupId, 'kitchen');
  }, variant: onLinux);

  testWidgets('a card dropped on "All items" leaves its group', (tester) async {
    final items = await _pump(tester);
    await items.setItemsGroup(['d'], 'kitchen');
    await tester.tap(_tile('Kitchen'));
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pumpAndSettle();
    expect(find.byType(ItemCard), findsNWidgets(3));

    // On empty space, it stays.
    await drag(tester, card('Note d'), find.byType(ItemGrid));
    expect(items.itemById('d')!.groupId, 'kitchen');

    await drag(
      tester,
      card('Note d'),
      find.widgetWithIcon(TextButton, Icons.arrow_back),
    );
    expect(items.itemById('d')!.groupId, isNull);
    expect(items.query.groupId, 'kitchen');

    // One item is no group: back to all items.
    await drag(tester, card('Note a'), _tile('All items'));
    expect(items.query.groupId, isNull);
    expect(find.byType(GroupCard), findsNothing);
  }, variant: onLinux);

  testWidgets('a narrow window still expands a group in place', (tester) async {
    final items = await _pump(tester, size: const Size(800, 800));
    await tester.tap(find.byType(GroupCard));
    await tester.pumpAndSettle();
    expect(items.isFiltering, isFalse);
    expect(find.byType(ExpandedGroupPanel), findsOneWidget);
  }, variant: onLinux);

  final viewer = find.byType(ItemViewer);

  Future<void> open(WidgetTester tester, String text) async {
    await tester.tap(card(text));
    await tester.pumpAndSettle();
  }

  Future<void> edit(WidgetTester tester, String text) async {
    await tester.tap(
      find.descendant(of: viewer, matching: find.byTooltip('Edit')),
    );
    await tester.pumpAndSettle();
    await tester.enterText(
      find.descendant(of: viewer, matching: find.byType(TextField)),
      text,
    );
    await tester.pumpAndSettle();
  }

  testWidgets('an item opens over the cards, Escape closes it', (tester) async {
    await _pump(tester);
    await open(tester, 'Note d');
    expect(tester.getSize(viewer), const Size(860, 660));
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pumpAndSettle();
    expect(viewer, findsNothing);

    // The page has its shortcuts back.
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyF);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pump();
    expect(tester.testTextInput.isVisible, isTrue);

    await open(tester, 'Note d');
    await tester.tapAt(const Offset(40, 400));
    await tester.pumpAndSettle();
    expect(viewer, findsNothing);
  }, variant: onLinux);

  testWidgets(
    'an edit goes along to the side, fullscreen and a narrow window',
    (tester) async {
      await _pump(tester);
      await open(tester, 'Note d');
      await edit(tester, 'Draft');

      await tester.tap(find.byTooltip('Show to the side'));
      await tester.pumpAndSettle();
      expect(tester.getTopRight(viewer), const Offset(1280, 48));
      expect(
        tester.getTopRight(find.byType(ItemGrid)).dx,
        tester.getTopLeft(viewer).dx,
      );
      expect(find.text('Draft'), findsOneWidget);

      await tester.tap(find.byTooltip('Fullscreen'));
      await tester.pumpAndSettle();
      expect(tester.getSize(viewer), const Size(1280, 800));
      expect(find.text('Draft'), findsOneWidget);

      tester.view.physicalSize = const Size(600, 800);
      await tester.pumpAndSettle();
      expect(tester.getSize(viewer), const Size(600, 800));
      expect(find.text('Draft'), findsOneWidget);
      expect(find.byType(FloatingActionButton), findsNothing);

      final reloaded = DesktopLayout();
      await reloaded.load();
      expect(reloaded.itemPlace, ItemPlace.fullscreen);
    },
    variant: onLinux,
  );

  testWidgets('fullscreen is left by going back or shrinking', (tester) async {
    SharedPreferences.setMockInitialValues({'stash.item_place': 'side'});
    await _pump(tester);
    final back = find.descendant(
      of: viewer,
      matching: find.widgetWithIcon(TextButton, Icons.arrow_back),
    );
    await tester.tap(_tile('Kitchen'));
    await tester.pumpAndSettle();
    await open(tester, 'Note a');
    await tester.tap(find.byTooltip('Fullscreen'));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Close'), findsNothing);
    expect(
      find.descendant(of: back, matching: find.text('Kitchen')),
      findsOneWidget,
    );

    // Escape shrinks it to where it was, keeping an edit, before closing.
    await edit(tester, 'Draft');
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pumpAndSettle();
    expect(tester.getTopRight(viewer), const Offset(1280, 48));
    expect(find.text('Draft'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Discard'));
    await tester.pumpAndSettle();

    await tester.tap(find.byTooltip('Fullscreen'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Exit fullscreen'));
    await tester.pumpAndSettle();
    expect(tester.getTopRight(viewer), const Offset(1280, 48));

    await tester.tap(find.byTooltip('Fullscreen'));
    await tester.pumpAndSettle();
    await tester.tap(back);
    await tester.pumpAndSettle();
    expect(viewer, findsNothing);
    expect(find.byType(ItemCard), findsNWidgets(2));
  }, variant: onLinux);

  testWidgets('starting an edit leaves the text where it is', (tester) async {
    SharedPreferences.setMockInitialValues({'stash.item_place': 'fullscreen'});
    await _pump(tester);
    await open(tester, 'Note d');
    Finder text() =>
        find.descendant(of: viewer, matching: find.text('Note d')).last;
    final before = tester.getTopLeft(text());
    await tester.tap(
      find.descendant(of: viewer, matching: find.byTooltip('Edit')),
    );
    await tester.pumpAndSettle();
    final after = tester.getTopLeft(
      find.descendant(of: viewer, matching: find.byType(EditableText)),
    );
    expect(after.dx, before.dx);
    expect(after.dy, closeTo(before.dy, 2));

    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(tester.getTopLeft(text()), before);
  }, variant: onLinux);

  testWidgets('opening another item asks before losing an edit', (
    tester,
  ) async {
    SharedPreferences.setMockInitialValues({'stash.item_place': 'side'});
    await _pump(tester);
    await open(tester, 'Note d');
    await edit(tester, 'Draft');

    await tester.tap(find.byType(GroupCard));
    await tester.pumpAndSettle();
    expect(find.text('Draft'), findsOneWidget, reason: 'only the cards change');

    await open(tester, 'Note a');
    await tester.tap(
      find.descendant(
        of: find.byType(AlertDialog),
        matching: find.text('Cancel'),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Draft'), findsOneWidget);

    await open(tester, 'Note a');
    await tester.tap(find.text('Discard'));
    await tester.pumpAndSettle();
    expect(find.text('Draft'), findsNothing);
    expect(
      find.descendant(of: viewer, matching: find.text('Note a')),
      findsOneWidget,
    );
  }, variant: onLinux);

  testWidgets('the side pane can be resized, and remembers it', (tester) async {
    SharedPreferences.setMockInitialValues({'stash.item_place': 'side'});
    await _pump(tester);
    await open(tester, 'Note d');
    expect(tester.getSize(viewer).width, 500);
    await tester.dragFrom(
      tester.getTopLeft(viewer) + const Offset(0, 300),
      const Offset(-100, 0),
    );
    await tester.pumpAndSettle();
    final width = tester.getSize(viewer).width;
    expect(width, closeTo(600, 5));

    final reloaded = DesktopLayout();
    await reloaded.load();
    expect(reloaded.sideWidthIn(1060), width);
  }, variant: onLinux);
}
