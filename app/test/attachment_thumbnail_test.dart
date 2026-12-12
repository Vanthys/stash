import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';
import 'package:stash/src/core/services/stash_service.dart';
import 'package:stash/src/features/home/attachment_thumbnail.dart';

/// A 1x1 transparent PNG.
final _png = Uint8List.fromList([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, //
  0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
  0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00,
  0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
  0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49,
  0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
]);

/// Fails to fetch until [reachable].
class _FakeItems extends ItemsModel {
  _FakeItems() : super(StashService());

  bool reachable = false;
  int attempts = 0;

  @override
  Future<Uint8List?> thumbnail(
    String itemId,
    AttachmentView attachment, {
    bool Function()? cancelled,
  }) async {
    attempts++;
    if (!reachable) throw Exception('blob unavailable');
    return _png;
  }
}

const _image = AttachmentView(
  blobId: 'blob',
  name: 'photo.png',
  mimeType: 'image/png',
  sizeBytes: 3,
  kind: ItemKind.image,
);

void main() {
  testWidgets('a thumbnail that failed to fetch retries when sources change', (
    tester,
  ) async {
    final items = _FakeItems();
    await tester.pumpWidget(
      ChangeNotifierProvider<ItemsModel>.value(
        value: items,
        child: const MaterialApp(
          home: AttachmentThumbnail(itemId: 'item', attachment: _image),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('thumbnail')), findsNothing);

    items.reachable = true;
    items.onAttachmentSourcesChanged();
    await tester.pumpAndSettle();
    expect(items.attempts, 2);
    expect(find.byKey(const ValueKey('thumbnail')), findsOneWidget);

    // A thumbnail that loaded doesn't fetch again.
    items.onAttachmentSourcesChanged();
    await tester.pumpAndSettle();
    expect(items.attempts, 2);
  });
}
