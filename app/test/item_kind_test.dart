import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/features/home/item_kind.dart';
import 'package:stash/src/rust/api.dart';

ItemView _attachment(String name, String? mime) => ItemView(
  id: Uint8List.fromList([1]),
  contentType: name,
  inlinePayload: Uint8List(0),
  hasAttachment: true,
  mimeType: mime,
  attachmentSizeBytes: BigInt.from(10),
  createdAtMs: BigInt.zero,
  modifiedAtMs: BigInt.zero,
  synced: true,
);

void main() {
  test('PDFs are recognized by MIME type or by file extension', () {
    expect(classify(_attachment('paper', 'application/pdf')), ItemKind.pdf);
    expect(classify(_attachment('Invoice.PDF', 'application/octet-stream')), ItemKind.pdf);
    expect(classify(_attachment('Invoice.pdf', null)), ItemKind.pdf);
  });

  test('other attachments keep their kinds', () {
    expect(classify(_attachment('a.png', 'image/png')), ItemKind.image);
    expect(classify(_attachment('a.mp4', 'video/mp4')), ItemKind.video);
    expect(classify(_attachment('a.zip', 'application/zip')), ItemKind.file);
  });
}
