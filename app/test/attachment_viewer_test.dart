import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/features/home/attachment_viewer.dart';

/// A 1x1 transparent PNG.
final _png = Uint8List.fromList([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, //
  0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
  0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00,
  0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
  0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49,
  0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
]);

/// Serves every picture, noting which were fetched.
class _FakeItems extends ItemsModel {
  _FakeItems() : super(StashService());

  final fetched = <String>[];

  @override
  Future<Uint8List?> attachmentBytes(
    String itemId,
    AttachmentView attachment,
  ) async {
    fetched.add(attachment.blobId);
    return _png;
  }
}

AttachmentView _image(int i) => AttachmentView(
  blobId: 'blob$i',
  name: 'photo$i.png',
  mimeType: 'image/png',
  sizeBytes: 3,
  kind: ItemKind.image,
);

final _images = [for (var i = 1; i <= 4; i++) _image(i)];

Future<_FakeItems> _open(WidgetTester tester, {int initialIndex = 0}) async {
  final items = _FakeItems();
  await tester.pumpWidget(
    ChangeNotifierProvider<ItemsModel>.value(
      value: items,
      child: MaterialApp(
        home: AttachmentViewerPage(
          itemId: 'item',
          attachments: _images,
          initialIndex: initialIndex,
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  return items;
}

String _position(WidgetTester tester) =>
    tester.widget<Text>(find.byKey(const ValueKey('position'))).data!;

void main() {
  testWidgets('opens at the attachment tapped and shows where it is', (
    tester,
  ) async {
    await _open(tester, initialIndex: 2);
    expect(_position(tester), '3 / 4');
    expect(find.text('photo3.png'), findsOneWidget);
  });

  testWidgets('a lone attachment shows no position', (tester) async {
    await tester.pumpWidget(
      ChangeNotifierProvider<ItemsModel>.value(
        value: _FakeItems(),
        child: MaterialApp(
          home: AttachmentViewerPage(itemId: 'item', attachments: [_image(1)]),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('position')), findsNothing);
  });

  testWidgets('swipes to the next and previous attachment', (tester) async {
    await _open(tester);
    await tester.fling(find.byType(PageView), const Offset(-400, 0), 1000);
    await tester.pumpAndSettle();
    expect(_position(tester), '2 / 4');
    expect(find.text('photo2.png'), findsOneWidget);

    await tester.fling(find.byType(PageView), const Offset(400, 0), 1000);
    await tester.pumpAndSettle();
    expect(_position(tester), '1 / 4');
  });

  testWidgets('the arrow keys move between attachments', (tester) async {
    await _open(tester);
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await tester.pumpAndSettle();
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await tester.pumpAndSettle();
    expect(_position(tester), '3 / 4');
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowLeft);
    await tester.pumpAndSettle();
    expect(_position(tester), '2 / 4');
  });

  testWidgets('moving on takes focus from the page left behind', (
    tester,
  ) async {
    AttachmentView file(int i) => AttachmentView(
      blobId: 'file$i',
      name: 'file$i.bin',
      mimeType: 'application/octet-stream',
      sizeBytes: 3,
      kind: ItemKind.file,
    );
    await tester.pumpWidget(
      ChangeNotifierProvider<ItemsModel>.value(
        value: _FakeItems(),
        child: MaterialApp(
          home: AttachmentViewerPage(
            itemId: 'item',
            attachments: [file(1), file(2)],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    Focus.of(tester.element(find.text('Save').first)).requestFocus();
    await tester.pump();
    expect(
      FocusManager.instance.primaryFocus?.debugLabel,
      isNot('attachment gallery'),
    );

    await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await tester.pumpAndSettle();
    expect(_position(tester), '2 / 2');
    expect(
      FocusManager.instance.primaryFocus?.debugLabel,
      'attachment gallery',
    );
    // The first page, still built beside this one, can't take focus back.
    final left = tester.widget<ExcludeFocus>(
      find
          .ancestor(
            of: find.text('file1.bin', skipOffstage: false),
            matching: find.byType(ExcludeFocus, skipOffstage: false),
          )
          .first,
    );
    expect(left.excluding, isTrue);
  });

  testWidgets('a zoomed picture pans instead of swiping', (tester) async {
    await _open(tester);
    final zoom = tester
        .widget<InteractiveViewer>(find.byType(InteractiveViewer).first)
        .transformationController!;
    zoom.value = Matrix4.diagonal3Values(2, 2, 1);
    await tester.pump();
    await tester.fling(find.byType(PageView), const Offset(-400, 0), 1000);
    await tester.pumpAndSettle();
    expect(_position(tester), '1 / 4');

    zoom.value = Matrix4.identity();
    await tester.pump();
    await tester.fling(find.byType(PageView), const Offset(-400, 0), 1000);
    await tester.pumpAndSettle();
    expect(_position(tester), '2 / 4');
  });

  testWidgets('loads the neighbours ahead', (tester) async {
    final items = await _open(tester, initialIndex: 1);
    expect(items.fetched, containsAll(['blob1', 'blob2', 'blob3']));
    expect(items.fetched, isNot(contains('blob4')));
  });

  testWidgets('desktop has previous and next buttons, hidden at the ends', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    try {
      await _open(tester);
      expect(find.byTooltip('Previous'), findsNothing);
      await tester.tap(find.byTooltip('Next'));
      await tester.pumpAndSettle();
      expect(_position(tester), '2 / 4');
      expect(find.byTooltip('Previous'), findsOneWidget);

      await tester.tap(find.byTooltip('Next'));
      await tester.pumpAndSettle();
      await tester.tap(find.byTooltip('Next'));
      await tester.pumpAndSettle();
      expect(_position(tester), '4 / 4');
      expect(find.byTooltip('Next'), findsNothing);
    } finally {
      debugDefaultTargetPlatformOverride = null;
    }
  });

  testWidgets('mobile has no side buttons', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    try {
      await _open(tester);
      expect(find.byTooltip('Next'), findsNothing);
    } finally {
      debugDefaultTargetPlatformOverride = null;
    }
  });

  testWidgets('shows a text attachment in the app', (tester) async {
    final dir = Directory.systemTemp.createTempSync('viewer_text');
    addTearDown(() => dir.deleteSync(recursive: true));
    final file = File('${dir.path}/notes.log')..writeAsStringSync('line one');
    // The file is read for real, outside the fake clock.
    await tester.runAsync(() async {
      await tester.pumpWidget(
        ChangeNotifierProvider<ItemsModel>.value(
          value: _TextItems(file.path),
          child: const MaterialApp(
            home: AttachmentViewerPage(
              itemId: 'item',
              attachments: [
                AttachmentView(
                  blobId: 'b',
                  name: 'notes.log',
                  mimeType: 'application/octet-stream',
                  sizeBytes: 8,
                  kind: ItemKind.file,
                ),
              ],
            ),
          ),
        ),
      );
      await Future<void>.delayed(const Duration(milliseconds: 200));
    });
    await tester.pump();
    expect(find.text('line one'), findsOneWidget);
    expect(find.text('Save'), findsNothing);
  });
}

class _TextItems extends ItemsModel {
  _TextItems(this.path) : super(StashService());

  final String path;

  @override
  Future<String?> attachmentTempFilePath(
    String itemId,
    AttachmentView attachment,
  ) async => path;

  @override
  void releaseAttachmentTempFile(String path) {}
}
