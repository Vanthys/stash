import 'dart:io';
import 'dart:async';

import 'package:flutter/gestures.dart'
    show
        kDoubleTapMinTime,
        kDoubleTapTimeout,
        kSecondaryButton,
        PointerDeviceKind;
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
import 'package:stash/src/core/widgets/sidebar_tile.dart';
import 'package:stash/src/features/compose/burn_picker.dart';
import 'package:stash/src/features/compose/compose_pane.dart';
import 'package:stash/src/features/compose/compose_parts.dart';
import 'package:stash/src/features/home/card_cursor.dart';
import 'package:stash/src/features/home/attachment_thumbnail.dart';
import 'package:stash/src/features/home/group_badge.dart';
import 'package:stash/src/features/home/group_card.dart';
import 'package:stash/src/features/home/group_title.dart';
import 'package:stash/src/features/home/home_page.dart';
import 'package:stash/src/features/home/home_sidebar.dart';
import 'package:stash/src/features/home/home_top_bar.dart';
import 'package:stash/src/features/home/item_card.dart';
import 'package:stash/src/features/home/opened_item_layer.dart';
import 'package:stash/src/features/home/item_grid.dart';
import 'package:stash/src/features/home/item_opener.dart';
import 'package:stash/src/features/home/item_viewer.dart';
import 'package:stash/src/features/settings/settings_modal.dart';
import 'package:stash/src/features/settings/settings_page.dart';

ItemView _item(
  String id, {
  ItemKind kind = ItemKind.text,
  String? groupId,
  String? groupName,
  bool synced = true,
  int createdAtMs = 0,
  String? text,
}) => ItemView(
  id: id,
  text:
      text ?? (kind == ItemKind.link ? 'https://example.com/$id' : 'Note $id'),
  attachments: const [],
  groupId: groupId,
  groupName: groupName,
  createdAtMs: createdAtMs,
  modifiedAtMs: 0,
  synced: synced,
  kind: kind,
);

