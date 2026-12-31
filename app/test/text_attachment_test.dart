import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/utils/text_attachment.dart';

void main() {
  late Directory dir;
  setUp(() => dir = Directory.systemTemp.createTempSync('text_attachment'));
  tearDown(() => dir.deleteSync(recursive: true));

  String write(List<int> bytes) {
    final file = File('${dir.path}/f')..writeAsBytesSync(bytes);
    return file.path;
  }

  test('knows text by MIME type or extension', () {
    expect(isTextAttachment('text/plain', 'a'), isTrue);
    expect(isTextAttachment('application/json', 'a'), isTrue);
    expect(isTextAttachment('application/octet-stream', 'main.RS'), isTrue);
    expect(isTextAttachment('application/octet-stream', 'a.zip'), isFalse);
    expect(isTextAttachment('application/zip', 'noext'), isFalse);
    expect(isMarkdownAttachment('application/octet-stream', 'x.md'), isTrue);
    expect(isMarkdownAttachment('text/plain', 'x.txt'), isFalse);
  });

  test('reads a small file whole', () async {
    final preview = await readTextPreview(
      write([104, 195, 169, 108, 108, 111]),
    );
    expect(preview.text, 'héllo');
    expect(preview.cut, isFalse);
  });

  test('cuts a large file before a split character', () async {
    // "aé" is 3 bytes; a limit of 2 would split the é.
    final preview = await readTextPreview(write([97, 195, 169]), limit: 2);
    expect(preview.text, 'a');
    expect(preview.cut, isTrue);
  });

  test('shows invalid UTF-8 as replacement characters', () async {
    final preview = await readTextPreview(write([97, 0xff, 98]));
    expect(preview.text, 'a�b');
  });
}
