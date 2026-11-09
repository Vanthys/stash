import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/services/rust_licenses.dart';

void main() {
  test('splits entries into crates and text', () {
    final dashes = '-' * 80;
    final entries = parseRustLicenses(
      'a\nb\n\n\n  Apache License\n\nterms\n$dashes\nc\n\nMIT text\n$dashes\n',
    );
    expect(entries.map((e) => e.packages.toList()), [
      ['a', 'b'],
      ['c'],
    ]);
    expect(_text(entries.first), startsWith('Apache License'));
    expect(_text(entries.last), 'MIT text');
  });

  test('the generated asset covers libwebp', () {
    final entries = parseRustLicenses(
      File(rustLicensesAsset).readAsStringSync(),
    );
    expect(entries, isNotEmpty);
    final webp = entries.where((e) => e.packages.contains('libwebp-sys'));
    expect(webp.map(_text).join(), contains('Google Inc.'));
  });
}

String _text(LicenseEntry entry) =>
    entry.paragraphs.map((p) => p.text).join('\n');
