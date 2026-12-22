import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/features/home/note_source.dart';

/// [before] with [pasted] put at the caret `|`, the caret shown as `|` again.
String _paste(String before, String pasted) {
  final caret = before.indexOf('|');
  final text = before.replaceFirst('|', '');
  final result = const PasteAsMarkdown().formatEditUpdate(
    TextEditingValue(
      text: text,
      selection: TextSelection.collapsed(offset: caret),
    ),
    TextEditingValue(
      text: text.replaceRange(caret, caret, pasted),
      selection: TextSelection.collapsed(offset: caret + pasted.length),
    ),
  );
  final at = result.selection.start;
  return result.text.replaceRange(at, at, '|');
}

void main() {
  test('bullets become list items, keeping indentation', () {
    expect(
      _paste('a\n|\nb', '• one\n  ◦ two\n\t▪\tthree\n– four'),
      'a\n- one\n  - two\n\t- three\n- four|\nb',
    );
  });

  test('only at the start of a line, with a space after', () {
    expect(_paste('|', 'a • b\n•c\n–5 degrees'), 'a • b\n•c\n–5 degrees|');
    expect(_paste('2 |', '· 3\n· 4'), '2 · 3\n- 4|');
    expect(_paste('  |', '• one'), '  - one|');
  });

  test('typing a bullet and pasting into code are left alone', () {
    expect(_paste('|', '•'), '•|');
    expect(_paste('```\n|\n```', '• one'), '```\n• one|\n```');
  });

  test('spreadsheet cells become a table', () {
    const table = '| Name | Size |\n| --- | --- |\n| a\\|b |  |\n';
    expect(_paste('|', 'Name\tSize\r\na|b\t\r\n'), '$table|');
    expect(_paste('text\n\n|', 'Name\tSize\na|b\t'), 'text\n\n$table|');
    expect(_paste('text\n|', 'Name\tSize\na|b\t'), 'text\n\n$table|');
  });

  test('other text with tabs stays as it is', () {
    for (final text in ['a\tb', 'a\tb\nc', '\tif x\n\tend', 'a\nb']) {
      expect(_paste('|', text), '$text|');
    }
    expect(_paste('x |', 'a\tb\nc\td'), 'x a\tb\nc\td|');
    expect(_paste('```\n|\n```', 'a\tb\nc\td'), '```\na\tb\nc\td|\n```');
  });
}
