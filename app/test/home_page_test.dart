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
import 'package:stash/src/features/home/home_page.dart';
import 'package:stash/src/features/home/home_sidebar.dart';
import 'package:stash/src/features/home/home_top_bar.dart';
import 'package:stash/src/features/home/item_card.dart';
import 'package:stash/src/features/home/item_grid.dart';

ItemView _item(
  String id, {
  ItemKind kind = ItemKind.text,
  String? groupId,
  String? groupName,
  bool synced = true,
}) => ItemView(
  id: id,
  text: kind == ItemKind.link ? 'https://example.com/$id' : 'Note $id',
  attachments: const [],
  groupId: groupId,
  groupName: groupName,
  createdAtMs: 0,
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
  final items = _FakeItems(session, _items);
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

  testWidgets('the sidebar narrows down the cards', (tester) async {
    final items = await _pump(tester);
    await tester.tap(_tile('Links'));
    await tester.pumpAndSettle();
    expect(find.byType(ItemCard), findsOneWidget);

    await tester.tap(_tile('Not synced'));
    await tester.pumpAndSettle();
    expect(items.query.kinds, isEmpty);
    expect(find.byType(ItemCard), findsOneWidget);

    await tester.tap(_tile('Kitchen'));
    await tester.pumpAndSettle();
    expect(items.query.unsyncedOnly, isFalse);
    expect(find.byType(ItemCard), findsNWidgets(2));

    await tester.tap(_tile('All items'));
    await tester.pumpAndSettle();
    expect(items.isFiltering, isFalse);
  }, variant: onLinux);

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
}
