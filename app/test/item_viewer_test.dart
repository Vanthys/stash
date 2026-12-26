import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/core/services/theme_settings.dart';
import 'package:stash/src/features/home/item_viewer.dart';
import 'package:stash/src/features/home/item_viewer_controller.dart';

const _item = ItemView(
  id: 'item',
  text: 'Before',
  attachments: [],
  createdAtMs: 0,
  modifiedAtMs: 0,
  synced: true,
  kind: ItemKind.text,
);

/// Notes what gets saved.
class _FakeItems extends ItemsModel {
  _FakeItems() : super(StashService()) {
    items = [_item];
  }

  final saved = <String>[];

  @override
  Future<bool> editText(String id, String text) async {
    saved.add(text);
    return true;
  }

  void remove() {
    items = [];
    notifyListeners();
  }
}

Widget _app(ItemsModel items, Widget home) => MultiProvider(
  providers: [
    ChangeNotifierProvider<ItemsModel>.value(value: items),
    ChangeNotifierProvider(create: (_) => ThemeSettings()),
  ],
  child: MaterialApp(home: home),
);

/// Opens the page from another one, so it can be left.
Future<_FakeItems> _openPage(WidgetTester tester, {bool edit = false}) async {
  final items = _FakeItems();
  await tester.pumpWidget(
    _app(
      items,
      Builder(
        builder: (context) => TextButton(
          onPressed: () => Navigator.of(context).push(
            MaterialPageRoute<void>(
              builder: (_) => ItemViewerPage(item: _item, startEditing: edit),
            ),
          ),
          child: const Text('Open'),
        ),
      ),
    ),
  );
  await tester.tap(find.text('Open'));
  await tester.pumpAndSettle();
  return items;
}

Future<void> _back(WidgetTester tester) async {
  await tester.binding.handlePopRoute();
  await tester.pumpAndSettle();
}

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  testWidgets('leaving the page with changes asks first', (tester) async {
    await _openPage(tester, edit: true);
    await tester.enterText(find.byType(TextField), 'After');
    await tester.pump();

    await _back(tester);
    expect(find.text('Discard changes?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(find.text('After'), findsOneWidget);

    await _back(tester);
    await tester.tap(find.text('Discard'));
    await tester.pumpAndSettle();
    expect(find.byType(ItemViewerPage), findsNothing);
  });

  testWidgets('leaving the page without changes does not ask', (tester) async {
    await _openPage(tester, edit: true);
    await _back(tester);
    expect(find.byType(ItemViewerPage), findsNothing);
  });

  testWidgets('cancelling an edit with changes asks, then shows the note', (
    tester,
  ) async {
    await _openPage(tester);
    await tester.tap(find.byTooltip('Edit'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'After');
    await tester.pump();
    await tester.tap(find.byTooltip('Cancel'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Discard'));
    await tester.pumpAndSettle();
    expect(find.byType(TextField), findsNothing);
    expect(find.byTooltip('Edit'), findsOneWidget);
  });

  testWidgets('Ctrl+S saves and ends the edit', (tester) async {
    final items = await _openPage(tester, edit: true);
    await tester.enterText(find.byType(TextField), 'After');
    await tester.pump();
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyS);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pumpAndSettle();
    expect(items.saved, ['After']);
    expect(find.byType(TextField), findsNothing);
  });

  testWidgets('an edit goes on in another frame', (tester) async {
    final controller = ItemViewerController();
    addTearDown(controller.dispose);
    final items = _FakeItems();
    var closed = 0;
    Widget viewer(String name) => _app(
      items,
      Material(
        child: ItemViewer(
          key: ValueKey(name),
          item: _item,
          controller: controller,
          frame: (context, bar, body) => Column(
            children: [
              Text(name),
              Row(children: [?bar.leading, bar.title, ...bar.actions]),
              Expanded(child: body),
            ],
          ),
          onClose: () => closed++,
        ),
      ),
    );

    await tester.pumpWidget(viewer('modal'));
    await tester.tap(find.byTooltip('Edit'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'After');
    await tester.pump();

    await tester.pumpWidget(viewer('side'));
    await tester.pumpAndSettle();
    expect(find.text('side'), findsOneWidget);
    expect(find.text('After'), findsOneWidget);
    expect(controller.dirty, isTrue);

    controller.stopEditing();
    items.remove();
    await tester.pumpAndSettle();
    await tester.tap(find.text('Close'));
    expect(closed, 1);
  });
}