const _picture = ItemView(
  id: 'picture',
  text: '',
  attachments: [
    AttachmentView(
      blobId: 'blob',
      name: 'page.png',
      mimeType: 'image/png',
      sizeBytes: 1000,
      kind: ItemKind.image,
    ),
  ],
  createdAtMs: 0,
  modifiedAtMs: 0,
  synced: true,
  kind: ItemKind.image,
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
  Future<void> addItem({
    String text = '',
    List<NewAttachment> files = const [],
    String? groupId,
    Duration? ttl,
  }) async {
    if (adding case final adding?) await adding.future;
    added.add((text, files.length, groupId, ttl));
    onUpsert(_item('new', text: text, groupId: groupId));
    setQuery(query);
  }

  final added = <(String, int, String?, Duration?)>[];

  /// Holds up adding an item until it completes, or fails.
  Completer<void>? adding;

  bool renamesFail = false;

  int thumbnailsLoaded = 0;
  Uint8List? picture;

  @override
  Future<Uint8List?> thumbnail(
    String itemId,
    AttachmentView attachment, {
    bool Function()? cancelled,
  }) async {
    thumbnailsLoaded++;
    return picture;
  }

  @override
  Future<bool> editText(String id, String text) async {
    final old = itemById(id)!;
    onUpsert(_item(id, text: text, groupId: old.groupId));
    setQuery(query);
    return true;
  }

  @override
  Future<void> removeItems(List<String> ids) async {
    ids.forEach(onRemoved);
    setQuery(query);
  }

  @override
  Future<void> renameGroup(String groupId, String name) async {
    if (renamesFail) throw const FileSystemException('disk full');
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

  /// Holds up storing a move until it completes, or fails.
  Completer<void>? moving;

  @override
  Future<void> storeItemsGroup(List<String> ids, String? groupId) async {
    if (moving case final moving?) await moving.future;
    setQuery(query);
  }

  @override
  Future<String> createGroupId() async => 'new';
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
        ListenableProvider<DevicesModel>.value(value: session.devices),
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

/// The key of the card the cursor is on.
String? _cursor(WidgetTester tester) {
  final target = find.ancestor(
    of: find.byKey(const ValueKey('cursor')),
    matching: find.byType(CursorTarget),
  );
  if (target.evaluate().isEmpty) return null;
  return tester.widget<CursorTarget>(target).cursorKey;
}

Future<void> _press(
  WidgetTester tester,
  LogicalKeyboardKey key, {
  LogicalKeyboardKey? holding,
}) async {
  if (holding != null) await tester.sendKeyDownEvent(holding);
  await tester.sendKeyEvent(key);
  if (holding != null) await tester.sendKeyUpEvent(holding);
  await tester.pumpAndSettle();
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

  testWidgets('settings open over the cards, or as a page when narrow', (
    tester,
  ) async {
    await _pump(tester);
    Future<void> shortcut() => _press(
      tester,
      LogicalKeyboardKey.comma,
      holding: LogicalKeyboardKey.controlLeft,
    );
    await tester.tap(_tile('Settings'));
    await tester.pumpAndSettle();
    expect(find.byType(SettingsModal), findsOneWidget);
    await _press(tester, LogicalKeyboardKey.escape);
    expect(find.byType(SettingsModal), findsNothing);

    // The cards have the keys back.
    await _press(tester, LogicalKeyboardKey.arrowRight);
    expect(_cursor(tester), isNotNull);
    await shortcut();
    expect(find.byType(SettingsModal), findsOneWidget);
    await _press(tester, LogicalKeyboardKey.escape);

    tester.view.physicalSize = const Size(900, 800);
    await tester.pumpAndSettle();
    await shortcut();
    expect(find.byType(SettingsModal), findsNothing);
    expect(find.byType(SettingsPage), findsOneWidget);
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

    items.setItemsGroup(['c'], 'kitchen');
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
    items.setItemsGroup(['c'], 'kitchen');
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

    // Pinned ones move to the top, in the order they were pinned.
    await items.togglePinnedGroup('work');
    await items.togglePinnedGroup('g7');
    await tester.pumpAndSettle();
    expect(labels().take(5), [
      'All items',
      'work',
      'Note 7-1',
      'Kitchen',
      'Lisbon',
    ]);
    await items.togglePinnedGroup('work');
    await items.togglePinnedGroup('g7');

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
    await tester.tap(find.byTooltip('Collapse sidebar (Ctrl+B)'));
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
    expect(find.text('Groups'), findsNothing);
    expect(_tile('Kitchen'), findsOneWidget);
    expect(find.byTooltip('Unpin group'), findsOneWidget);
    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getStringList('stash.pinned_groups'), ['kitchen']);

    await choose('Unpin group');
    expect(find.byTooltip('Unpin group'), findsNothing);
    expect(find.text('Groups'), findsOneWidget);

    // The pin itself unpins, without opening the group.
    await choose('Pin group');
    await tester.tap(find.byTooltip('Unpin group'));
    await tester.pumpAndSettle();
    expect(items.pinnedGroups, isEmpty);
    expect(items.query.groupId, isNull);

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

  testWidgets('a note is found, opened and edited by keyboard alone', (
    tester,
  ) async {
    final items = await _pump(tester);
    await _press(
      tester,
      LogicalKeyboardKey.keyF,
      holding: LogicalKeyboardKey.controlLeft,
    );
    tester.testTextInput.enterText('Note d');
    await tester.pumpAndSettle();
    await _press(tester, LogicalKeyboardKey.arrowDown);
    expect(_cursor(tester), 'item:d');
    await _press(tester, LogicalKeyboardKey.enter);
    expect(find.byType(ItemViewer), findsOneWidget);

    await _press(tester, LogicalKeyboardKey.keyE);
    tester.testTextInput.enterText('Note d, edited');
    await tester.pumpAndSettle();
    await _press(
      tester,
      LogicalKeyboardKey.keyS,
      holding: LogicalKeyboardKey.controlLeft,
    );
    expect(items.itemById('d')!.text, 'Note d, edited');

    await _press(tester, LogicalKeyboardKey.escape);
    expect(find.byType(ItemViewer), findsNothing);
    expect(_cursor(tester), 'item:d');
    await _press(tester, LogicalKeyboardKey.escape);
    expect(items.query.text, isEmpty);
  }, variant: onLinux);

  testWidgets('the arrows go through the cards, and into groups and back', (
    tester,
  ) async {
    final items = await _pump(tester);
    expect(_cursor(tester), isNull);
    await _press(tester, LogicalKeyboardKey.arrowRight);
    expect(_cursor(tester), 'group:kitchen');
    await _press(tester, LogicalKeyboardKey.arrowRight);
    expect(_cursor(tester), 'item:c');
    await _press(tester, LogicalKeyboardKey.arrowUp);
    expect(_cursor(tester), 'item:c', reason: 'there is only one row');
    await _press(tester, LogicalKeyboardKey.arrowLeft);

    await _press(tester, LogicalKeyboardKey.enter);
    expect(items.query.groupId, 'kitchen');
    expect(_cursor(tester), 'item:a');
    await _press(tester, LogicalKeyboardKey.escape);
    expect(items.query.groupId, isNull);
    expect(_cursor(tester), 'group:kitchen');

    // The mouse takes over, and the arrows go on from what it opened.
    await tester.tap(find.byType(ItemCard).last);
    await tester.pumpAndSettle();
    await _press(tester, LogicalKeyboardKey.escape);
    expect(_cursor(tester), isNull);
    await _press(tester, LogicalKeyboardKey.arrowLeft);
    expect(_cursor(tester), 'item:c');
  }, variant: onLinux);

  testWidgets('the cards scroll along with the arrows', (tester) async {
    final items = await _pump(tester);
    items.items = [for (var i = 0; i < 100; i++) _item('$i')];
    items.setQuery(items.query);
    await tester.pumpAndSettle();
    await _press(tester, LogicalKeyboardKey.arrowDown);
    expect(_cursor(tester), 'item:0');
    final grid = tester.getRect(find.byType(ItemGrid));
    for (var i = 0; i < 12; i++) {
      await _press(tester, LogicalKeyboardKey.arrowDown);
      final card = tester.getRect(find.byKey(const ValueKey('cursor')));
      expect(card.top, greaterThanOrEqualTo(grid.top));
      expect(card.bottom, lessThanOrEqualTo(grid.bottom));
    }
    final columns = int.parse(_cursor(tester)!.split(':').last) ~/ 12;
    expect(_cursor(tester), 'item:${columns * 12}');

    // Scrolled away from, it starts over with what is in view.
    await tester.drag(find.byType(ItemGrid), const Offset(0, 5000));
    await tester.pumpAndSettle();
    await _press(tester, LogicalKeyboardKey.arrowDown);
    expect(_cursor(tester), 'item:0');
  }, variant: onLinux);

  testWidgets('Delete removes the card and goes on to the next', (
    tester,
  ) async {
    final items = await _pump(tester);
    await _press(tester, LogicalKeyboardKey.arrowRight);
    await _press(tester, LogicalKeyboardKey.arrowRight);
    await _press(tester, LogicalKeyboardKey.delete);
    expect(find.text('Delete item?'), findsOneWidget);
    await _press(tester, LogicalKeyboardKey.enter);
    expect(items.itemById('c'), isNull);
    expect(_cursor(tester), 'item:d');
    await _press(tester, LogicalKeyboardKey.delete);
    await _press(tester, LogicalKeyboardKey.escape);
    expect(items.itemById('d'), isNotNull);
  }, variant: onLinux);

  testWidgets('Alt with an arrow goes to the next item while one is open', (
    tester,
  ) async {
    await _pump(tester);
    await tester.tap(find.byType(ItemCard).first);
    await tester.pumpAndSettle();
    String open() => tester.widget<ItemViewer>(find.byType(ItemViewer)).item.id;
    expect(open(), 'c');
    Future<void> alt(LogicalKeyboardKey key) =>
        _press(tester, key, holding: LogicalKeyboardKey.altLeft);
    await alt(LogicalKeyboardKey.arrowDown);
    expect(open(), 'd');
    await alt(LogicalKeyboardKey.arrowDown);
    expect(open(), 'd', reason: 'it is the last');
    await alt(LogicalKeyboardKey.arrowUp);
    expect(open(), 'c');
  }, variant: onLinux);

  testWidgets('typing is not taken for shortcuts', (tester) async {
    final items = await _pump(tester);
    await _press(tester, LogicalKeyboardKey.arrowRight);
    await _press(tester, LogicalKeyboardKey.arrowRight);
    await tester.tap(find.byType(TextField));
    await tester.pumpAndSettle();
    await _press(tester, LogicalKeyboardKey.keyE);
    await _press(tester, LogicalKeyboardKey.delete);
    expect(find.byType(ItemViewer), findsNothing);
    expect(find.byType(AlertDialog), findsNothing);

    // A click elsewhere gives them back.
    await tester.tapAt(const Offset(900, 700));
    await tester.pumpAndSettle();
    await _press(
      tester,
      LogicalKeyboardKey.keyB,
      holding: LogicalKeyboardKey.controlLeft,
    );
    expect(
      tester.getSize(find.byType(HomeSidebar)).width,
      HomeSidebar.collapsedWidth,
    );
    await _press(
      tester,
      LogicalKeyboardKey.keyN,
      holding: LogicalKeyboardKey.controlLeft,
    );
    expect(find.byType(ComposePane), findsOneWidget);
    expect(items.items, hasLength(4));
  }, variant: onLinux);

  testWidgets('buttons next to each other look alike', (tester) async {
    await _pump(tester);
    // As painted: what a button's icon ends up with, wherever it's set.
    (double, Color) look(Finder button) {
      final icon = find.descendant(of: button, matching: find.byType(RichText));
      final style = tester.widget<RichText>(icon).text.style!;
      return (style.fontSize!, style.color!);
    }

    await tester.tap(_tile('Kitchen'));
    await tester.pumpAndSettle();
    final sort = look(find.byTooltip('Sort and group'));
    expect(sort.$1, 20);
    expect(look(find.byTooltip('More').first), sort);

    await tester.tap(find.byType(ItemCard).first);
    await tester.pumpAndSettle();
    final header = find.byType(OpenedItemLayer);
    for (final tooltip in ['Edit', 'Copy', 'Fullscreen', 'Close']) {
      final button = find.descendant(
        of: header,
        matching: find.byTooltip(tooltip),
      );
      expect(look(button.last), sort, reason: tooltip);
    }
  }, variant: onLinux);

  testWidgets('hovering a picture card keeps its thumbnail', (tester) async {
    final items = await _pump(tester);
    items.onUpsert(_picture);
    items.setQuery(items.query);
    await tester.pumpAndSettle();
    final card = find.ancestor(
      of: find.byType(AttachmentThumbnail),
      matching: find.byType(ItemCard),
    );
    expect(items.thumbnailsLoaded, 1);
    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await mouse.addPointer(location: tester.getCenter(card));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Edit text'), findsOneWidget);
    await mouse.moveTo(Offset.zero);
    await tester.pumpAndSettle();
    expect(find.byTooltip('Edit text'), findsNothing);
    expect(items.thumbnailsLoaded, 1);
    await mouse.removePointer();
    await tester.pump(const Duration(milliseconds: 250));
  }, variant: onLinux);

  testWidgets('a card shows its actions on hover and its menu on right-click', (
    tester,
  ) async {
    await _pump(tester);
    final card = find.byType(ItemCard).last;
    final edit = find.descendant(of: card, matching: find.byTooltip('Edit'));
    expect(edit, findsNothing);
    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await mouse.addPointer(location: tester.getCenter(card));
    await tester.pumpAndSettle();
    expect(edit, findsOneWidget);
    final more = find.descendant(of: card, matching: find.byTooltip('More'));
    expect(tester.getSize(more), const Size.square(28));
    expect(tester.getSize(edit), const Size.square(40));
    // Going to a button doesn't leave the card, and the date stays.
    await mouse.moveTo(tester.getCenter(edit));
    await tester.pumpAndSettle();
    expect(edit, findsOneWidget);
    expect(
      find.descendant(of: card, matching: find.textContaining('1970')),
      findsOneWidget,
    );
    await mouse.moveTo(Offset.zero);
    await tester.pumpAndSettle();
    expect(edit, findsNothing);
    await mouse.removePointer();

    await tester.tap(card, buttons: kSecondaryButton);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Edit'));
    await tester.pumpAndSettle();
    expect(find.text('Edit note'), findsOneWidget);
    await _press(tester, LogicalKeyboardKey.escape);
    await _press(tester, LogicalKeyboardKey.escape);

    // The same menu, from the keyboard.
    await _press(tester, LogicalKeyboardKey.arrowLeft);
    await _press(
      tester,
      LogicalKeyboardKey.f10,
      holding: LogicalKeyboardKey.shiftLeft,
    );
    expect(find.text('Open link'), findsOneWidget);
  }, variant: onLinux);

  Future<void> newItem(WidgetTester tester) => _press(
    tester,
    LogicalKeyboardKey.keyN,
    holding: LogicalKeyboardKey.controlLeft,
  );

  testWidgets('a new item is written where items open, and joins the group', (
    tester,
  ) async {
    final items = await _pump(tester);
    items.openGroup('kitchen');
    await tester.pumpAndSettle();
    await newItem(tester);
    expect(find.text('New item in Kitchen'), findsOneWidget);
    final add = find.widgetWithText(FilledButton, 'Add');
    expect(tester.widget<FilledButton>(add).onPressed, isNull);

    tester.testTextInput.enterText('Buy leeks');
    final draft = tester.widget<ComposePane>(find.byType(ComposePane)).draft;
    draft.addFiles([
      for (final name in ['a.txt', 'b.txt'])
        NewAttachment.fromFile(name: name, readBytes: () async => Uint8List(0)),
    ]);
    await tester.pumpAndSettle();
    expect(find.text('Separate items'), findsOneWidget);
    await tester.tap(find.byTooltip('Delete').first);
    await tester.pumpAndSettle();
    expect(find.text('Separate items'), findsNothing);
    await tester.tap(find.text('Burn after a while'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('1 week'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Burns after 1 week'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Custom…'));
    await tester.pumpAndSettle();
    final count = find.descendant(
      of: find.byType(AlertDialog),
      matching: find.byType(TextField),
    );
    expect(tester.widget<TextField>(count).controller!.text, '1');
    await tester.enterText(count, '0');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(count, findsOneWidget, reason: 'it needs a number');
    await tester.enterText(count, '3');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(find.text('Burns after 3 weeks'), findsOneWidget);

    await tester.tap(add);
    await tester.pumpAndSettle();
    expect(items.added, [
      ('Buy leeks', 1, 'kitchen', const Duration(days: 21)),
    ]);
    expect(find.byType(ComposePane), findsNothing);
    expect(find.byType(AlertDialog), findsNothing);
    // The change's delayed query.
    await tester.pump(const Duration(milliseconds: 250));
  }, variant: onLinux);

  testWidgets('a new item can be added by keyboard, or dropped', (
    tester,
  ) async {
    final items = await _pump(tester);
    await newItem(tester);
    await _press(tester, LogicalKeyboardKey.escape);
    expect(find.byType(ComposePane), findsNothing, reason: 'it was empty');

    await newItem(tester);
    tester.testTextInput.enterText('One');
    await _press(tester, LogicalKeyboardKey.escape);
    expect(find.text('Discard this item?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(find.text('One'), findsOneWidget);
    await _press(
      tester,
      LogicalKeyboardKey.enter,
      holding: LogicalKeyboardKey.controlLeft,
    );
    expect(items.added, [('One', 0, null, null)]);

    // The keys are back with the cards.
    await _press(tester, LogicalKeyboardKey.arrowRight);
    expect(_cursor(tester), isNotNull);
    await tester.pump(const Duration(milliseconds: 250));
  }, variant: onLinux);

  testWidgets('a new item goes along to fullscreen and a narrow window', (
    tester,
  ) async {
    final items = await _pump(tester);
    await newItem(tester);
    tester.testTextInput.enterText('Long note');
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Fullscreen'));
    await tester.pumpAndSettle();
    expect(find.text('Long note'), findsOneWidget);
    await newItem(tester);
    expect(find.text('Long note'), findsOneWidget, reason: 'one at a time');
    tester.view.physicalSize = const Size(700, 800);
    await tester.pumpAndSettle();
    expect(find.text('Long note'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Add'));
    await tester.pumpAndSettle();
    expect(items.added, hasLength(1));

    await newItem(tester);
    expect(find.byType(BottomSheet), findsOneWidget);
    expect(find.byType(ComposePane), findsNothing);
    await tester.enterText(find.byType(TextField), 'Sheet');
    Future<void> custom(String chip, String choice, String count) async {
      await tester.tap(find.text(chip));
      await tester.pumpAndSettle();
      await tester.tap(find.text(choice));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField).last, count);
      await tester.tap(find.text('Set'));
      await tester.pumpAndSettle();
    }

    await custom('Burn after a while', 'Custom…', '2');
    await custom('Burns after 2 days', '2 days…', '5');
    expect(find.text('Burns after 5 days'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Add'));
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsNothing);
    expect(items.added.last, ('Sheet', 0, null, const Duration(days: 5)));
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

  test('a burn time is named by its largest whole unit', () {
    expect(formatTtl(const Duration(minutes: 1)), '1 minute');
    expect(formatTtl(const Duration(minutes: 90)), '90 minutes');
    expect(formatTtl(const Duration(hours: 24)), '1 day');
    expect(formatTtl(const Duration(days: 10)), '10 days');
    expect(formatTtl(const Duration(days: 14)), '2 weeks');
  });

  test('a group is known by its initials or its emoji', () {
    expect(groupInitials('Kitchen'), 'Ki');
    expect(groupInitials('road trip 2026'), 'Rt');
    expect(groupInitials('  élan'), 'Él');
    expect(groupInitials('🍋 Recipes'), '🍋');
    expect(groupInitials('🇵🇹 Lisbon'), '🇵🇹');
    expect(groupInitials('❤️ Love'), '❤️');
    expect(groupInitials('👩🏽‍🍳 Cooking'), '👩🏽‍🍳');
    expect(groupInitials('x'), 'X');
    expect(groupInitials('…'), '');
    expect(groupInitials(''), '');
  });

  testWidgets('collapsing the sidebar is remembered', (tester) async {
    await _pump(tester);
    await tester.tap(find.byTooltip('Collapse sidebar (Ctrl+B)'));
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

  testWidgets('a mouse drags a card at once, but a shaky click opens it', (
    tester,
  ) async {
    final items = await _pump(tester);
    Future<TestGesture> press() => tester.startGesture(
      tester.getCenter(card('Note d')),
      kind: PointerDeviceKind.mouse,
    );
    var mouse = await press();
    await mouse.moveBy(const Offset(3, 3));
    await mouse.up();
    await tester.pumpAndSettle();
    expect(find.byType(OpenedItemLayer), findsOneWidget);
    expect(find.byTooltip('Fullscreen'), findsOneWidget);
    await _press(tester, LogicalKeyboardKey.escape);
    expect(find.byTooltip('Fullscreen'), findsNothing);

    // Also after holding it down for a while.
    mouse = await press();
    await tester.pump(const Duration(seconds: 1));
    await mouse.up();
    await tester.pumpAndSettle();
    expect(find.byTooltip('Fullscreen'), findsOneWidget);
    await _press(tester, LogicalKeyboardKey.escape);

    mouse = await press();
    await mouse.moveBy(const Offset(10, 0));
    await tester.pump();
    await mouse.moveTo(tester.getCenter(_tile('Kitchen')));
    await tester.pump();
    await mouse.up();
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pumpAndSettle();
    expect(items.itemsInGroup('kitchen'), hasLength(3));
    expect(find.byTooltip('Fullscreen'), findsNothing);
  }, variant: onLinux);

  testWidgets('a finger scrolls the cards, and drags one after a long press', (
    tester,
  ) async {
    final items = await _pump(tester, size: const Size(1280, 300));
    final cards = tester.state<ScrollableState>(
      find
          .ancestor(
            of: find.byType(ItemCard).first,
            matching: find.byType(Scrollable),
          )
          .first,
    );
    await tester.drag(card('Note d'), const Offset(0, -60));
    await tester.pumpAndSettle();
    expect(cards.position.pixels, greaterThan(0));
    expect(items.itemsInGroup('kitchen'), hasLength(2));

    cards.position.jumpTo(0);
    await tester.pump();
    await drag(tester, card('Note d'), _tile('Kitchen'));
    expect(items.itemsInGroup('kitchen'), hasLength(3));
  }, variant: onLinux);

  testWidgets('a rename stays with the group it was started on', (
    tester,
  ) async {
    final items = await _pump(tester);
    for (final id in ['x', 'y']) {
      items.onUpsert(_item(id, groupId: 'garden', groupName: 'Garden'));
    }
    items.openGroup('kitchen');
    await tester.pumpAndSettle();
    final field = find.descendant(
      of: find.byType(GroupTitle),
      matching: find.byType(TextField),
    );
    await tester.tap(find.byTooltip('Rename group'));
    await tester.pumpAndSettle();
    await tester.enterText(field, 'Cooking');
    items.openGroup('garden');
    await tester.pumpAndSettle();
    expect(field, findsNothing);
    expect(items.itemById('x')!.groupName, 'Garden');
    expect(items.itemById('a')!.groupName, 'Cooking');
    await tester.pump(const Duration(milliseconds: 250));
  }, variant: onLinux);

  testWidgets('a rename that fails says so', (tester) async {
    final items = await _pump(tester)
      ..renamesFail = true;
    items.openGroup('kitchen');
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Rename group'));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.descendant(
        of: find.byType(GroupTitle),
        matching: find.byType(TextField),
      ),
      'Cooking',
    );
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(find.textContaining('disk full'), findsOneWidget);
    expect(
      find.descendant(
        of: find.byType(GroupTitle),
        matching: find.text('Kitchen'),
      ),
      findsOneWidget,
    );
  }, variant: onLinux);

  testWidgets('a new item stays open until it is added', (tester) async {
    final items = await _pump(tester);
    final adding = items.adding = Completer<void>();
    await newItem(tester);
    tester.testTextInput.enterText('Precious');
    await tester.pump();
    await tester.tap(find.widgetWithText(FilledButton, 'Add'));
    await tester.pump();
    await tester.tap(find.byTooltip('Close'));
    await tester.pump(const Duration(milliseconds: 300));
    expect(find.byType(ComposePane), findsOneWidget);

    adding.completeError(const FileSystemException('disk full'));
    await tester.pumpAndSettle();
    expect(find.textContaining('disk full'), findsOneWidget);
    expect(find.text('Precious'), findsOneWidget);
  }, variant: onLinux);

  testWidgets('the sheet stays open until its item is added', (tester) async {
    final items = await _pump(tester, size: const Size(400, 800));
    final adding = items.adding = Completer<void>();
    await tester.tap(find.byType(FloatingActionButton));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'Precious');
    await tester.pump();
    await tester.tap(find.widgetWithText(FilledButton, 'Add'));
    await tester.pump();
    expect(
      tester.widget<TextField>(find.byType(TextField)).enabled,
      isFalse,
      reason: 'more text would be lost',
    );
    await tester.tapAt(const Offset(200, 20));
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.byType(BottomSheet), findsOneWidget);
    await tester.fling(find.text('New item'), const Offset(0, 400), 2000);
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.text('Precious'), findsOneWidget);

    adding.complete();
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsNothing);
    expect(items.added.single.$1, 'Precious');
    await tester.pump(const Duration(milliseconds: 250));
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  Future<void> openSheet(WidgetTester tester) async {
    await tester.tap(find.byType(FloatingActionButton));
    await tester.pumpAndSettle();
  }

  testWidgets('the sheet goes fullscreen and back with its text', (
    tester,
  ) async {
    await _pump(tester, size: const Size(400, 800));
    await openSheet(tester);
    final field = find.byType(TextField);
    await tester.enterText(field, 'Precious');
    final sheet = find.byType(BottomSheet);
    final small = tester.getSize(sheet).height;
    final editor = tester.state(find.byType(EditableText));
    expect(small, lessThan(300));

    await tester.tap(find.byTooltip('Fullscreen'));
    await tester.pumpAndSettle();
    expect(tester.getSize(sheet).height, 800);
    expect(tester.getSize(field).height, greaterThan(600));
    expect(tester.state(find.byType(EditableText)), same(editor));

    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
    expect(tester.getSize(sheet).height, small);
    expect(find.text('Precious'), findsOneWidget);
    expect(tester.state(find.byType(EditableText)), same(editor));
    await tester.tap(find.widgetWithText(FilledButton, 'Add'));
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsNothing);
    await tester.pump(const Duration(milliseconds: 250));
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('the sheet is narrow on a tablet until it is fullscreen', (
    tester,
  ) async {
    await _pump(tester, size: const Size(900, 800));
    tester.view.padding = const FakeViewPadding(top: 40);
    await openSheet(tester);
    Rect sheet() => tester.getRect(
      find
          .ancestor(
            of: find.byType(ComposeField),
            matching: find.byType(Material),
          )
          .first,
    );
    expect(sheet().width, 640);
    await tester.tap(find.byTooltip('Fullscreen'));
    await tester.pumpAndSettle();
    expect(sheet(), const Rect.fromLTWH(0, 0, 900, 800));
    expect(tester.getRect(find.text('New item')).top, greaterThan(40));

    await tester.tap(find.byTooltip('Exit fullscreen'));
    await tester.pumpAndSettle();
    expect(sheet().width, 640);
    await tester.tapAt(sheet().topLeft + const Offset(20, 20));
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsOneWidget);
    await tester.tapAt(sheet().centerLeft - const Offset(40, 0));
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsNothing, reason: 'beside the sheet');
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('the sheet asks before losing its text', (tester) async {
    await _pump(tester, size: const Size(400, 800));
    await openSheet(tester);
    await tester.tapAt(const Offset(200, 20));
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsNothing, reason: 'it was empty');

    final leave = {
      'back': () async {
        await tester.binding.handlePopRoute();
      },
      'a tap outside': () => tester.tapAt(const Offset(200, 20)),
      'a swipe down': () =>
          tester.fling(find.text('New item'), const Offset(0, 300), 2000),
    };
    for (final MapEntry(key: how, value: act) in leave.entries) {
      await openSheet(tester);
      await tester.enterText(find.byType(TextField), 'Precious');
      await tester.pumpAndSettle();
      await act();
      await tester.pumpAndSettle();
      expect(find.text('Discard this item?'), findsOneWidget, reason: how);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(find.text('Precious'), findsOneWidget, reason: how);
      await act();
      await tester.pumpAndSettle();
      await tester.tap(find.text('Discard'));
      await tester.pumpAndSettle();
      expect(find.byType(BottomSheet), findsNothing, reason: how);
    }
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('the sheet fits next to a keyboard', (tester) async {
    final items = await _pump(tester, size: const Size(800, 360));
    await openSheet(tester);
    final editor = tester.state(find.byType(EditableText));
    tester.view.viewInsets = const FakeViewPadding(bottom: 200);
    final draft = tester.widget<ComposeField>(find.byType(ComposeField)).draft;
    draft.addFiles([
      for (var i = 0; i < 12; i++)
        NewAttachment.fromFile(
          name: 'file $i.txt',
          readBytes: () async => Uint8List(0),
        ),
    ]);
    await tester.enterText(find.byType(TextField), 'line\n' * 40);
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(tester.getSize(find.byType(TextField)).height, greaterThan(48));
    expect(find.text('Attach more'), findsNothing);
    expect(
      tester.state(find.byType(EditableText)),
      same(editor),
      reason: 'a new one would close the keyboard',
    );
    await tester.tap(find.byTooltip('Fullscreen'));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    tester.view.viewInsets = FakeViewPadding.zero;
    await tester.pumpAndSettle();
    expect(find.text('Attach more'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Add'));
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsNothing);
    expect(items.added.single.$2, 12);
    await tester.pump(const Duration(milliseconds: 250));
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a pasted item is only asked about once it was changed', (
    tester,
  ) async {
    await _pump(tester);
    final opener = tester
        .element(find.byType(OpenedItemLayer))
        .read<ItemOpener>();
    Future<void> paste() async {
      await opener.compose(
        tester.element(find.byType(OpenedItemLayer)),
        text: 'From the clipboard',
      );
      await tester.pumpAndSettle();
    }

    await paste();
    await tester.tap(find.byTooltip('Close'));
    await tester.pumpAndSettle();
    expect(find.byType(ComposePane), findsNothing);

    await paste();
    await tester.tap(find.text('Burn after a while'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('1 week'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Close'));
    await tester.pumpAndSettle();
    expect(find.text('Discard this item?'), findsOneWidget);
  }, variant: onLinux);

  testWidgets('separate items join the open group too', (tester) async {
    final items = await _pump(tester);
    items.openGroup('kitchen');
    await tester.pumpAndSettle();
    await newItem(tester);
    final draft = tester.widget<ComposePane>(find.byType(ComposePane)).draft;
    draft.addFiles([
      for (final name in ['a.txt', 'b.txt'])
        NewAttachment.fromFile(name: name, readBytes: () async => Uint8List(0)),
    ]);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Separate items'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Add'));
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pumpAndSettle();
    expect(items.added, [('', 1, 'kitchen', null), ('', 1, 'kitchen', null)]);
  }, variant: onLinux);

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
    items.setItemsGroup(['d'], 'kitchen');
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

  testWidgets('a move shows before it is stored, and can be undone', (
    tester,
  ) async {
    final items = await _pump(tester);
    items.moving = Completer();
    await drag(tester, card('Note d'), _tile('Kitchen'));
    expect(items.itemById('d')!.groupName, 'Kitchen');
    expect(card('Note d'), findsNothing);
    expect(find.text('Moved to Kitchen'), findsOneWidget);

    await tester.tap(find.text('Undo'));
    await tester.pumpAndSettle();
    expect(items.itemById('d')!.groupId, isNull);
    expect(card('Note d'), findsOneWidget);
  }, variant: onLinux);

  testWidgets('undo brings back a dissolved group with its name', (
    tester,
  ) async {
    final items = await _pump(tester);
    await tester.tap(_tile('Kitchen'));
    await tester.pumpAndSettle();
    await drag(tester, card('Note a'), _tile('All items'));
    expect(items.groups, isEmpty);
    expect(find.text('Removed from group'), findsOneWidget);

    await tester.tap(find.text('Undo'));
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pumpAndSettle();
    expect(items.itemsInGroup('kitchen'), hasLength(2));
    expect(items.itemById('b')!.groupName, 'Kitchen');
    expect(_tile('Kitchen'), findsOneWidget);
  }, variant: onLinux);

  testWidgets('undo splits a new group, leaving items moved since', (
    tester,
  ) async {
    final items = await _pump(tester);
    await drag(tester, card('Note d'), find.byType(ItemCard).first);
    expect(items.itemsInGroup('new'), hasLength(2));
    expect(find.text('Grouped'), findsOneWidget);

    items.setItemsGroup(['d'], 'kitchen');
    await tester.tap(find.text('Undo'));
    await tester.pumpAndSettle();
    expect(items.itemById('c')!.groupId, isNull);
    expect(items.itemById('d')!.groupId, 'kitchen');
  }, variant: onLinux);

  testWidgets('a move that fails goes back and says so', (tester) async {
    final items = await _pump(tester);
    items.moving = Completer();
    await drag(tester, card('Note d'), _tile('Kitchen'));
    expect(card('Note d'), findsNothing);

    items.moving!.completeError(const FileSystemException('disk full'));
    await tester.pumpAndSettle();
    expect(items.itemById('d')!.groupId, isNull);
    expect(card('Note d'), findsOneWidget);
    expect(find.textContaining("Couldn't move the item"), findsOneWidget);
    expect(find.text('Undo'), findsNothing);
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
